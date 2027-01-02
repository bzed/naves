// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rectangles in the plane: hull, smallest rectangle and pushing apart.
//!
//! Lengths are metres; a point is (east, north), or (x, z) of a model. Nothing here panics: input that
//! is not finite, or beyond [`LIMIT`], gives nothing.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

/// A point or a direction in the plane.
pub type Point = (f64, f64);

/// Coordinates further from zero than this are refused, so that no product of two of them overflows.
pub const LIMIT: f64 = 1e9;

/// A point this close to the line between its neighbours is no corner of a hull.
const TOLERANCE: f64 = 1e-9;

/// A turned rectangle; `along` is the unit vector of the long side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    /// The middle.
    pub centre: Point,
    /// Unit vector of the long side. A vector without a direction counts as east.
    pub along: Point,
    /// Half the length along `along`, and half the width. A half side below zero counts as zero.
    pub half: (f64, f64),
}

impl Rect {
    /// The unit vectors of the two sides: `along`, and a quarter turn counter-clockwise from it.
    fn axes(&self) -> [Point; 2] {
        let length = self.along.0.hypot(self.along.1);
        let (e, n) = if length > 0.0 && length.is_finite() {
            (self.along.0 / length, self.along.1 / length)
        } else {
            (1.0, 0.0)
        };
        [(e, n), (-n, e)]
    }

    /// The half sides, none below zero.
    fn halves(&self) -> (f64, f64) {
        (self.half.0.max(0.0), self.half.1.max(0.0))
    }

    /// The four corners, counter-clockwise.
    #[must_use]
    pub fn corners(&self) -> [Point; 4] {
        self.corners_on(self.axes())
    }

    fn corners_on(&self, [along, side]: [Point; 2]) -> [Point; 4] {
        let (l, w) = self.halves();
        [(-l, -w), (l, -w), (l, w), (-l, w)].map(|(x, y)| {
            (
                self.centre.0 + x * along.0 + y * side.0,
                self.centre.1 + x * along.1 + y * side.1,
            )
        })
    }

    /// The same rectangle with every side moved out by `by`; a negative `by` shrinks it, down to nothing.
    #[must_use]
    pub fn grown(&self, by: f64) -> Rect {
        let (l, w) = self.halves();
        Rect {
            half: ((l + by).max(0.0), (w + by).max(0.0)),
            ..*self
        }
    }

    /// Where `p` is, measured along the two sides from the centre.
    fn local(&self, [along, side]: [Point; 2], p: Point) -> Point {
        let d = (p.0 - self.centre.0, p.1 - self.centre.1);
        (dot(d, along), dot(d, side))
    }

    /// Whether `p` is inside or on the outline. Never for a rectangle with a value that is not finite or
    /// beyond [`LIMIT`].
    #[must_use]
    pub fn contains(&self, p: Point) -> bool {
        let (long, across) = self.local(self.axes(), p);
        let (length, width) = self.halves();
        self.usable() && long.abs() <= length && across.abs() <= width
    }

    /// Distance from the outline, 0 inside. Infinite for a point that is not finite, and for a rectangle
    /// that [`contains`](Self::contains) nothing.
    #[must_use]
    pub fn distance(&self, p: Point) -> f64 {
        if !(self.usable() && p.0.is_finite() && p.1.is_finite()) {
            return f64::INFINITY;
        }
        let (long, across) = self.local(self.axes(), p);
        let (length, width) = self.halves();
        (long.abs() - length)
            .max(0.0)
            .hypot((across.abs() - width).max(0.0))
    }

