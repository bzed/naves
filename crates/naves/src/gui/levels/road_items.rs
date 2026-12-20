// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Names and plan shapes of the road pieces, junctions and bridges the Roads level lists.
//!
//! A piece is named by what it does to a road (a straight of this length, a curve of this radius and angle), not by
//! the file it comes from; the file name stays on the second line of the row. The shapes are the pieces as seen from
//! above, in metres, centred, north up. A shape is a closed polygon whose points run along one edge and back along
//! the other (a rectangle, a bend, a rounded end), which is what lets the list fill it as a strip.

use naves_core::catalog::{BridgeModel, Family, Junction, PieceKind, RoadPiece};

use super::roads::family_name;

/// Below this heading change in degrees an arc is a straight: its radius would be absurd.
const NEARLY_STRAIGHT_DEG: f64 = 0.25;
/// The step of the samples along a bend, in degrees.
const ARC_STEP_DEG: f64 = 2.0;
/// The samples that round the far end of an end cap.
const END_CAP_SAMPLES: u32 = 6;

/// What a piece looks like once its numbers are checked.
enum Shape {
    Straight(f64),
    Arc { chord: f64, turn: f64 },
    End(f64),
}

/// A length that can be used: finite and not negative.
fn sane(x: f64) -> f64 {
    if x.is_finite() { x.max(0.0) } else { 0.0 }
}

fn shape(piece: &RoadPiece) -> Shape {
    let chord = sane(piece.chord());
    match piece.kind {
        PieceKind::EndCap => Shape::End(chord),
        PieceKind::Straight => Shape::Straight(chord),
        PieceKind::Arc => {
            let turn = piece.heading_change();
            if turn.is_finite() && turn.to_degrees().abs() >= NEARLY_STRAIGHT_DEG {
                Shape::Arc { chord, turn }
            } else {
                Shape::Straight(chord)
            }
        }
    }
}

