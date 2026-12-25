// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rectangles in the plane: hull, smallest rectangle and pushing apart.
//!
//! Lengths are metres; a point is (east, north), or (x, z) of a model. Nothing here panics: input that
//! is not finite, or beyond [`LIMIT`], gives nothing.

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
    /// Half the length along `along`, and half the width.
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

    /// The four corners, counter-clockwise.
    #[must_use]
    pub fn corners(&self) -> [Point; 4] {
        let [a, s] = self.axes();
        let (l, w) = self.half;
        [(-l, -w), (l, -w), (l, w), (-l, w)].map(|(x, y)| {
            (
                self.centre.0 + x * a.0 + y * s.0,
                self.centre.1 + x * a.1 + y * s.1,
            )
        })
    }

    /// The same rectangle with every side moved out by `by`; a negative `by` shrinks it, down to nothing.
    #[must_use]
    pub fn grown(&self, by: f64) -> Rect {
        Rect {
            half: ((self.half.0 + by).max(0.0), (self.half.1 + by).max(0.0)),
            ..*self
        }
    }

    /// How far `p` is outside the two pairs of sides; negative between them.
    fn outside(&self, p: Point) -> Point {
        let [a, s] = self.axes();
        let d = (p.0 - self.centre.0, p.1 - self.centre.1);
        (dot(d, a).abs() - self.half.0, dot(d, s).abs() - self.half.1)
    }

    /// Whether `p` is inside or on the outline.
    #[must_use]
    pub fn contains(&self, p: Point) -> bool {
        let (x, y) = self.outside(p);
        x <= 0.0 && y <= 0.0
    }

    /// Distance from the outline, 0 inside. Infinite for a point that is not finite.
    #[must_use]
    pub fn distance(&self, p: Point) -> f64 {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return f64::INFINITY;
        }
        let (x, y) = self.outside(p);
        x.max(0.0).hypot(y.max(0.0))
    }

    /// The point of the rectangle nearest to `p`.
    fn nearest(&self, p: Point) -> Point {
        let [along, side] = self.axes();
        let d = (p.0 - self.centre.0, p.1 - self.centre.1);
        // Not `clamp`: it panics on a half side below zero, which a hand-built rectangle may have.
        let x = dot(d, along).min(self.half.0).max(-self.half.0);
        let y = dot(d, side).min(self.half.1).max(-self.half.1);
        (
            self.centre.0 + x * along.0 + y * side.0,
            self.centre.1 + x * along.1 + y * side.1,
        )
    }

    /// Half the length of the shadow on the unit vector `axis`.
    fn radius(&self, axis: Point) -> f64 {
        let [a, s] = self.axes();
        self.half.0 * dot(a, axis).abs() + self.half.1 * dot(s, axis).abs()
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

fn dot(a: Point, b: Point) -> f64 {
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
    let mut apart = false;
    let mut best: Option<(f64, Point)> = None;
    for axis in a.axes().into_iter().chain(b.axes()) {
        let offset = dot(between, axis);
        // How deep the two shadows on this axis overlap; below zero there is space between them.
        let depth = a.radius(axis) + b.radius(axis) - offset.abs();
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
        let (distance, away) = nearest_way(a, b);
        return (distance < gap).then_some((gap - distance, away));
    }
    best.filter(|&(missing, _)| missing > 0.0)
}

/// The distance of two rectangles that are apart, and the unit direction from `b`'s nearest point to
/// `a`'s.
fn nearest_way(a: &Rect, b: &Rect) -> (f64, Point) {
    // One of the two nearest points is a corner.
    let from_a = a.corners().map(|c| (c, b.nearest(c)));
    let from_b = b.corners().map(|c| (a.nearest(c), c));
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

/// The convex hull, counter-clockwise from the westmost (then southmost) point, no point twice; empty
/// when there are fewer than 3 corners or a coordinate is not finite or beyond [`LIMIT`].
///
/// The order of the input does not change the result.
#[must_use]
pub fn hull(points: &[Point]) -> Vec<Point> {
    if !points.iter().all(|p| in_range(p.0) && in_range(p.1)) {
        return Vec::new();
    }
    // Adding zero turns -0.0 into 0.0, which `total_cmp` would else sort apart.
    let mut sorted: Vec<Point> = points.iter().map(|p| (p.0 + 0.0, p.1 + 0.0)).collect();
    sorted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    sorted.dedup_by(|a, b| a.0.total_cmp(&b.0).is_eq() && a.1.total_cmp(&b.1).is_eq());

    // Andrew's monotone chain: the lower side from west to east, then the upper side back.
    let mut lower = chain(sorted.iter());
    let mut upper = chain(sorted.iter().rev());
    // Each side ends where the other one starts.
    lower.pop();
    upper.pop();
    lower.append(&mut upper);
    if lower.len() < 3 {
        lower.clear();
    }
    lower
}

/// One side of the hull: the points of `sorted` where the way turns counter-clockwise.
fn chain<'a>(sorted: impl Iterator<Item = &'a Point>) -> Vec<Point> {
    let mut side: Vec<Point> = Vec::new();
    for &p in sorted {
        while let [.., from, last] = side[..] {
            let way = (p.0 - from.0, p.1 - from.1);
            let step = (last.0 - from.0, last.1 - from.1);
            // Twice the area of the triangle; divided by the way it is the distance of `last` from it.
            let turn = step.0 * way.1 - step.1 * way.0;
            if turn > TOLERANCE * way.0.hypot(way.1) {
                break;
            }
            side.pop();
        }
        side.push(p);
    }
    side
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