    /// The part of the line piece from `a` to `b` that is at most `reach` away from the rectangle, as shares of its
    /// length (0 at `a`, 1 at `b`). None for a value that is not finite or beyond [`LIMIT`].
    pub(crate) fn chord(&self, a: Point, b: Point, reach: f64) -> Option<(f64, f64)> {
        if !self.usable() || ![a.0, a.1, b.0, b.1, reach].into_iter().all(in_range) {
            return None;
        }
        let axes = self.axes();
        let (start, end) = (self.local(axes, a), self.local(axes, b));
        let way = (end.0 - start.0, end.1 - start.1);
        // where the line is between -half and half on one axis
        let between = |start: f64, way: f64, half: f64| {
            // so flat that it stays on its side of the edge, or no way at all: the quotients would not be finite
            if way.abs() < f64::MIN_POSITIVE {
                (start.abs() <= half).then_some((f64::NEG_INFINITY, f64::INFINITY))
            } else {
                let ends = ((-half - start) / way, (half - start) / way);
                Some((ends.0.min(ends.1), ends.0.max(ends.1)))
            }
        };
        let within = |half: Point| {
            let long = between(start.0, way.0, half.0)?;
            let across = between(start.1, way.1, half.1)?;
            Some((long.0.max(across.0), long.1.min(across.1)))
        };
        // where it is in the circle around a corner
        let square = dot(way, way);
        let around = |corner: Point| {
            let to = (start.0 - corner.0, start.1 - corner.1);
            let rest = dot(to, to) - reach * reach;
            if square < f64::MIN_POSITIVE {
                return (rest <= 0.0).then_some((f64::NEG_INFINITY, f64::INFINITY));
            }
            let half = dot(to, way) / square;
            let root = (half * half - rest / square).max(-1.0).sqrt();
            Some((-half - root, -half + root))
        };
        let (l, w) = self.halves();
        // the rectangle with rounded corners is made of these, and as it has no dents, a line is in it from the first
        // of them to the last
        [
            within((l + reach, w)),
            within((l, w + reach)),
            around((l, w)),
            around((l, -w)),
            around((-l, w)),
            around((-l, -w)),
        ]
        .into_iter()
        .flatten()
        .filter(|(from, to)| from <= to)
        .reduce(|one, other| (one.0.min(other.0), one.1.max(other.1)))
        .map(|(from, to)| (from.max(0.0), to.min(1.0)))
        .filter(|(from, to)| from <= to)
    }

    /// The point of the rectangle nearest to `p`.
    fn nearest(&self, axes: [Point; 2], p: Point) -> Point {
        let (long, across) = self.local(axes, p);
        let (length, width) = self.halves();
        let (x, y) = (long.clamp(-length, length), across.clamp(-width, width));
        let [along, side] = axes;
        (
            self.centre.0 + x * along.0 + y * side.0,
            self.centre.1 + x * along.1 + y * side.1,
        )
    }

    /// Half the length of the shadow on the unit vector `axis`.
    fn radius(&self, [along, side]: [Point; 2], axis: Point) -> f64 {
        let (l, w) = self.halves();
        l * dot(along, axis).abs() + w * dot(side, axis).abs()
    }

    fn usable(&self) -> bool {
        [
            self.centre.0,
            self.centre.1,
            self.along.0,
            self.along.1,
            self.half.0,
            self.half.1,
        ]
        .into_iter()
        .all(in_range)
    }
}

fn in_range(v: f64) -> bool {
    v.abs() <= LIMIT
}

/// The dot product.
#[must_use]
pub fn dot(a: Point, b: Point) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

/// How far `a` must move to be `gap` from `b`, and the unit direction (away from `b`); None when their
/// nearest points are that far apart.
///
/// Rectangles that are apart are pushed along the line of their nearest points, by what is missing. When
/// they touch or overlap, the way is square to a side of either rectangle, the one with the smallest
/// penetration (separating axes). Either way they end up `gap` apart, and no shorter move does that.
/// Equal centres are pushed along `a`'s own sides.
#[must_use]
pub fn push(a: &Rect, b: &Rect, gap: f64) -> Option<(f64, Point)> {
    if !(a.usable() && b.usable() && in_range(gap)) {
        return None;
    }
    let between = (a.centre.0 - b.centre.0, a.centre.1 - b.centre.1);
    let (of_a, of_b) = (a.axes(), b.axes());
    let mut apart = false;
    let mut best: Option<(f64, Point)> = None;
    for axis in of_a.into_iter().chain(of_b) {
        let offset = dot(between, axis);
        // How deep the two shadows on this axis overlap; below zero there is space between them.
        let depth = a.radius(of_a, axis) + b.radius(of_b, axis) - offset.abs();
        // Shadows with `gap` or more between them: so have the rectangles.
        if depth + gap <= 0.0 {
            return None;
        }
        apart |= depth < -TOLERANCE;
        if best.is_none_or(|(least, _)| depth + gap < least) {
            let away = if offset >= 0.0 {
                axis
            } else {
                (-axis.0, -axis.1)
            };
            best = Some((depth + gap, away));
        }
    }
    if apart {
        let (distance, away) = nearest_way((a, of_a), (b, of_b));
        return (distance < gap).then_some((gap - distance, away));
    }
    best
}

