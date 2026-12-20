// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The geometry of the fills: rows in an area, the strip along a line and the disc of a tree group.

type Point = (f64, f64);

/// The most rows one area gets (a guard against a huge area and a tiny row distance).
const MAX_ROWS: f64 = 5000.0;

/// The most vertices of a ring that are tried as the direction of the long axis.
const MAX_AXES: usize = 512;

/// Corners of a regular polygon around `at`.
pub(super) fn disc(at: Point, radius: f64) -> Vec<Point> {
    const SIDES: u32 = 16;
    (0..SIDES)
        .map(|i| {
            let a = f64::from(i) / f64::from(SIDES) * std::f64::consts::TAU;
            (at.0 + radius * a.cos(), at.1 + radius * a.sin())
        })
        .collect()
}

/// The square `0..size` as a ring.
pub(super) fn square(size: f64) -> Vec<Point> {
    vec![(0.0, 0.0), (size, 0.0), (size, size), (0.0, size)]
}

/// Whether `p` lies inside the ring (even-odd).
pub(super) fn in_ring(ring: &[Point], p: Point) -> bool {
    let mut inside = false;
    let mut j = ring.len().saturating_sub(1);
    for (i, a) in ring.iter().enumerate() {
        let Some(b) = ring.get(j) else { break };
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn unit(a: Point, b: Point) -> Option<Point> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    (len.is_finite() && len > 0.0).then(|| (dx / len, dy / len))
}

/// The ring of the strip `half` metres to each side of `line` (corners are mitred up to twice the half width), or
/// `None` for a line of fewer than two distinct points.
pub(super) fn strip_ring(line: &[Point], half: f64) -> Option<Vec<Point>> {
    if !(half.is_finite() && half > 0.0) {
        return None;
    }
    let mut points: Vec<Point> = Vec::new();
    for &p in line {
        if p.0.is_finite() && p.1.is_finite() && points.last().is_none_or(|l| unit(*l, p).is_some())
        {
            points.push(p);
        }
    }
    if points.len() < 2 {
        return None;
    }
    // the unit direction of every segment
    let dirs: Vec<Point> = points
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => unit(*a, *b),
            _ => None,
        })
        .collect();
    let mut left = Vec::with_capacity(points.len());
    let mut right = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|k| dirs.get(k)).copied();
        let after = dirs.get(i).copied();
        let (a, b) = match (before, after) {
            (Some(a), Some(b)) => (a, b),
            (Some(d), None) | (None, Some(d)) => (d, d),
            (None, None) => return None,
        };
        // the normal of the corner: the mean of the two segment normals, scaled so the offset stays `half`
        let (nx, ny) = (-(a.1 + b.1), a.0 + b.0);
        let len = nx.hypot(ny);
        let (n, scale) = if len > 1.0e-9 {
            let n = (nx / len, ny / len);
            let cos = (n.0 * -a.1 + n.1 * a.0).max(0.5);
            (n, half / cos)
        } else {
            ((-a.1, a.0), half)
        };
        left.push((p.0 + n.0 * scale, p.1 + n.1 * scale));
        right.push((p.0 - n.0 * scale, p.1 - n.1 * scale));
    }
    right.reverse();
    left.extend(right);
    Some(left)
}

/// The rows of an area: lines `row_m` apart that run along the long axis of the smallest rectangle around the outer
/// ring, cut to the area (the outer ring and its holes, even-odd), as two-point segments. Each segment is shortened
/// by `inset_m` at both ends and left out if nothing is left of it.
pub(super) fn rows(rings: &[Vec<Point>], row_m: f64, inset_m: f64) -> Vec<Vec<Point>> {
    let Some(outer) = rings.first() else {
        return Vec::new();
    };
    if !(row_m.is_finite() && row_m > 0.0) || outer.len() < 3 {
        return Vec::new();
    }
    let Some((a, b, (s0, s1), (t0, t1))) = long_axis(outer) else {
        return Vec::new();
    };
    if (t1 - t0) / row_m > MAX_ROWS {
        return Vec::new();
    }
    let along = |p: Point| p.0 * a.0 + p.1 * a.1;
    let across = |p: Point| p.0 * b.0 + p.1 * b.1;
    let world = |s: f64, t: f64| (s * a.0 + t * b.0, s * a.1 + t * b.1);
    let mut out = Vec::new();
    let mut t = t0 + row_m / 2.0;
    while t < t1 {
        let mut crossings: Vec<f64> = Vec::new();
        for ring in rings {
            for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let (tp, tq) = (across(*p), across(*q));
                if (tp > t) != (tq > t) {
                    let f = (t - tp) / (tq - tp);
                    crossings.push(along(*p) + f * (along(*q) - along(*p)));
                }
            }
        }
        crossings.sort_by(f64::total_cmp);
        for [from, to] in crossings.as_chunks::<2>().0 {
            let (from, to) = ((from + inset_m).max(s0), (to - inset_m).min(s1));
            if to >= from {
                out.push(vec![world(from, t), world(to, t)]);
            }
        }
        t += row_m;
    }
    out
}

type Axis = (Point, Point, (f64, f64), (f64, f64));

/// The long axis `a` of the smallest rectangle that has a side along a side of the ring, its perpendicular `b`,
/// and the extent of the ring along `a` and along `b`.
fn long_axis(ring: &[Point]) -> Option<Axis> {
    let step = ring.len().div_ceil(MAX_AXES).max(1);
    let mut best: Option<(f64, Axis)> = None;
    for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)).step_by(step) {
        let Some(d) = unit(*p, *q) else { continue };
        let n = (-d.1, d.0);
        let (mut s0, mut s1, mut t0, mut t1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for v in ring {
            let (s, t) = (v.0 * d.0 + v.1 * d.1, v.0 * n.0 + v.1 * n.1);
            (s0, s1, t0, t1) = (s0.min(s), s1.max(s), t0.min(t), t1.max(t));
        }
        let area = (s1 - s0) * (t1 - t0);
        if !area.is_finite() {
            continue;
        }
        if best.as_ref().is_none_or(|(a, _)| area < *a) {
            let axis = if s1 - s0 >= t1 - t0 {
                (d, n, (s0, s1), (t0, t1))
            } else {
                (n, d, (t0, t1), (s0, s1))
            };
            best = Some((area, axis));
        }
    }
    best.map(|(_, axis)| axis)
}
