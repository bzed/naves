// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The exclusion mask: shapes in a grid of buckets of about 64 m.
//!
//! Every edge of a shape is entered into the buckets that its bounding box, widened by the shape's reach (the larger
//! keep-free distance plus the half width of a strip), touches. A query then looks at its own bucket only. For an area
//! each bucket also knows whether its centre is inside, so that "inside" is decided from the edges of that bucket
//! alone (a ray from the centre to the point), and a bucket that no edge reaches is entered as inside or left out. A
//! point off the map is answered by looking at every shape (slowly, but right).

use super::{KeepKind, KeptShape, Outline, Surroundings, segment_distance};
use crate::fill::Form;

/// The side of a bucket in map metres, at least (a bigger map gets bigger buckets, to bound their number).
const BUCKET_M: f64 = 64.0;
/// The most buckets along a side.
const MAX_BUCKETS: usize = 2048;
/// The largest crown radius [`ExclusionMask::crown_blocked`] looks for, in map metres.
const MAX_CROWN_M: f64 = 9.5;
/// How far the buckets of a line that crowns keep air from reach, at least.
const CROWN_REACH_M: f64 = 12.0;

type Point = (f64, f64);

#[derive(Debug, Clone, Copy)]
struct Edge {
    shape: u32,
    a: Point,
    b: Point,
}

#[derive(Debug, Clone, Copy)]
struct RingCell {
    shape: u32,
    centre_inside: bool,
}

#[derive(Debug, Clone, Default)]
struct Bucket {
    edges: Vec<Edge>,
    rings: Vec<RingCell>,
}

#[derive(Debug, Clone)]
struct Prepared {
    kind: KeepKind,
    trees_m: f64,
    bushes_m: f64,
    half_m: f64,
    crown_air_m: Option<f64>,
    outline: Outline,
}

impl Prepared {
    fn keep(&self, form: Form) -> f64 {
        let keep = match form {
            Form::Tree => self.trees_m,
            Form::Bush => self.bushes_m,
        };
        if keep.is_finite() && keep > 0.0 {
            keep
        } else {
            0.0
        }
    }

    fn is_ring(&self) -> bool {
        matches!(self.outline, Outline::Ring { .. })
    }

    fn reach(&self) -> f64 {
        let crown = self
            .crown_air_m
            .map_or(0.0, |air| (air + MAX_CROWN_M).max(CROWN_REACH_M));
        self.keep(Form::Tree).max(self.keep(Form::Bush)).max(crown) + self.half_m
    }

    /// The edges: the segments of a strip's line, the sides of every ring (closed), without the empty or non-finite.
    fn edges(&self) -> Vec<(Point, Point)> {
        let mut out = Vec::new();
        let mut add = |a: Point, b: Point| {
            if [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
                out.push((a, b));
            }
        };
        match &self.outline {
            Outline::Strip { line, .. } => match line.as_slice() {
                [only] => add(*only, *only),
                _ => {
                    for w in line.windows(2) {
                        if let [a, b] = w {
                            add(*a, *b);
                        }
                    }
                }
            },
            Outline::Ring { outer, holes } => {
                for ring in std::iter::once(outer).chain(holes) {
                    for (i, a) in ring.iter().enumerate() {
                        let b = ring.get(i + 1).or_else(|| ring.first());
                        if let Some(b) = b
                            && a != b
                        {
                            add(*a, *b);
                        }
                    }
                }
            }
        }
        out
    }

    /// Whether `p` is inside the area, by the even-odd rule over all rings (false for a strip).
    fn contains(&self, p: Point) -> bool {
        let Outline::Ring { outer, holes } = &self.outline else {
            return false;
        };
        let mut inside = false;
        for ring in std::iter::once(outer).chain(holes) {
            let mut j = ring.len().saturating_sub(1);
            for (i, a) in ring.iter().enumerate() {
                if let Some(b) = ring.get(j)
                    && (a.1 > p.1) != (b.1 > p.1)
                    && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0
                {
                    inside = !inside;
                }
                j = i;
            }
        }
        inside
    }

    /// The distance from the edge of the shape; below 0 inside.
    fn signed_distance(&self, p: Point) -> f64 {
        let near = self
            .edges()
            .iter()
            .map(|&(a, b)| segment_distance(p, a, b))
            .fold(f64::INFINITY, f64::min);
        if self.is_ring() {
            if self.contains(p) { -near } else { near }
        } else {
            near - self.half_m
        }
    }
}

/// Whether the segment `c`-`p` crosses `a`-`b` (a vertex on the line counts for one side only, so a crossing at a
/// vertex is counted once).
fn crosses(c: Point, p: Point, a: Point, b: Point) -> bool {
    let side =
        |o: Point, d: Point, q: Point| (d.0 - o.0) * (q.1 - o.1) - (d.1 - o.1) * (q.0 - o.0) > 0.0;
    side(c, p, a) != side(c, p, b) && side(a, b, c) != side(a, b, p)
}

