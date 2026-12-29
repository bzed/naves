// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bounded faces of the road graph: the blocks the roads enclose, found by walking the half-edges of the graph
//! (a doubly connected edge list over the sorted arms of every node).
//!
//! Bridges and tunnels take no part in the walk: a road that passes over or under a block does not divide it.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use super::sidepath::segment_distance;
use crate::catalog::Family;
use crate::roadnet::{RoadGraph, polyline_length};

/// A segment shorter than this does not give a direction (metres).
const EPS_M: f64 = 1e-6;

/// How many steps the box of a face is divided into each way by [`free_radius`].
const GRID_STEPS: u32 = 64;

/// The smallest step of that grid (metres).
const GRID_STEP_MIN_M: f64 = 0.25;

/// One bounded face: its boundary in walking order (stretch index, true if walked from start to end).
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// The stretches around the face, with the face on the left of the walking direction.
    pub boundary: Vec<(usize, bool)>,
    /// Stretches the walk of this face passes in both directions (dead ends and what hangs on them), sorted.
    pub spurs: Vec<usize>,
    /// The area inside the boundary in square metres.
    pub area_m2: f64,
    /// The length of the boundary in metres.
    pub perimeter_m: f64,
}

/// One end of a stretch as seen from a node: the stretch walked away from the node.
#[derive(Clone, Copy)]
struct Arm {
    stretch: usize,
    forward: bool,
    angle: f64,
}

/// The points of the half-edge in walking order.
fn walked(graph: &RoadGraph, stretch: usize, forward: bool) -> Vec<(f64, f64)> {
    let mut points = graph
        .stretches
        .get(stretch)
        .map(|s| s.points.clone())
        .unwrap_or_default();
    if !forward {
        points.reverse();
    }
    points
}

/// The heading of the first segment longer than [`EPS_M`], or `None` for a stretch that has none.
fn heading(points: &[(f64, f64)]) -> Option<f64> {
    let first = points.first()?;
    points.iter().skip(1).find_map(|p| {
        let (dx, dy) = (p.0 - first.0, p.1 - first.1);
        (dx.hypot(dy) > EPS_M || dx.is_nan() || dy.is_nan()).then(|| dy.atan2(dx))
    })
}

impl Face {
    /// The corners of the boundary in order, without the closing repeat of the first one. Spurs are not in it.
    #[must_use]
    pub fn polygon(&self, graph: &RoadGraph) -> Vec<(f64, f64)> {
        let mut polygon: Vec<(f64, f64)> = Vec::new();
        for &(stretch, forward) in &self.boundary {
            let points = walked(graph, stretch, forward);
            let skip = usize::from(!polygon.is_empty());
            polygon.extend(points.into_iter().skip(skip));
        }
        if polygon.len() > 1 && polygon.first() == polygon.last() {
            polygon.pop();
        }
        polygon
    }

    /// The centre of the area of the face; the mean of the corners for a face without area.
    #[must_use]
    pub fn middle(&self, graph: &RoadGraph) -> (f64, f64) {
        let polygon = self.polygon(graph);
        let n = polygon.len();
        let (mut cx, mut cy, mut twice_area) = (0.0, 0.0, 0.0);
        for (i, a) in polygon.iter().enumerate() {
            let b = polygon.get((i + 1) % n.max(1)).unwrap_or(a);
            let cross = a.0 * b.1 - b.0 * a.1;
            twice_area += cross;
            cx += (a.0 + b.0) * cross;
            cy += (a.1 + b.1) * cross;
        }
        if twice_area.abs() > EPS_M {
            (cx / (3.0 * twice_area), cy / (3.0 * twice_area))
        } else {
            let count = f64::from(u32::try_from(n.max(1)).unwrap_or(u32::MAX));
            let (sx, sy) = polygon
                .iter()
                .fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
            (sx / count, sy / count)
        }
    }
}

