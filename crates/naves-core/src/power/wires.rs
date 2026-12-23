// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The wire pieces between two attachment points, their sag and the chains of high voltage spans (design 3.1, 5.4).

use super::LineClass;
use super::poles::{Arm, Pole, PowerNet};

/// The model of a wire of the game (the game path, lower case, with `\`).
pub const WIRE: &str = "dz\\structures_bliss\\industrial\\power\\power_wire_50.p3d";
/// The wire that carries the map property `power lines`: one conductor of each span (the game path, as [`WIRE`]).
pub const WIRE_MAIN: &str = "dz\\structures_bliss\\industrial\\power\\power_wire_50_main.p3d";

/// The conductors of a span, each from its attachment point at the start to the one at the end (east, up, north).
pub type Conductors = Vec<[[f64; 3]; 2]>;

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
/// Design 5.4 asks for pieces of at most 100 m; the limit is 101 m so that a level span of 300 m gives three pieces.
const CHAIN_JOINT_MAX_M: f64 = 101.0;
/// The sag of a high voltage span, as a share of its length.
const HIGH_SAG_SHARE: f64 = 0.015;
/// The most pieces of one chain: a larger span gives none (more than 100 km of line in one span).
const MAX_CHAIN_PIECES: u32 = 1000;

/// A joint of a span: its share of the way along it, and the point.
type Joint = (f64, [f64; 3]);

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
    piece(a, b, on_map, None)
}