/// The distance of two rectangles that are apart, and the unit direction from `b`'s nearest point to
/// `a`'s. Each rectangle comes with its axes.
fn nearest_way((a, of_a): (&Rect, [Point; 2]), (b, of_b): (&Rect, [Point; 2])) -> (f64, Point) {
    // One of the two nearest points is a corner.
    let from_a = a.corners_on(of_a).map(|c| (c, b.nearest(of_b, c)));
    let from_b = b.corners_on(of_b).map(|c| (a.nearest(of_a, c), c));
    let mut best = (f64::INFINITY, (1.0, 0.0));
    for (on_a, on_b) in from_a.into_iter().chain(from_b) {
        let way = (on_a.0 - on_b.0, on_a.1 - on_b.1);
        let distance = way.0.hypot(way.1);
        if distance < best.0 && distance > 0.0 {
            best = (distance, (way.0 / distance, way.1 / distance));
        }
    }
    best
}

/// The area that two rectangles share; 0 for a rectangle that [`contains`](Rect::contains) nothing.
#[must_use]
pub fn overlap_area(a: &Rect, b: &Rect) -> f64 {
    if !(a.usable() && b.usable()) {
        return 0.0;
    }
    // Sutherland and Hodgman: `a` cut by the four sides of `b`, both counter-clockwise.
    let mut shape = a.corners().to_vec();
    let corners = b.corners();
    for (&from, &to) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        // above zero to the left of the side, that is inside
        let side = |p: Point| (to.0 - from.0) * (p.1 - from.1) - (to.1 - from.1) * (p.0 - from.0);
        let mut kept = Vec::with_capacity(shape.len() + 1);
        for (&p, &q) in shape.iter().zip(shape.iter().cycle().skip(1)) {
            let (at_p, at_q) = (side(p), side(q));
            if at_p >= 0.0 {
                kept.push(p);
            }
            if (at_p >= 0.0) != (at_q >= 0.0) {
                let part = at_p / (at_p - at_q);
                kept.push((p.0 + part * (q.0 - p.0), p.1 + part * (q.1 - p.1)));
            }
        }
        shape = kept;
    }
    // Measured from a corner, to keep the precision of rectangles far from zero.
    let origin = corners[0];
    let twice: f64 = shape
        .iter()
        .zip(shape.iter().cycle().skip(1))
        .map(|(p, q)| (p.0 - origin.0) * (q.1 - origin.1) - (q.0 - origin.0) * (p.1 - origin.1))
        .sum();
    (twice / 2.0).max(0.0)
}

/// The convex hull, counter-clockwise from the westmost (then southmost) corner, no point twice; empty
/// when there are fewer than 3 corners or a coordinate is not finite or beyond [`LIMIT`].
///
/// A point within a nanometre of the side between its neighbours is no corner; no point is further than
/// that outside the hull. The order of the input does not change the result.
#[must_use]
pub fn hull(points: &[Point]) -> Vec<Point> {
    if !points.iter().all(|p| in_range(p.0) && in_range(p.1)) {
        return Vec::new();
    }
    // Adding zero turns -0.0 into 0.0, which `total_cmp` would else sort apart.
    let mut sorted: Vec<Point> = points.iter().map(|p| (p.0 + 0.0, p.1 + 0.0)).collect();
    sorted.sort_unstable_by(compare);
    sorted.dedup_by(|a, b| compare(a, b).is_eq());

    // Andrew's monotone chain: the lower side from west to east, then the upper side back.
    let mut ring = chain(sorted.iter());
    let mut upper = chain(sorted.iter().rev());
    // Each side ends where the other one starts.
    ring.pop();
    upper.pop();
    ring.append(&mut upper);

    let mut corners = without_flat_corners(&ring);
    let west = corners
        .iter()
        .enumerate()
        .min_by(|a, b| compare(a.1, b.1))
        .map_or(0, |(i, _)| i);
    corners.rotate_left(west);
    if corners.len() < 3 {
        corners.clear();
    }
    corners
}