/// A number with at most two decimals and no trailing zeros: `12.5`, `6.25`, `25`.
fn trimmed(x: f64) -> String {
    let text = format!("{x:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The radius of the bend whose chord is `chord` and whose heading change is `turn` (radians, not zero).
fn radius(chord: f64, turn: f64) -> f64 {
    chord / (2.0 * (turn.abs() / 2.0).sin())
}

/// The name of a piece: `Straight 12.5 m`, `Curve R 25, 15°` or `End`.
#[must_use]
pub fn piece_name(piece: &RoadPiece) -> String {
    match shape(piece) {
        Shape::Straight(len) => format!("Straight {} m", trimmed(len)),
        Shape::Arc { chord, turn } => {
            let degrees = (turn.to_degrees().abs() * 2.0).round() / 2.0;
            format!("Curve R {:.0}, {}°", radius(chord, turn), trimmed(degrees))
        }
        Shape::End(_) => "End".to_string(),
    }
}

/// The kind of a piece for the list's filters: `Straight`, `Curve` or `End` (a nearly straight arc is a straight).
#[must_use]
pub fn piece_tag(piece: &RoadPiece) -> &'static str {
    match shape(piece) {
        Shape::Straight(_) => "Straight",
        Shape::Arc { .. } => "Curve",
        Shape::End(_) => "End",
    }
}

fn family_with_width(family: Family) -> String {
    format!(
        "{} {} m",
        family_name(family).to_lowercase(),
        trimmed(family.width_m())
    )
}

/// The name of a junction: `T junction, asphalt road 9 m into gravel road 6 m`; an X says `across`.
#[must_use]
pub fn junction_name(junction: &Junction) -> String {
    let (word, link) = if junction.side_ports.len() >= 2 {
        ("X", "across")
    } else {
        ("T", "into")
    };
    format!(
        "{word} junction, {} {link} {}",
        family_with_width(junction.through),
        family_with_width(junction.side)
    )
}

/// The name of a bridge: `Bridge 30 m, 9 m wide`.
#[must_use]
pub fn bridge_name(bridge: &BridgeModel) -> String {
    format!(
        "Bridge {} m, {} m wide",
        trimmed(sane(bridge.length)),
        trimmed(sane(bridge.width))
    )
}

/// The plan colour of a road family (the map's road look).
#[must_use]
pub fn family_rgb(family: Family) -> [u8; 3] {
    match family {
        Family::Asf1 => [0x3a, 0x3d, 0x40],
        Family::Asf2 => [0x4a, 0x4e, 0x52],
        Family::Asf3 => [0x5c, 0x61, 0x66],
        Family::City => [0x7d, 0x82, 0x88],
        Family::Grav => [0xb9, 0xb0, 0x9a],
        Family::Mud => [0x8c, 0x6a, 0x45],
        Family::Rail | Family::RailSmall => [0x55, 0x55, 0x5a],
        Family::Water => [0x3a, 0x6a, 0x9a],
    }
}

type Point = (f64, f64);

/// Four corners of a rectangle that starts at `from`, runs `len` along the unit vector `dir` and is `width` wide.
fn rectangle(from: Point, dir: Point, len: f64, width: f64) -> Vec<Point> {
    let normal = (-dir.1 * width / 2.0, dir.0 * width / 2.0);
    let to = (from.0 + dir.0 * len, from.1 + dir.1 * len);
    vec![
        (from.0 + normal.0, from.1 + normal.1),
        (to.0 + normal.0, to.1 + normal.1),
        (to.0 - normal.0, to.1 - normal.1),
        (from.0 - normal.0, from.1 - normal.1),
    ]
}

/// Moves the shapes (east, north in metres) so that their bounding box is centred, and turns them a quarter turn
/// clockwise: what runs north (a piece's length) then runs right along the thumbnail, the wide direction of its
/// box, and the side arms of a junction point up and down.
#[expect(
    clippy::cast_possible_truncation,
    reason = "metres of a model, far inside f32"
)]
fn centred(polygons: &[Vec<Point>]) -> Vec<Vec<(f32, f32)>> {
    let mut min = (f64::MAX, f64::MAX);
    let mut max = (f64::MIN, f64::MIN);
    for &(x, z) in polygons.iter().flatten() {
        min = (min.0.min(x), min.1.min(z));
        max = (max.0.max(x), max.1.max(z));
    }
    let mid = (f64::midpoint(min.0, max.0), f64::midpoint(min.1, max.1));
    polygons
        .iter()
        .map(|polygon| {
            polygon
                .iter()
                .map(|&(x, z)| ((z - mid.1) as f32, (x - mid.0) as f32))
                .collect()
        })
        .collect()
}