/// [`wire_piece`], or with `sag` (metres, vertical, at its middle) a piece whose height is scaled on its own so
/// that the model sags that far: its width and length stay those of the span, and its ends stay on `a` and `b`.
fn piece(a: [f64; 3], b: [f64; 3], on_map: bool, sag: Option<f64>) -> Option<WirePiece> {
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
    // the model sags along its own tilted y axis, of which the share k is vertical
    let height_scale = sag.map_or(scale, |sag| sag * k / WIRE_SAG_M);
    let [y0, y1, y2] = up.map(|c| narrow(c * height_scale));
    let [z0, z1, z2] = along.map(|c| narrow(c * scale));
    let drop = WIRE_END_HEIGHT_M * height_scale;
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
/// parabola of the curve.
fn chain_point(a: [f64; 3], b: [f64; 3], length: f64, t: f64) -> [f64; 3] {
    let [ae, au, an] = a;
    let [be, bu, bn] = b;
    let drop = 4.0 * HIGH_SAG_SHARE * length * t * (1.0 - t);
    [
        ae + t * (be - ae),
        au + t * (bu - au) - drop,
        an + t * (bn - an),
    ]
}

/// The joints of a chain from `a` to `b` (of `length`), each with its share `t` along the span. The chain has the
/// fewest equal pieces, from two on, whose joints lie at most 101 m apart. `None` if that takes more than
/// [`MAX_CHAIN_PIECES`].
fn chain_joints(a: [f64; 3], b: [f64; 3], length: f64) -> Option<Vec<Joint>> {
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
        let joints: Vec<Joint> = (0..=pieces)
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

/// The joints of a high voltage span from `a` to `b` (of `length`), its two ends for a span of one piece, and the
/// sag of the curve over each of its equal pieces: a parabola cut into n of them sags 1/n² of its whole in each.
fn high_joints(a: [f64; 3], b: [f64; 3], length: f64) -> Option<(Vec<Joint>, f64)> {
    let joints = if length > CHAIN_FROM_M {
        chain_joints(a, b, length)?
    } else {
        vec![(0.0, a), (1.0, b)]
    };
    let pieces = f64::from(u32::try_from(joints.len().checked_sub(1)?).ok()?);
    let sag = HIGH_SAG_SHARE * length / (pieces * pieces);
    Some((joints, sag))
}

/// The pieces of one conductor of a span from `a` to `b`. A minor span is one piece at any length (its limits are
/// the callers'), evenly scaled. A high voltage span hangs on a curve with a sag of 1.5 % of its length: one piece
/// up to 100 m, else a chain of equal pieces, the count raised until no joint is more than 101 m from the next
/// (see [`wire_height`]). Each of its pieces is scaled in height to the sag of the curve over it, so that the pieces
/// meet without a kink. Empty if the points are not finite or the chain would need more than 1000 pieces.
#[must_use]
pub fn conductor(a: [f64; 3], b: [f64; 3], class: LineClass, on_map: bool) -> Vec<WirePiece> {
    let length = distance(a, b);
    if !length.is_finite() {
        return Vec::new();
    }
    match class {
        LineClass::Minor => wire_piece(a, b, on_map).into_iter().collect(),
        LineClass::High => {
            let Some((joints, sag)) = high_joints(a, b, length) else {
                return Vec::new();
            };
            joints
                .windows(2)
                .filter_map(|w| match *w {
                    [(_, p), (_, q)] => piece(p, q, on_map, Some(sag)),
                    _ => None,
                })
                .collect()
        }
    }
}

/// The chord share `u` of a piece whose sagged point lies at the horizontal share `tau` of the piece. The sag moves
/// the point sideways by `sag * zu` (`zu` the sine of the slope, signed), so `tau = u + m * u * (1 - u)` with
/// `m = 4 * S * zu / h` (`S` the sag of the piece, `h` its horizontal length). The smaller root, in the form that
/// stays exact for `m` near zero.
fn chord_share(tau: f64, m: f64) -> f64 {
    let root = ((1.0 + m).powi(2) - 4.0 * m * tau).sqrt();
    2.0 * tau / ((1.0 + m) + root)
}

/// The height of a piece (from `p` to `q`) at the horizontal share `tau` of its span: the chord at that place less
/// the sag of the model divided by the cosine of the slope (the sag is taken along the tilted axis, and its sideways
/// shift is part of the place). `sag` is that of [`piece`]. NaN for a piece without a horizontal part.
fn piece_height_at(p: [f64; 3], q: [f64; 3], tau: f64, sag: Option<f64>) -> f64 {
    let length = distance(p, q);
    let k = horizontal_share(p, q, length);
    if length < MIN_LENGTH_M || k < MIN_HORIZONTAL_SHARE {
        return f64::NAN;
    }
    let [_, pu, _] = p;
    let [_, qu, _] = q;
    let zu = (qu - pu) / length;
    let horizontal = length * k;
    // the sag along the tilted axis: the model's, or the one that is `sag` metres vertically
    let sag_scale = sag.map_or_else(|| WIRE_SAG_M * length / WIRE_LENGTH_M, |sag| sag * k);
    let m = 4.0 * sag_scale * zu / horizontal;
    let share = chord_share(tau, m);
    let chord = pu + tau * (qu - pu);
    chord - 4.0 * sag_scale * share * (1.0 - share) / k
}

/// The height of the wire at the horizontal share `t` of the way from `a` to `b`: `t` is the share of the way
/// along the map (horizontal), not along the wire. The sag of the piece that holds `t` (along its tilted axis) is
/// taken off at that place, so that for a chain the joints on the curve are the pieces' ends.
///
/// NaN for any non-finite input, a `t` outside `0.0..=1.0`, or a span without a horizontal part or shorter than
/// 0.5 m (no piece): callers must treat NaN as a failure.
///
/// Slopes steeper than about 86 degrees are not supported: the sagged wire overhangs its ends.
#[must_use]
pub fn wire_height(a: [f64; 3], b: [f64; 3], class: LineClass, t: f64) -> f64 {
    Curve::new(a, b, class).height(t)
}

/// One conductor, made ready to be asked for its height at many places.
pub(super) struct Curve {
    a: [f64; 3],
    b: [f64; 3],
    class: LineClass,
    /// Of a high voltage span: its joints and the sag of one piece; `None` if it has no pieces.
    high: Option<(Vec<Joint>, f64)>,
}

impl Curve {
    pub(super) fn new(a: [f64; 3], b: [f64; 3], class: LineClass) -> Curve {
        let finite = a.iter().chain(b.iter()).all(|v| v.is_finite());
        let high = (class == LineClass::High && finite)
            .then(|| high_joints(a, b, distance(a, b)))
            .flatten();
        Curve { a, b, class, high }
    }

    /// [`wire_height`] at the share `t`.
    pub(super) fn height(&self, t: f64) -> f64 {
        let (a, b) = (self.a, self.b);
        if !(a.iter().chain(b.iter()).all(|v| v.is_finite()) && (0.0..=1.0).contains(&t)) {
            return f64::NAN;
        }
        if self.class == LineClass::Minor {
            return piece_height_at(a, b, t, None);
        }
        let Some((joints, sag)) = &self.high else {
            return f64::NAN;
        };
        for w in joints.windows(2) {
            if let [(t0, lo), (t1, hi)] = *w
                && t <= t1
            {
                return piece_height_at(lo, hi, (t - t0) / (t1 - t0), Some(*sag));
            }
        }
        f64::NAN
    }
}

/// The conductors of a span from the arm of one pole to the arm of another, paired so that none cross (design 5.4):
/// row by row, and in a row each pole's attachment points from left to right as seen from the start of the span.
/// `None` if a pole has no such conductors, or the two do not have the same rows.
pub(super) fn paired(from: &Pole, from_arm: Arm, to: &Pole, to_arm: Arm) -> Option<Conductors> {
    // left of the direction of the span, in (east, north)
    let left = (from.at.1 - to.at.1, to.at.0 - from.at.0);
    let ordered = |pole: &Pole, arm: Arm, toward: (f64, f64)| {
        let mut points = pole.rows(arm, toward)?;
        let across = |p: &[f64; 3]| {
            let [east, _, north] = *p;
            (east - pole.at.0) * left.0 + (north - pole.at.1) * left.1
        };
        points.sort_by(|p, q| {
            p.0.cmp(&q.0)
                .then_with(|| across(&q.1).total_cmp(&across(&p.1)))
        });
        Some(points)
    };
    let a = ordered(from, from_arm, to.at)?;
    let b = ordered(to, to_arm, from.at)?;
    if !a.iter().map(|p| p.0).eq(b.iter().map(|p| p.0)) {
        return None;
    }
    Some(a.into_iter().zip(b).map(|(a, b)| [a.1, b.1]).collect())
}

/// The conductors of span `span` of `net`, each as its attachment point at the start and at the end (east, up,
/// north), row by row and from left to right as seen from the start, so that no two cross between the poles. `None`
/// for a span or pole that is not there, a pole whose model has no such arm, or models that do not fit each other.
#[must_use]
pub fn span_conductors(net: &PowerNet, span: usize) -> Option<Conductors> {
    let span = net.spans.get(span)?;
    let from = net.poles.get(span.from.0)?;
    let to = net.poles.get(span.to.0)?;
    paired(from, span.from.1, to, span.to.1)
}

/// The wires of span `span` of `net`, each as its pieces, a middle one on the in-game map; `None` if the poles
/// have no conductors for each other or one of the wires cannot be made (see [`conductor`]).
pub(super) fn span_pieces(net: &PowerNet, span: usize) -> Option<Vec<WirePiece>> {
    let class = net.spans.get(span)?.class;
    let conductors = span_conductors(net, span)?;
    let on_map = conductors.len().checked_sub(1)? / 2;
    let mut out = Vec::new();
    for (k, [a, b]) in conductors.into_iter().enumerate() {
        let pieces = conductor(a, b, class, k == on_map);
        if pieces.is_empty() {
            return None;
        }
        out.extend(pieces);
    }
    Some(out)
}

/// The pieces of every wired span of `net`, in the order of the spans: all conductors of each, a middle one on the
/// in-game map. A span of which not all can be made has none.
#[must_use]
pub fn net_wires(net: &PowerNet) -> Vec<WirePiece> {
    net.spans
        .iter()
        .enumerate()
        .filter(|(_, span)| span.wired)
        .filter_map(|(i, _)| span_pieces(net, i))
        .flatten()
        .collect()
}