/// The signed area of a polygon (positive if it runs counter-clockwise).
fn signed_area(polygon: &[(f64, f64)]) -> f64 {
    let n = polygon.len();
    let mut twice = 0.0;
    for (i, a) in polygon.iter().enumerate() {
        if let Some(b) = polygon.get((i + 1) % n) {
            twice += a.0 * b.1 - b.0 * a.1;
        }
    }
    twice / 2.0
}

/// Whether the polygon has a point that is not a number and at least three distinct points.
fn usable(polygon: &[(f64, f64)]) -> bool {
    if polygon.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return false;
    }
    let mut sorted = polygon.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    sorted.dedup();
    sorted.len() >= 3
}

/// The bounded faces of the graph, sorted by the lowest stretch index on the boundary, then by area.
///
/// Bridge and tunnel stretches and stretches without a direction (all points equal) take no part. A stretch walked
/// in both directions by one face is a spur of it. A face whose polygon has a point that is not finite or fewer
/// than three distinct points is left out.
#[must_use]
pub fn faces(graph: &RoadGraph) -> Vec<Face> {
    // the arms of every node, and each half-edge's place in them
    let mut arms: BTreeMap<i64, Vec<Arm>> = BTreeMap::new();
    for (index, s) in graph.stretches.iter().enumerate() {
        if s.bridge || s.tunnel {
            continue;
        }
        for forward in [true, false] {
            let Some(angle) = heading(&walked(graph, index, forward)) else {
                continue;
            };
            let node = if forward { s.start } else { s.end };
            arms.entry(node).or_default().push(Arm {
                stretch: index,
                forward,
                angle,
            });
        }
    }
    for list in arms.values_mut() {
        list.sort_by(|a, b| {
            a.angle
                .total_cmp(&b.angle)
                .then(a.stretch.cmp(&b.stretch))
                .then(b.forward.cmp(&a.forward))
        });
    }
    // half-edge -> the half-edge after it (the arm before the one it arrives by)
    let mut next: BTreeMap<(usize, bool), (usize, bool)> = BTreeMap::new();
    for list in arms.values() {
        let n = list.len();
        for (k, arm) in list.iter().enumerate() {
            // arriving by the twin of `arm`: the half-edge that arrives at this node is (stretch, !forward)
            let before = list.get((k + n - 1) % n).unwrap_or(arm);
            next.insert(
                (arm.stretch, !arm.forward),
                (before.stretch, before.forward),
            );
        }
    }
    let mut seen: BTreeSet<(usize, bool)> = BTreeSet::new();
    let mut out = Vec::new();
    for &start in next.keys() {
        if seen.contains(&start) {
            continue;
        }
        let mut walk = vec![start];
        seen.insert(start);
        let mut at = start;
        while let Some(&after) = next.get(&at) {
            if after == start || seen.contains(&after) {
                break;
            }
            seen.insert(after);
            walk.push(after);
            at = after;
        }
        if let Some(face) = face_of(graph, walk) {
            out.push(face);
        }
    }
    out.sort_by(|a, b| {
        lowest(a)
            .cmp(&lowest(b))
            .then(a.area_m2.total_cmp(&b.area_m2))
    });
    out
}

fn lowest(face: &Face) -> usize {
    face.boundary
        .iter()
        .map(|b| b.0)
        .min()
        .unwrap_or(usize::MAX)
}

/// The face a closed walk bounds, if it is a usable bounded one.
fn face_of(graph: &RoadGraph, walk: Vec<(usize, bool)>) -> Option<Face> {
    let mut spurs: Vec<usize> = walk
        .iter()
        .filter(|&&(s, f)| walk.contains(&(s, !f)))
        .map(|&(s, _)| s)
        .collect();
    spurs.sort_unstable();
    spurs.dedup();
    let boundary: Vec<(usize, bool)> = walk
        .into_iter()
        .filter(|(s, _)| spurs.binary_search(s).is_err())
        .collect();
    if boundary.is_empty() {
        return None;
    }
    let face = Face {
        perimeter_m: boundary
            .iter()
            .filter_map(|&(s, _)| graph.stretches.get(s))
            .map(|s| polyline_length(&s.points))
            .sum(),
        area_m2: 0.0,
        boundary,
        spurs,
    };
    let polygon = face.polygon(graph);
    if !usable(&polygon) {
        return None;
    }
    let area = signed_area(&polygon);
    // the walk with the face on the left runs counter-clockwise; the outside of a component runs the other way
    (area.partial_cmp(&0.0) == Some(Ordering::Greater)).then_some(Face {
        area_m2: area,
        ..face
    })
}

