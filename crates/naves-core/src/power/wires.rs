// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The wire pieces between two attachment points, their sag and the chains of high voltage spans (design 3.1, 5.4).

use super::LineClass;

/// The model of a wire of the game (the game path, lower case, with `/`).
pub const WIRE: &str = "dz/structures_bliss/industrial/power/power_wire_50.p3d";
/// The wire that carries the map property `power lines`: one conductor of each span.
pub const WIRE_MAIN: &str = "dz/structures_bliss/industrial/power/power_wire_50_main.p3d";

/// One piece of wire: its model and its transform in the layout of `objects::piece_transform`: the images of
/// the model's x, y and z axes (three numbers each, scaled), then the position (east, up, north).
#[derive(Debug, Clone, PartialEq)]
pub struct WirePiece {
    /// The game path of the model.
    pub model: &'static str,
    /// The transform, 12 numbers as above.
    pub transform: [f32; 12],
}

/// The length of the model along its z axis, in metres, at scale 1.
const WIRE_LENGTH_M: f64 = 50.0;
/// The height of the ends of the model above its centre, in metres, at scale 1.
const WIRE_END_HEIGHT_M: f64 = 0.41;
/// The sag of the model: its lowest point lies this far below the ends, in metres, per 50 m of span (scale 1).
const WIRE_SAG_M: f64 = 0.82;
/// The shortest wire piece: nearer attachment points give no piece.
const MIN_LENGTH_M: f64 = 0.5;
/// A span whose horizontal part is below this share of its length is vertical and gives no piece.
const MIN_HORIZONTAL_SHARE: f64 = 1e-9;
/// The longest piece of a minor line: the longest span of the official maps (126 m, scale 2.52).
const MINOR_MAX_M: f64 = 126.0;
/// The longest piece of a high voltage line; longer spans are chains of pieces of at most this length.
const PIECE_MAX_M: f64 = 100.0;
/// The sag of a chain, as a share of its span.
const CHAIN_SAG_SHARE: f64 = 0.025;
/// The most pieces of one chain: a larger span gives none (more than 100 km of line in one span).
const MAX_CHAIN_PIECES: f64 = 1000.0;

/// The distance of two points.
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let [ae, au, an] = a;
    let [be, bu, bn] = b;
    let (de, du, dn) = (be - ae, bu - au, bn - an);
    (de * de + du * du + dn * dn).sqrt()
}

/// The sag of a span: the drop of the wire below its chord at the middle, in metres. A high voltage span over
/// 100 m is a chain with its own sag; the others carry the sag of the model, scaled with the span.
fn sag(length: f64, class: LineClass) -> f64 {
    match class {
        LineClass::High if length > PIECE_MAX_M => CHAIN_SAG_SHARE * length,
        _ => WIRE_SAG_M * length / WIRE_LENGTH_M,
    }
}

/// Narrows a computed value to the 32 bit floats of a world file.
fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world file values are 32 bit floats"
    )]
    let narrowed = v as f32;
    narrowed
}