/// The outline of a bend of radius `r` that turns `turn` radians (positive to the right) for a road `width` wide:
/// samples along the left edge, then back along the right edge.
fn arc_polygon(r: f64, turn: f64, width: f64) -> Vec<Point> {
    let total = turn.abs();
    let side = turn.signum();
    let mut steps = 3_u32;
    while f64::from(steps) * ARC_STEP_DEG.to_radians() < total {
        steps += 1;
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    for k in 0..=steps {
        let theta = total * f64::from(k) / f64::from(steps);
        let (sin, cos) = theta.sin_cos();
        let centre = (side * r * (1.0 - cos), r * sin);
        let normal = (-cos * width / 2.0, side * sin * width / 2.0);
        left.push((centre.0 + normal.0, centre.1 + normal.1));
        right.push((centre.0 - normal.0, centre.1 - normal.1));
    }
    right.reverse();
    left.extend(right);
    left
}

/// A rectangle with a half circle on its far end, `END_CAP_SAMPLES` samples on the round part.
fn end_polygon(len: f64, width: f64) -> Vec<Point> {
    let half = width / 2.0;
    let base = (len - half).max(0.0);
    let mut points = vec![(-half, 0.0), (-half, base)];
    for k in 1..=END_CAP_SAMPLES {
        let angle = std::f64::consts::PI * f64::from(k) / f64::from(END_CAP_SAMPLES + 1);
        points.push((-half * angle.cos(), base + half * angle.sin()));
    }
    points.extend([(half, base), (half, 0.0)]);
    points
}

/// The plan of a piece: a rectangle, a bend or a rounded end; an arc that is nearly straight is a rectangle.
#[must_use]
pub fn piece_outline(piece: &RoadPiece) -> Vec<(f32, f32)> {
    let width = sane(piece.width);
    let polygon = match shape(piece) {
        Shape::Straight(len) => rectangle((0.0, 0.0), (0.0, 1.0), len, width),
        Shape::Arc { chord, turn } => arc_polygon(radius(chord, turn), turn, width),
        Shape::End(len) => end_polygon(len, width),
    };
    centred(&[polygon]).into_iter().next().unwrap_or_default()
}

/// The plan of a junction: one polygon for the through road and one for each side arm, centred together.
#[must_use]
pub fn junction_outline(junction: &Junction) -> Vec<Vec<(f32, f32)>> {
    let from = (junction.start.x, junction.start.z);
    let to = (junction.end.x, junction.end.z);
    let (dx, dz) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dz);
    let dir = if length.is_finite() && length > 0.0 {
        (dx / length, dz / length)
    } else {
        (0.0, 1.0)
    };
    let mut polygons = vec![rectangle(
        from,
        dir,
        sane(length),
        junction.through.width_m(),
    )];
    for port in &junction.side_ports {
        let arm = (port.heading.sin(), port.heading.cos());
        // an arm runs from its port back to the through road's centre line
        let across = ((port.x - from.0) * dir.1 - (port.z - from.1) * dir.0).abs();
        let reach = if across.is_finite() && across > 0.0 {
            across
        } else {
            1.0
        };
        polygons.push(rectangle(
            (port.x, port.z),
            (-arm.0, -arm.1),
            reach,
            junction.side.width_m(),
        ));
    }
    polygons.retain(|p| p.iter().all(|&(x, z)| x.is_finite() && z.is_finite()));
    centred(&polygons)
}