/// West to east, then south to north.
fn compare(a: &Point, b: &Point) -> Ordering {
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
}

/// One side of the hull: the points of `sorted` where the way turns counter-clockwise. The test is exact
/// enough to keep every corner; [`without_flat_corners`] then takes out the ones that are hardly any.
fn chain<'a>(sorted: impl Iterator<Item = &'a Point>) -> Vec<Point> {
    let mut side: Vec<Point> = Vec::new();
    for &p in sorted {
        while let [.., from, last] = side[..] {
            let turn = (last.0 - from.0) * (p.1 - from.1) - (last.1 - from.1) * (p.0 - from.0);
            if turn > 0.0 {
                break;
            }
            side.pop();
        }
        side.push(p);
    }
    side
}

/// The corners of the closed `ring` without those within [`TOLERANCE`] of the outline that stays.
///
/// Douglas and Peucker's way: a run between two kept corners is replaced by its chord only when every
/// point of it is near the chord, so that small errors do not add up.
fn without_flat_corners(ring: &[Point]) -> Vec<Point> {
    // Two corners far apart to start with: the furthest from any corner, and the furthest from that one.
    let furthest = |from: Point| {
        let far = |p: &Point| (p.0 - from.0).hypot(p.1 - from.1);
        ring.iter()
            .enumerate()
            .max_by(|a, b| far(a.1).total_cmp(&far(b.1)))
    };
    let Some((start, &first)) = ring.first().and_then(|&p| furthest(p)) else {
        return Vec::new();
    };
    let Some((_, &second)) = furthest(first) else {
        return Vec::new();
    };

    // The ring once around from `first`, closed.
    let mut around = ring.to_vec();
    around.rotate_left(start);
    around.push(first);
    let opposite = around.iter().position(|&p| compare(&p, &second).is_eq());
    let Some(opposite) = opposite else {
        return Vec::new();
    };

    let mut kept = vec![false; around.len()];
    let mut runs = vec![(0, opposite), (opposite, around.len() - 1)];
    while let Some((from, to)) = runs.pop() {
        for end in [from, to] {
            if let Some(k) = kept.get_mut(end) {
                *k = true;
            }
        }
        let (Some(&a), Some(&b), Some(run)) =
            (around.get(from), around.get(to), around.get(from + 1..to))
        else {
            continue;
        };
        let worst = run
            .iter()
            .enumerate()
            .map(|(i, &p)| (from + 1 + i, segment_distance(p, a, b)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, off)) = worst
            && off > TOLERANCE
        {
            runs.extend([(from, i), (i, to)]);
        }
    }

    // The last one is `first` again.
    around.pop();
    around
        .into_iter()
        .zip(kept)
        .filter_map(|(p, keep)| keep.then_some(p))
        .collect()
}