/// The piece between two attachment points `a` and `b` (east, up, north), turned and tilted to the span and
/// scaled evenly, so that its ends lie on the points. `None` if the points are not finite, nearer than 0.5 m, or
/// one above the other.
#[must_use]
pub fn wire_piece(a: [f64; 3], b: [f64; 3], on_map: bool) -> Option<WirePiece> {
    if !a.iter().chain(b.iter()).all(|v| v.is_finite()) {
        return None;
    }
    let length = distance(a, b);
    if !length.is_finite() || length < MIN_LENGTH_M {
        return None;
    }
    let [ae, au, an] = a;
    let [be, bu, bn] = b;
    let (de, du, dn) = (be - ae, bu - au, bn - an);
    // k: the share of the span that is horizontal; a vertical span has none
    let k = (de * de + dn * dn).sqrt() / length;
    if k < MIN_HORIZONTAL_SHARE {
        return None;
    }
    // along: the unit direction of the span; up: perpendicular to it in the vertical plane, pointing up;
    // across = up x along
    let along = [de / length, du / length, dn / length];
    let [along_e, along_u, along_n] = along;
    let up = [-along_u * along_e / k, k, -along_u * along_n / k];
    let [up_e, up_u, up_n] = up;
    let across = [
        up_u * along_n - up_n * along_u,
        up_n * along_e - up_e * along_n,
        up_e * along_u - up_u * along_e,
    ];
    let scale = length / WIRE_LENGTH_M;
    let [x0, x1, x2] = across.map(|c| narrow(c * scale));
    let [y0, y1, y2] = up.map(|c| narrow(c * scale));
    let [z0, z1, z2] = along.map(|c| narrow(c * scale));
    let drop = WIRE_END_HEIGHT_M * scale;
    let [p0, p1, p2] = [
        f64::midpoint(ae, be) - drop * up_e,
        f64::midpoint(au, bu) - drop * up_u,
        f64::midpoint(an, bn) - drop * up_n,
    ]
    .map(narrow);
    Some(WirePiece {
        model: if on_map { WIRE_MAIN } else { WIRE },
        transform: [x0, x1, x2, y0, y1, y2, z0, z1, z2, p0, p1, p2],
    })
}

/// The number of pieces of a chain, as a whole number from a checked float.
fn chain_pieces(span: f64) -> Option<u32> {
    let count = (span / PIECE_MAX_M).ceil();
    if !(2.0..=MAX_CHAIN_PIECES).contains(&count) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the count is a whole number between 2 and MAX_CHAIN_PIECES"
    )]
    let pieces = count as u32;
    Some(pieces)
}

/// The point at the share `t` of a chain from `a` to `b` of `length`: on the straight line, lowered by the
/// parabola of the chain.
fn chain_point(a: [f64; 3], b: [f64; 3], length: f64, t: f64) -> [f64; 3] {
    let [ae, au, an] = a;
    let [be, bu, bn] = b;
    let drop = 4.0 * CHAIN_SAG_SHARE * length * t * (1.0 - t);
    [
        ae + t * (be - ae),
        au + t * (bu - au) - drop,
        an + t * (bn - an),
    ]
}

/// The pieces of one conductor of a span from `a` to `b`. A minor span is one piece up to 126 m (none beyond).
/// A high voltage span up to 100 m is one piece; a longer one is a chain of equal pieces of at most 100 m, with
/// the joints on a curve of a sag of 2.5 % of the span. Empty if the points are not finite or the span is too long
/// for the class.
#[must_use]
pub fn conductor(a: [f64; 3], b: [f64; 3], class: LineClass, on_map: bool) -> Vec<WirePiece> {
    let length = distance(a, b);
    if !length.is_finite() {
        return Vec::new();
    }
    match class {
        LineClass::Minor if length > MINOR_MAX_M => Vec::new(),
        LineClass::High if length > PIECE_MAX_M => {
            let Some(pieces) = chain_pieces(length) else {
                return Vec::new();
            };
            let joints: Vec<[f64; 3]> = (0..=pieces)
                .map(|k| {
                    let t = f64::from(k) / f64::from(pieces);
                    chain_point(a, b, length, t)
                })
                .collect();
            joints
                .windows(2)
                .filter_map(|w| match *w {
                    [p, q] => wire_piece(p, q, on_map),
                    _ => None,
                })
                .collect()
        }
        _ => wire_piece(a, b, on_map).into_iter().collect(),
    }
}

/// The height of the wire at the share `t` (0 to 1) of the span from `a` to `b`, with the sag subtracted. NaN
/// for points that are not finite.
#[must_use]
pub fn wire_height(a: [f64; 3], b: [f64; 3], class: LineClass, t: f64) -> f64 {
    let length = distance(a, b);
    let [_, au, _] = a;
    let [_, bu, _] = b;
    let chord = au + t * (bu - au);
    chord - 4.0 * sag(length, class) * t * (1.0 - t)
}