/// The plan of a bridge deck: a rectangle, as long as it is and as wide.
#[must_use]
pub fn bridge_outline(bridge: &BridgeModel) -> Vec<(f32, f32)> {
    let polygon = rectangle(
        (0.0, 0.0),
        (0.0, 1.0),
        sane(bridge.length),
        sane(bridge.width),
    );
    centred(&[polygon]).into_iter().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use naves_core::catalog::Port;

    use super::*;

    fn port(x: f64, z: f64, heading: f64) -> Port {
        Port { x, z, heading }
    }

    fn piece(kind: PieceKind, chord: f64, turn_deg: f64) -> RoadPiece {
        RoadPiece {
            model: "x\\asf2_test.p3d".to_string(),
            family: Family::Asf2,
            kind,
            width: 9.0,
            start: port(0.0, 0.0, 0.0),
            end: port(0.0, chord, turn_deg.to_radians()),
        }
    }

    #[test]
    fn curve_radius_follows_from_chord_and_angle() {
        let chord = 2.0 * 25.0 * 7.5_f64.to_radians().sin();
        let arc = piece(PieceKind::Arc, chord, 15.0);
        assert_eq!(piece_name(&arc), "Curve R 25, 15°");
        let half = piece(
            PieceKind::Arc,
            2.0 * 25.0 * 3.75_f64.to_radians().sin(),
            -7.5,
        );
        assert_eq!(piece_name(&half), "Curve R 25, 7.5°");
    }

    #[test]
    fn straight_lengths_drop_trailing_zeros() {
        for (len, name) in [
            (6.25, "Straight 6.25 m"),
            (12.5, "Straight 12.5 m"),
            (25.0, "Straight 25 m"),
        ] {
            assert_eq!(piece_name(&piece(PieceKind::Straight, len, 0.0)), name);
        }
    }

    #[test]
    fn a_nearly_straight_arc_is_a_straight() {
        let arc = piece(PieceKind::Arc, 12.5, 0.1);
        assert!(
            piece_name(&arc).starts_with("Straight"),
            "{}",
            piece_name(&arc)
        );
        assert_eq!(piece_outline(&arc).len(), 4);
        let flat = piece(PieceKind::Arc, 12.5, 0.0);
        assert!(piece_name(&flat).starts_with("Straight"));
        let broken = piece(PieceKind::Arc, f64::NAN, f64::NAN);
        assert!(piece_name(&broken).starts_with("Straight"));
        assert_eq!(piece_outline(&broken).len(), 4);
    }

    #[test]
    fn arc_outlines_bend() {
        let chord = 2.0 * 25.0 * 7.5_f64.to_radians().sin();
        let outline = piece_outline(&piece(PieceKind::Arc, chord, 15.0));
        let n = outline.len() / 2;
        assert!(n >= 4);
        let mid = |a: (f32, f32), b: (f32, f32)| (f32::midpoint(a.0, b.0), f32::midpoint(a.1, b.1));
        let start = mid(outline[0], outline[2 * n - 1]);
        let end = mid(outline[n - 1], outline[n]);
        let middle = mid(outline[n / 2], outline[2 * n - 1 - n / 2]);
        let (cx, cy) = (end.0 - start.0, end.1 - start.1);
        let off = ((middle.0 - start.0) * cy - (middle.1 - start.1) * cx).abs() / cx.hypot(cy);
        assert!(off > 0.1, "{off}");
    }

    #[test]
    fn end_cap_and_junction_outlines_are_centred() {
        let end = piece_outline(&piece(PieceKind::EndCap, 6.0, 0.0));
        assert_eq!(end.len(), 4 + END_CAP_SAMPLES as usize);
        let junction = Junction {
            model: "j.p3d".to_string(),
            through: Family::Asf2,
            side: Family::Grav,
            start: port(0.0, -10.0, 0.0),
            end: port(0.0, 10.0, 0.0),
            side_ports: vec![port(10.0, 0.0, std::f64::consts::FRAC_PI_2)],
        };
        let arms = junction_outline(&junction);
        assert_eq!(arms.len(), 2);
        assert_eq!(
            junction_name(&junction),
            "T junction, asphalt 9 m into gravel 6 m"
        );
    }

    fn extent(outline: &[(f32, f32)]) -> (f32, f32) {
        let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for &(x, y) in outline {
            min = (min.0.min(x), min.1.min(y));
            max = (max.0.max(x), max.1.max(y));
        }
        (max.0 - min.0, max.1 - min.1)
    }

    #[test]
    fn long_pieces_lie_along_x_and_fit_the_thumbnail_box() {
        // the box is 64 x 36 px at 2 px per metre
        let (w, h) = extent(&piece_outline(&piece(PieceKind::Straight, 25.0, 0.0)));
        assert!(w * 2.0 <= 64.0 && h * 2.0 <= 36.0, "{w} x {h} m");
        let bridge = BridgeModel {
            model: "b.p3d".to_string(),
            length: 30.0,
            width: 9.0,
            deck_height: 0.0,
            deck_thickness: 0.5,
            thickness_source: naves_core::catalog::ThicknessSource::default(),
            start: port(0.0, 0.0, 0.0),
            end: port(0.0, 30.0, 0.0),
            underside: naves_core::catalog::Underside::default(),
            solid: Vec::new(),
            retains: (false, false),
            reach_down: 0.0,
        };
        let (w, h) = extent(&bridge_outline(&bridge));
        assert!(w * 2.0 <= 64.0 && h * 2.0 <= 36.0, "{w} x {h} m");
    }
}