/// Whether the segments `a`-`b` and `c`-`d` cross.
pub(crate) fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |o: Point, p: Point, q: Point| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// Distance of `p` from the line piece from `a` to `b`.
#[must_use]
pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let way = (b.0 - a.0, b.1 - a.1);
    let to = (p.0 - a.0, p.1 - a.1);
    let length = dot(way, way);
    let at = if length > 0.0 {
        (dot(to, way) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (to.0 - at * way.0).hypot(to.1 - at * way.1)
}

/// The rectangle of the smallest area around all points; None when they have no area (see [`hull`]).
///
/// `along` points east (`along.0 > 0`, or north for a side that runs north and south). A square has two
/// such sides: it gets the one within 45 degrees of east, north-east for a square standing on a corner.
/// The order of the input does not change the result.
#[must_use]
pub fn smallest_rect(points: &[Point]) -> Option<Rect> {
    let corners = hull(points);
    let first = *corners.first()?;
    // One side of the smallest rectangle lies on a side of the hull: try them all.
    let mut best: Option<(f64, Rect)> = None;
    for (from, to) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        if length <= 0.0 {
            continue;
        }
        let u = ((to.0 - from.0) / length, (to.1 - from.1) / length);
        let v = (-u.1, u.0);
        // Measured from a corner of the hull, to keep the precision of points far from zero.
        let (mut low, mut high) = ((0.0_f64, 0.0_f64), (0.0_f64, 0.0_f64));
        for p in &corners {
            let d = (p.0 - first.0, p.1 - first.1);
            let at = (dot(d, u), dot(d, v));
            low = (low.0.min(at.0), low.1.min(at.1));
            high = (high.0.max(at.0), high.1.max(at.1));
        }
        let area = (high.0 - low.0) * (high.1 - low.1);
        if best.is_some_and(|(least, _)| area >= least) {
            continue;
        }
        let middle = (f64::midpoint(low.0, high.0), f64::midpoint(low.1, high.1));
        let rect = Rect {
            centre: (
                first.0 + middle.0 * u.0 + middle.1 * v.0,
                first.1 + middle.0 * u.1 + middle.1 * v.1,
            ),
            along: u,
            half: ((high.0 - low.0) / 2.0, (high.1 - low.1) / 2.0),
        };
        best = Some((area, rect));
    }
    best.map(|(_, rect)| long_side_east(rect))
}

/// Puts the long side into `half.0` and turns `along` the way [`smallest_rect`] promises.
fn long_side_east(rect: Rect) -> Rect {
    let (mut e, mut n) = rect.along;
    let (mut long, mut short) = rect.half;
    let square = (long - short).abs() <= TOLERANCE;
    if !square && short > long {
        (e, n) = (-n, e);
        (long, short) = (short, long);
    }
    if e < -TOLERANCE || (e <= TOLERANCE && n < 0.0) {
        (e, n) = (-e, -n);
    }
    // Now within a quarter turn either way of east; a square may be turned by one more.
    if square {
        if n > e + TOLERANCE {
            (e, n) = (n, -e);
        } else if n <= -e + TOLERANCE {
            (e, n) = (-n, e);
        }
    }
    Rect {
        along: (e + 0.0, n + 0.0),
        half: (long, short),
        ..rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chord_is_the_part_of_a_line_piece_near_a_rectangle() {
        let rect = Rect {
            centre: (10.0, 20.0),
            along: (3.0, 4.0),
            half: (6.0, 2.0),
        };
        for k in 0..400 {
            let turn = f64::from(k) * 0.7;
            let a = (10.0 + 40.0 * turn.cos(), 20.0 + 40.0 * turn.sin());
            let b = (10.0 + 30.0 * (turn * 1.7).sin(), 20.0 - 25.0 * turn.cos());
            for reach in [0.0, 5.0, 12.0] {
                let chord = rect.chord(a, b, reach);
                for i in 0..=200 {
                    let t = f64::from(i) / 200.0;
                    let p = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                    let inside = chord.is_some_and(|(from, to)| from <= t && t <= to);
                    let off = rect.distance(p) - reach;
                    assert!(
                        inside == (off <= 0.0) || off.abs() < 1e-9,
                        "{k} {reach} {t}: {chord:?}, {off}"
                    );
                }
            }
        }
        // a piece of no length, and values that are no place
        assert_eq!(
            rect.chord((10.0, 20.0), (10.0, 20.0), 1.0),
            Some((0.0, 1.0))
        );
        assert_eq!(rect.chord((90.0, 20.0), (90.0, 20.0), 1.0), None);
        assert_eq!(rect.chord((f64::NAN, 20.0), (10.0, 20.0), 1.0), None);
        assert_eq!(rect.chord((1e300, 20.0), (10.0, 20.0), 1.0), None);
    }
}