/// Where the vegetation may not stand, by form: see [`Surroundings`] for what goes in.
#[derive(Debug, Clone)]
pub struct ExclusionMask {
    size: f64,
    cell: f64,
    n: usize,
    buckets: Vec<Bucket>,
    shapes: Vec<Prepared>,
}

impl ExclusionMask {
    /// Builds the mask of `surroundings` for a map of `map_size_m` metres a side. Shapes with a coordinate that is not
    /// finite lose the edges that use it.
    #[must_use]
    pub fn new(surroundings: &Surroundings, map_size_m: f64) -> ExclusionMask {
        let size = if map_size_m.is_finite() && map_size_m > 0.0 {
            map_size_m
        } else {
            BUCKET_M
        };
        let n = index_of((size / BUCKET_M).ceil(), MAX_BUCKETS).max(1);
        let n = n.min(MAX_BUCKETS);
        let mut mask = ExclusionMask {
            size,
            cell: size / f64_of(n),
            n,
            buckets: vec![Bucket::default(); n * n],
            shapes: Vec::with_capacity(surroundings.kept.len()),
        };
        for kept in &surroundings.kept {
            mask.add(kept);
        }
        mask
    }

    fn add(&mut self, kept: &KeptShape) {
        let (Ok(id), half_m) = (
            u32::try_from(self.shapes.len()),
            match &kept.outline {
                Outline::Strip { half_m, .. } if half_m.is_finite() && *half_m > 0.0 => *half_m,
                _ => 0.0,
            },
        ) else {
            return;
        };
        let prepared = Prepared {
            kind: kept.kind,
            trees_m: kept.trees_m,
            bushes_m: kept.bushes_m,
            half_m,
            // only lines have crowns kept away: an area's inside is not looked at
            crown_air_m: kept.crown_air_m.filter(|air| {
                air.is_finite() && *air >= 0.0 && matches!(kept.outline, Outline::Strip { .. })
            }),
            outline: kept.outline.clone(),
        };
        let reach = prepared.reach();
        let edges = prepared.edges();
        let mut touched: std::collections::BTreeSet<(usize, usize)> =
            std::collections::BTreeSet::new();
        let (mut low, mut high) = (
            (f64::INFINITY, f64::INFINITY),
            (f64::NEG_INFINITY, f64::NEG_INFINITY),
        );
        for &(a, b) in &edges {
            let (x0, x1) = (a.0.min(b.0) - reach, a.0.max(b.0) + reach);
            let (y0, y1) = (a.1.min(b.1) - reach, a.1.max(b.1) + reach);
            low = (low.0.min(x0), low.1.min(y0));
            high = (high.0.max(x1), high.1.max(y1));
            let (Some((i0, i1)), Some((j0, j1))) = (self.range(x0, x1), self.range(y0, y1)) else {
                continue;
            };
            for j in j0..=j1 {
                for i in i0..=i1 {
                    if let Some(bucket) = self.buckets.get_mut(j * self.n + i) {
                        bucket.edges.push(Edge { shape: id, a, b });
                        touched.insert((i, j));
                    }
                }
            }
        }
        if prepared.is_ring()
            && let (Some((i0, i1)), Some((j0, j1))) =
                (self.range(low.0, high.0), self.range(low.1, high.1))
        {
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let centre = self.centre(i, j);
                    let inside = prepared.contains(centre);
                    if (inside || touched.contains(&(i, j)))
                        && let Some(bucket) = self.buckets.get_mut(j * self.n + i)
                    {
                        bucket.rings.push(RingCell {
                            shape: id,
                            centre_inside: inside,
                        });
                    }
                }
            }
        }
        self.shapes.push(prepared);
    }

    /// The buckets along one axis that `[lo, hi]` touches, `None` when it lies off the map.
    fn range(&self, lo: f64, hi: f64) -> Option<(usize, usize)> {
        if !(lo.is_finite() && hi.is_finite()) || hi < 0.0 || lo > self.size {
            return None;
        }
        Some((
            self.bucket_of(lo.max(0.0)),
            self.bucket_of(hi.min(self.size)),
        ))
    }

    fn bucket_of(&self, v: f64) -> usize {
        index_of((v / self.cell).floor(), self.n - 1)
    }

    fn centre(&self, i: usize, j: usize) -> Point {
        ((f64_of(i) + 0.5) * self.cell, (f64_of(j) + 0.5) * self.cell)
    }

    fn on_map(&self, at: Point) -> bool {
        (0.0..=self.size).contains(&at.0) && (0.0..=self.size).contains(&at.1)
    }

    /// Whether `at` is inside the ring that `cell` knows, by the edges of its bucket.
    fn inside(bucket: &Bucket, cell: RingCell, at: Point, centre: Point) -> bool {
        let crossings = bucket
            .edges
            .iter()
            .filter(|e| e.shape == cell.shape && crosses(centre, at, e.a, e.b))
            .count();
        cell.centre_inside != (crossings % 2 == 1)
    }

    /// Whether a tree or a bush may not stand at `at`: it is inside a shape or nearer to its edge than the shape's
    /// keep-free distance for that form. A shape that keeps 0 free for the form keeps nothing free for it.
    #[must_use]
    pub fn blocked(&self, at: (f64, f64), form: Form) -> bool {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return false;
        }
        if !self.on_map(at) {
            return self
                .shapes
                .iter()
                .any(|s| s.keep(form) > 0.0 && s.signed_distance(at) < s.keep(form));
        }
        let (i, j) = (self.bucket_of(at.0), self.bucket_of(at.1));
        let Some(bucket) = self.buckets.get(j * self.n + i) else {
            return false;
        };
        for e in &bucket.edges {
            let Some(s) = self.shapes.get(e.shape as usize) else {
                continue;
            };
            let keep = s.keep(form);
            if keep > 0.0 && segment_distance(at, e.a, e.b) - s.half_m < keep {
                return true;
            }
        }
        let centre = self.centre(i, j);
        bucket.rings.iter().any(|&cell| {
            self.shapes
                .get(cell.shape as usize)
                .is_some_and(|s| s.keep(form) > 0.0)
                && Self::inside(bucket, cell, at, centre)
        })
    }

    /// Whether a crown of `radius_m` at `at` comes nearer than its `crown_air_m` to a line that has one.
    #[must_use]
    pub fn crown_blocked(&self, at: (f64, f64), radius_m: f64) -> bool {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return false;
        }
        let radius = if radius_m.is_finite() {
            radius_m.clamp(0.0, MAX_CROWN_M)
        } else {
            0.0
        };
        // a place off the map looks at the bucket at the border, which holds every line whose reach covers both
        let (i, j) = (self.bucket_of(at.0), self.bucket_of(at.1));
        let Some(bucket) = self.buckets.get(j * self.n + i) else {
            return false;
        };
        bucket.edges.iter().any(|e| {
            self.shapes.get(e.shape as usize).is_some_and(|s| {
                s.crown_air_m
                    .is_some_and(|air| segment_distance(at, e.a, e.b) - s.half_m < radius + air)
            })
        })
    }

    /// The nearest shape within `within_m` of `at`: its kind and the distance to its edge (below 0 inside it). The
    /// distance is the same for trees and bushes; ties go to the shape that was added first.
    #[must_use]
    pub fn nearest(&self, at: (f64, f64), within_m: f64) -> Option<(KeepKind, f64)> {
        self.nearest_of(at, within_m, |_| true)
    }

    /// [`ExclusionMask::nearest`] among the shapes whose kind `wanted` takes.
    pub(crate) fn nearest_of(
        &self,
        at: (f64, f64),
        within_m: f64,
        wanted: impl Fn(KeepKind) -> bool,
    ) -> Option<(KeepKind, f64)> {
        if !(at.0.is_finite() && at.1.is_finite() && within_m.is_finite() && within_m >= 0.0) {
            return None;
        }
        let mut candidates: Vec<usize> = if self.on_map(at) {
            let mut found = Vec::new();
            if let (Some((i0, i1)), Some((j0, j1))) = (
                self.range(at.0 - within_m, at.0 + within_m),
                self.range(at.1 - within_m, at.1 + within_m),
            ) {
                for j in j0..=j1 {
                    for i in i0..=i1 {
                        if let Some(bucket) = self.buckets.get(j * self.n + i) {
                            found.extend(bucket.edges.iter().map(|e| e.shape as usize));
                            found.extend(bucket.rings.iter().map(|c| c.shape as usize));
                        }
                    }
                }
            }
            found
        } else {
            (0..self.shapes.len()).collect()
        };
        candidates.sort_unstable();
        candidates.dedup();
        candidates
            .into_iter()
            .filter_map(|i| {
                let s = self.shapes.get(i).filter(|s| wanted(s.kind))?;
                let d = s.signed_distance(at);
                (d <= within_m).then_some((i, s.kind, d))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)))
            .map(|(_, kind, d)| (kind, d))
    }
}

/// A non-negative, finite `v` as an index, at most `max`.
fn index_of(v: f64, max: usize) -> usize {
    if !(v.is_finite() && v > 0.0) {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "v is finite and positive, and the result is clamped to max"
    )]
    let i = v.min(f64_of(max)) as usize;
    i.min(max)
}

fn f64_of(i: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "bucket counts are below 2^53")]
    let v = i as f64;
    v
}
