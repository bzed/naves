// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is in the way of a generated object, in a grid of cells (forest objects design 5.4).
//!
//! Every edge of a kept shape is entered into the cells that its bounding box, widened by its reach, touches, and
//! every area also into the cells that its box covers. A test looks only at the cells under the object.
//!
//! The forest objects ([`crate::forestry::space::Space`]) and the crosses ([`crate::crosses`]) ask here, so that
//! both see the same shapes with the same rules.

use crate::surround::{KeepKind, KeptShape, Outline, ring_contains, segment_distance};

/// The side of a cell of the grid, in metres.
const CELL_M: f64 = 32.0;
/// The most cells along a side.
const MAX_CELLS: usize = 2048;
/// How far from a shape its edges are entered into the cells: no margin that a test asks for reaches further.
pub const DEFAULT_REACH_M: f64 = 4.0;

type Point = (f64, f64);

#[derive(Debug, Clone, Copy)]
struct Edge {
    shape: usize,
    a: Point,
    b: Point,
    half_m: f64,
}

#[derive(Debug, Clone, Default)]
struct Cell {
    edges: Vec<Edge>,
    rings: Vec<usize>,
}

/// The shapes that are in the way, in a grid of cells.
#[derive(Debug, Clone, Default)]
pub struct KeepGrid {
    size: f64,
    n: usize,
    cells: Vec<Cell>,
    shapes: Vec<(KeepKind, Outline)>,
}

/// `v` as the index of a cell of `n`.
fn cell_index(v: f64, n: usize) -> usize {
    let max = n.saturating_sub(1);
    if !(v.is_finite() && v > 0.0) {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "finite, positive and clamped"
    )]
    let i = (v / CELL_M).floor().min(f64::from(u32::MAX)) as usize;
    i.min(max)
}

