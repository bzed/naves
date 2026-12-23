// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The wire pieces between two attachment points, their sag and the chains of high voltage spans (design 3.1, 5.4).

use super::LineClass;

/// The model of a wire of the game (the game path, lower case, with `\`).
pub const WIRE: &str = "dz\\structures_bliss\\industrial\\power\\power_wire_50.p3d";
/// The wire that carries the map property `power lines`: one conductor of each span (the game path, as [`WIRE`]).
pub const WIRE_MAIN: &str = "dz\\structures_bliss\\industrial\\power\\power_wire_50_main.p3d";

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
/// A high voltage span over this length is a chain of pieces, not one piece.
const CHAIN_FROM_M: f64 = 100.0;
/// The longest joint distance of a chain, in metres: the count of pieces rises until no joint is farther apart.
/// Limited to 101 m (not 100 m) so that the brief's 300 m level span gives three pieces.
const CHAIN_JOINT_MAX_M: f64 = 101.0;
/// The sag of a chain, as a share of its span.
const CHAIN_SAG_SHARE: f64 = 0.025;
/// The most pieces of one chain: a larger span gives none (more than 100 km of line in one span).
const MAX_CHAIN_PIECES: u32 = 1000;

/// The distance of two points.
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let [ae, au, an] = a;
    let [be, bu, bn] = b;
    let (de, du, dn) = (be - ae, bu - au, bn - an);
    (de * de + du * du + dn * dn).sqrt()
}

/// The share of the span from `a` to `b` (of `length`) that is horizontal: the cosine of its slope. Zero for
/// points that coincide.
fn horizontal_share(a: [f64; 3], b: [f64; 3], length: f64) -> f64 {
    if length <= 0.0 {
        return 0.0;
    }
    let [ae, _, an] = a;
    let [be, _, bn] = b;
    let (de, dn) = (be - ae, bn - an);
    (de * de + dn * dn).sqrt() / length
}

/// Narrows a computed value to the 32 bit floats of a world file. Adding `+ 0.0` turns a negative zero into a
/// positive one: no transform carries `-0.0` (as `objects::piece_transform`).
fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world file values are 32 bit floats"
    )]
    let narrowed = v as f32;
    narrowed + 0.0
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
    // k: the share of the span that is horizontal; a vertical span has none
    let k = horizontal_share(a, b, length);
    if k < MIN_HORIZONTAL_SHARE {
        return None;
    }
    let [ae, au, an] = a;
    let [be, bu, bn] = b;
    let (de, du, dn) = (be - ae, bu - au, bn - an);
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

/// The joints of a chain from `a` to `b` (of `length`), each with its share `t` along the span. The chain has the
/// fewest equal pieces, from two on, whose joints lie at most 101 m apart. `None` if that takes more than
/// [`MAX_CHAIN_PIECES`].
fn chain_joints(a: [f64; 3], b: [f64; 3], length: f64) -> Option<Vec<(f64, [f64; 3])>> {
    let first = (length / CHAIN_JOINT_MAX_M).ceil().max(2.0);
    if first > f64::from(MAX_CHAIN_PIECES) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the count is a whole number from 2 to MAX_CHAIN_PIECES"
    )]
    let first = first as u32;
    (first..=MAX_CHAIN_PIECES).find_map(|pieces| {
        let joints: Vec<(f64, [f64; 3])> = (0..=pieces)
            .map(|k| {
                let t = f64::from(k) / f64::from(pieces);
                (t, chain_point(a, b, length, t))
            })
            .collect();
        let fits = joints.windows(2).all(|w| match *w {
            [(_, p), (_, q)] => distance(p, q) <= CHAIN_JOINT_MAX_M,
            _ => false,
        });
        fits.then_some(joints)
    })
}

/// The pieces of one conductor of a span from `a` to `b`. A minor span is one piece at any length (its limits are
/// the callers'). A high voltage span up to 100 m is one piece; a longer one is a chain of equal pieces on a curve
/// with a sag of 2.5 % of the span, the count raised until no joint is more than 101 m from the next (see
/// [`wire_height`]). Empty if the points are not finite or the chain would need more than 1000 pieces.
#[must_use]
pub fn conductor(a: [f64; 3], b: [f64; 3], class: LineClass, on_map: bool) -> Vec<WirePiece> {
    let length = distance(a, b);
    if !length.is_finite() {
        return Vec::new();
    }
    match class {
        LineClass::High if length > CHAIN_FROM_M => {
            let Some(joints) = chain_joints(a, b, length) else {
                return Vec::new();
            };
            joints
                .windows(2)
                .filter_map(|w| match *w {
                    [(_, p), (_, q)] => wire_piece(p, q, on_map),
                    _ => None,
                })
                .collect()
        }
        _ => wire_piece(a, b, on_map).into_iter().collect(),
    }
}

/// The height of the wire at the share `t` (0 to 1) of the span from `a` to `b`, with the sag subtracted: the
/// sag of the span's piece (the model's, along its tilted axis, so the drop is the sag times the cosine of the
/// slope), or for a chain the joints on the curve less the sag of the piece that holds `t`.
///
/// NaN for any non-finite input or a `t` outside the span's pieces: callers must treat NaN as a failure.
#[must_use]
pub fn wire_height(a: [f64; 3], b: [f64; 3], class: LineClass, t: f64) -> f64 {
    if !(a.iter().chain(b.iter()).all(|v| v.is_finite()) && t.is_finite()) {
        return f64::NAN;
    }
    let length = distance(a, b);
    if class == LineClass::High && length > CHAIN_FROM_M {
        let Some(joints) = chain_joints(a, b, length) else {
            return f64::NAN;
        };
        for w in joints.windows(2) {
            if let [(t0, lo), (t1, hi)] = *w
                && t <= t1
            {
                let share = (t - t0) / (t1 - t0);
                let span = distance(lo, hi);
                let drop = 4.0
                    * WIRE_SAG_M
                    * (span / WIRE_LENGTH_M)
                    * horizontal_share(lo, hi, span)
                    * share
                    * (1.0 - share);
                let [_, lo_u, _] = lo;
                let [_, hi_u, _] = hi;
                return lo_u + share * (hi_u - lo_u) - drop;
            }
        }
        return f64::NAN;
    }
    let [_, au, _] = a;
    let [_, bu, _] = b;
    let chord = au + t * (bu - au);
    let drop = 4.0
        * WIRE_SAG_M
        * (length / WIRE_LENGTH_M)
        * horizontal_share(a, b, length)
        * t
        * (1.0 - t);
    chord - drop
}