/// A boundary segment (start, end) and half the width of its road.
pub(crate) type HalfWidthSegment = ((f64, f64), (f64, f64), f64);

/// Whether `p` is inside the polygon (even-odd rule).
pub(crate) fn inside(polygon: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut inside = false;
    let mut previous = polygon.last();
    for b in polygon {
        if let Some(a) = previous
            && (a.1 > p.1) != (b.1 > p.1)
            && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0
        {
            inside = !inside;
        }
        previous = Some(b);
    }
    inside
}

/// How many steps of at least [`GRID_STEP_MIN_M`] fit into `extent`, at most [`GRID_STEPS`], at least one.
pub(crate) fn steps(extent: f64) -> u32 {
    let fit = (extent / GRID_STEP_MIN_M).floor();
    (1..=GRID_STEPS)
        .rev()
        .find(|&n| f64::from(n) <= fit)
        .unwrap_or(1)
}

/// The largest free ground inside a face: the walk below over its polygon, with the half widths of its boundary.
#[must_use]
pub fn free_radius(graph: &RoadGraph, face: &Face, widths: &dyn Fn(Family) -> f64) -> f64 {
    let polygon = face.polygon(graph);
    // (segment start, segment end, half width) of every boundary segment
    let mut segments: Vec<HalfWidthSegment> = Vec::new();
    for &(index, _) in &face.boundary {
        let Some(stretch) = graph.stretches.get(index) else {
            continue;
        };
        let half = widths(stretch.family) / 2.0;
        segments.extend(stretch.points.windows(2).filter_map(|w| {
            let (a, b) = (w.first()?, w.get(1)?);
            Some((*a, *b, half))
        }));
    }
    free_radius_of(&[&polygon[..]], &segments)
}

/// The largest free ground inside a block that is more than one face: the maximum, over the points of a grid inside
/// one of `polygons` (the box of the block divided into 64 steps each way, a step not smaller than 0.25 m, sampled at
/// the middle of each cell), of the minimum over `segments` of the distance to the segment minus half the width of its
/// road. Negative if the roads cover the ground; `f64::NEG_INFINITY` if no grid point is inside and for a block
/// without a polygon.
#[must_use]
pub(crate) fn free_radius_of(polygons: &[&[(f64, f64)]], segments: &[HalfWidthSegment]) -> f64 {
    let (mut lo, mut hi) = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for p in polygons.iter().flat_map(|polygon| polygon.iter()) {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    if !(lo.0.is_finite() && lo.1.is_finite() && hi.0.is_finite() && hi.1.is_finite()) {
        return f64::NEG_INFINITY;
    }
    let (nx, ny) = (steps(hi.0 - lo.0), steps(hi.1 - lo.1));
    let (sx, sy) = ((hi.0 - lo.0) / f64::from(nx), (hi.1 - lo.1) / f64::from(ny));
    let mut best = f64::NEG_INFINITY;
    for i in 0..nx {
        for j in 0..ny {
            let p = (
                lo.0 + (f64::from(i) + 0.5) * sx,
                lo.1 + (f64::from(j) + 0.5) * sy,
            );
            if !polygons.iter().any(|polygon| inside(polygon, p)) {
                continue;
            }
            let free = segments
                .iter()
                .map(|&(a, b, half)| segment_distance(p, a, b) - half)
                .fold(f64::INFINITY, f64::min);
            if free > best {
                best = free;
            }
        }
    }
    best
}