/// The segments of the sides of a ring, which need not repeat its first point.
fn sides(ring: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

/// The point of the segment `a`-`b` that is nearest to `at`.
#[must_use]
pub(crate) fn foot_of(at: Point, a: Point, b: Point) -> Point {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length2 = dx * dx + dy * dy;
    let t = if length2 > 0.0 {
        (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a.0 + t * dx, a.1 + t * dy)
}

/// The distance between a convex outline and the segment `a`-`b`, 0 where they meet.
pub(crate) fn outline_distance(outline: &[Point], a: Point, b: Point) -> f64 {
    if ring_contains(outline, a)
        || ring_contains(outline, b)
        || sides(outline).any(|(c, d)| crate::flat::segments_cross(a, b, c, d))
    {
        return 0.0;
    }
    sides(outline)
        .flat_map(|(c, d)| {
            [
                segment_distance(a, c, d),
                segment_distance(b, c, d),
                segment_distance(c, a, b),
            ]
        })
        .fold(f64::INFINITY, f64::min)
}

impl KeepGrid {
    /// The shapes of `kept` on a map of `map_size_m` metres.
    #[must_use]
    pub fn new(map_size_m: f64, kept: &[KeptShape]) -> KeepGrid {
        let n = cell_index(map_size_m, MAX_CELLS) + 1;
        let mut grid = KeepGrid {
            size: map_size_m,
            n,
            cells: vec![Cell::default(); n * n],
            shapes: Vec::new(),
        };
        for kept in kept {
            grid.add(kept.kind, kept.outline.clone());
        }
        grid
    }

    /// Whether `at` lies on the map.
    #[must_use]
    pub fn on_map(&self, at: Point) -> bool {
        (0.0..=self.size).contains(&at.0) && (0.0..=self.size).contains(&at.1)
    }

    /// The cells that the box from `low` to `high` touches; none when it lies off the map.
    pub(crate) fn cells_of(&self, low: Point, high: Point) -> impl Iterator<Item = usize> + use<> {
        let n = self.n;
        let on_map = high.0 >= 0.0 && high.1 >= 0.0 && low.0 <= self.size && low.1 <= self.size;
        let (i0, i1) = (cell_index(low.0, n), cell_index(high.0, n));
        let (j0, j1) = (cell_index(low.1, n), cell_index(high.1, n));
        (j0..=j1)
            .flat_map(move |j| (i0..=i1).map(move |i| j * n + i))
            .filter(move |_| on_map)
    }

    /// Enters the segment `a`-`b` of the shape `shape`, in pieces of at most a cell, so that a long slanting one
    /// does not fill its whole box.
    fn add_edge(&mut self, shape: usize, a: Point, b: Point, half_m: f64, reach_m: f64) {
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !length.is_finite() {
            return;
        }
        let pieces = cell_index(length, MAX_CELLS * 4) + 1;
        let at = |k: usize| {
            let t = f64::from(u32::try_from(k).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(pieces).unwrap_or(u32::MAX));
            (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
        };
        let reach = half_m + reach_m;
        for k in 0..pieces {
            let (a, b) = (at(k), at(k + 1));
            let low = (a.0.min(b.0) - reach, a.1.min(b.1) - reach);
            let high = (a.0.max(b.0) + reach, a.1.max(b.1) + reach);
            for cell in self.cells_of(low, high) {
                if let Some(cell) = self.cells.get_mut(cell) {
                    cell.edges.push(Edge {
                        shape,
                        a,
                        b,
                        half_m,
                    });
                }
            }
        }
    }

    /// Enters the shape `outline` of `kind` into the grid.
    pub fn add(&mut self, kind: KeepKind, outline: Outline) {
        let shape = self.shapes.len();
        let reach_m = DEFAULT_REACH_M;
        match &outline {
            Outline::Strip { line, half_m } => {
                let half = half_m.max(0.0);
                if let [only] = line.as_slice() {
                    self.add_edge(shape, *only, *only, half, reach_m);
                }
                for pair in line.windows(2) {
                    if let [a, b] = pair {
                        self.add_edge(shape, *a, *b, half, reach_m);
                    }
                }
            }
            Outline::Ring { outer, holes } => {
                for ring in std::iter::once(outer).chain(holes) {
                    for (a, b) in sides(ring) {
                        self.add_edge(shape, a, b, 0.0, reach_m);
                    }
                }
                let mut low = (f64::INFINITY, f64::INFINITY);
                let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
                for p in outer {
                    low = (low.0.min(p.0), low.1.min(p.1));
                    high = (high.0.max(p.0), high.1.max(p.1));
                }
                if low.0 <= high.0 && low.1 <= high.1 {
                    for cell in self.cells_of(low, high) {
                        if let Some(cell) = self.cells.get_mut(cell) {
                            cell.rings.push(shape);
                        }
                    }
                }
            }
        }
        self.shapes.push((kind, outline));
    }

    /// Whether `at` lies inside the area of `shape`.
    fn inside(&self, shape: usize, at: Point) -> bool {
        match self.shapes.get(shape) {
            Some((_, Outline::Ring { outer, holes })) => {
                ring_contains(outer, at) && !holes.iter().any(|h| ring_contains(h, at))
            }
            _ => false,
        }
    }

    /// Whether `outline` comes nearer to a shape than `keep` says for its kind, `None` for a kind that does not
    /// matter. A margin larger than the reach the shape was added with is not seen in full.
    pub fn blocked_by(&self, outline: &[Point; 4], keep: impl Fn(KeepKind) -> Option<f64>) -> bool {
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in outline {
            low = (low.0.min(p.0), low.1.min(p.1));
            high = (high.0.max(p.0), high.1.max(p.1));
        }
        let margin_of = |shape: usize| self.shapes.get(shape).and_then(|&(kind, _)| keep(kind));
        let [corner, ..] = *outline;
        self.cells_of(low, high)
            .filter_map(|i| self.cells.get(i))
            .any(|cell| {
                cell.edges.iter().any(|e| {
                    margin_of(e.shape)
                        .is_some_and(|m| outline_distance(outline, e.a, e.b) < e.half_m + m)
                })
                // no edge is near: the outline lies wholly inside an area or wholly outside
                || cell
                    .rings
                    .iter()
                    .any(|&s| margin_of(s).is_some() && self.inside(s, corner))
            })
    }

    /// Whether `at` comes nearer to a shape than `keep` says for its kind, `None` for a kind that does not matter.
    pub fn blocked_at(&self, at: Point, keep: impl Fn(KeepKind) -> Option<f64>) -> bool {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return false;
        }
        let margin_of = |shape: usize| self.shapes.get(shape).and_then(|&(kind, _)| keep(kind));
        self.cells_of(at, at)
            .filter_map(|i| self.cells.get(i))
            .any(|cell| {
                cell.edges.iter().any(|e| {
                    margin_of(e.shape)
                        .is_some_and(|m| segment_distance(at, e.a, e.b) < e.half_m + m)
                }) || cell
                    .rings
                    .iter()
                    .any(|&s| margin_of(s).is_some() && self.inside(s, at))
            })
    }

    /// The pieces of the sides of the shapes of `kind` that may come within `reach_m` of `at`, each with the half
    /// width of what stands on it; a piece may come more than once.
    pub(crate) fn edges_near(
        &self,
        kind: KeepKind,
        at: Point,
        reach_m: f64,
    ) -> impl Iterator<Item = (Point, Point, f64)> + '_ {
        self.cells_of(
            (at.0 - reach_m, at.1 - reach_m),
            (at.0 + reach_m, at.1 + reach_m),
        )
        .filter_map(|i| self.cells.get(i))
        .flat_map(|c| &c.edges)
        .filter(move |e| self.shapes.get(e.shape).is_some_and(|s| s.0 == kind))
        .map(|e| (e.a, e.b, e.half_m))
    }

    /// The pieces of the sides of every shape that may come within `reach_m` of `at`, each with its kind, its two
    /// ends and the half width of what stands on it; a piece may come more than once.
    pub fn sides_near(
        &self,
        at: Point,
        reach_m: f64,
    ) -> impl Iterator<Item = (KeepKind, Point, Point, f64)> + '_ {
        self.cells_of(
            (at.0 - reach_m, at.1 - reach_m),
            (at.0 + reach_m, at.1 + reach_m),
        )
        .filter_map(|i| self.cells.get(i))
        .flat_map(|c| &c.edges)
        .filter_map(move |e| {
            self.shapes
                .get(e.shape)
                .map(|(kind, _)| (*kind, e.a, e.b, e.half_m))
        })
    }

    /// Whether a shape of `kind` lies on `at`.
    pub(crate) fn covers(&self, kind: KeepKind, at: Point) -> bool {
        let is = |shape: usize| self.shapes.get(shape).is_some_and(|s| s.0 == kind);
        self.cells_of(at, at)
            .filter_map(|i| self.cells.get(i))
            .any(|cell| {
                cell.edges
                    .iter()
                    .any(|e| is(e.shape) && segment_distance(at, e.a, e.b) <= e.half_m)
                    || cell.rings.iter().any(|&s| is(s) && self.inside(s, at))
            })
    }

    /// The nearest shape of one of `kinds` whose edge is within `reach_m` of `at`: the distance to that edge, 0 on
    /// the shape, and the nearest point of its line (of its side, for an area).
    pub(crate) fn nearest_shape(
        &self,
        kinds: &[KeepKind],
        at: Point,
        reach_m: f64,
    ) -> Option<(f64, Point)> {
        let near = kinds
            .iter()
            .flat_map(|&kind| self.edges_near(kind, at, reach_m))
            .map(|(a, b, half_m)| {
                let p = foot_of(at, a, b);
                (((p.0 - at.0).hypot(p.1 - at.1) - half_m).max(0.0), p)
            })
            .filter(|&(d, _)| d <= reach_m)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if kinds.iter().any(|&kind| self.covers(kind, at)) {
            return Some((0.0, near.map_or(at, |n| n.1)));
        }
        near
    }
}
