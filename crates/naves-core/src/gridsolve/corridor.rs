// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which grid vertices the solve may move: the corridor a road network needs around itself.

use std::collections::{BTreeMap, BTreeSet};

use crate::bridgeground::BridgeSpan;
use crate::heightmap::Heightmap;
use crate::limits;
use crate::lot::segment_distance;
use crate::profile::RoadStrip;

use super::GridSolveError;
use super::constants::{MARGIN_MAX_M, MARGIN_MIN_CELLS, MAX_UNKNOWNS};

/// The terrain grid vertices the grid height solve touches around a set of roads.
///
/// Unknown `k` is `vertices[k]`, so the solve numbers its unknowns in ascending order of the heightmap index, which
/// is the row order of the grid; the result is deterministic, and the same corridor always gives the same numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Corridor {
    /// Indices into [`Heightmap::h`], sorted ascending; unknown `k` is `vertices[k]`.
    pub vertices: Vec<usize>,
    /// Vertex index into [`Heightmap::h`] → unknown number, the inverse of `vertices`.
    pub unknown_of: BTreeMap<usize, usize>,
    /// The unknown numbers on the corridor's outer border, sorted: an unknown with a neighbour that lies outside the
    /// grid or outside the corridor. They are what the solve holds to the ground it found, so that the corridor has
    /// an edge to fall away from.
    pub edge: Vec<usize>,
    /// The vertices of the corridor that a road edit holds at their height: fixed, not unknowns. Sorted, and not
    /// part of `vertices`.
    pub fixed: Vec<usize>,
}

/// The corridor of `strips` on `base`, with at most [`MAX_UNKNOWNS`] unknowns. See [`corridor_limited`].
///
/// # Errors
///
/// [`GridSolveError`] as [`corridor_limited`] returns it.
pub fn corridor(
    base: &Heightmap,
    strips: &[RoadStrip],
    spans: &[BridgeSpan],
    held: &[bool],
) -> Result<Corridor, GridSolveError> {
    corridor_limited(base, strips, spans, held, MAX_UNKNOWNS)
}

/// The corridor of `strips` on `base`: every vertex within a road's half width and a margin of it is in the
/// corridor, and so is the ground beside it that a cutting or an embankment needs.
///
/// The margin beside segment `k` of a strip is
///
/// ```text
/// min(MARGIN_MAX_M, MARGIN_MIN_CELLS · cell + earthwork_allowance_m(s) − earthwork_allowance_m(0))
/// ```
///
/// with `s` the segment's side slope (`side_slope`, 0 where the strip says none), so 12 m on flat ground with 4 m
/// cells, growing with the side slope up to the cap: the steeper the ground across the road, the more room a bank
/// needs. A vertex within the half width plus the margin of a segment, measured to the closed segment, is in the
/// corridor. A segment that is a bridge deck adds nothing of its own; the ground under a deck comes from `spans`,
/// which add every vertex within the widest half width of the part (its deck, or what hangs below that) plus
/// [`MARGIN_MIN_CELLS`] cells of the span, measured to the closed segment from its first to its second port. The
/// build checks the ground within that width (see [`crate::conform::spans_above_underside`]), so every vertex it
/// counts as in a deck is a vertex the solve may move.
///
/// The corridors of all segments are one set, so where two roads meet or run side by side they share their
/// vertices. A vertex that `held` says an edit holds is in [`Corridor::fixed`], not among the unknowns. Every
/// vertex of the corridor needs a ground height in `base`, since the solve moves the ground it found.
///
/// # Errors
///
/// [`GridSolveError::Invalid`] when the heightmap is not `size · size` heights, the terrain cell is not a positive
/// number of metres, `held` is neither empty nor `size · size` long, a strip has a half width or a joint that is no
/// number, or a vertex of the corridor has no ground height (that vertex is named). [`GridSolveError::TooLarge`]
/// when the corridor has more than `limit` unknowns.
pub fn corridor_limited(
    base: &Heightmap,
    strips: &[RoadStrip],
    spans: &[BridgeSpan],
    held: &[bool],
    limit: usize,
) -> Result<Corridor, GridSolveError> {
    corridor_widths(
        base,
        strips,
        &|strip, _| strip.half_width,
        spans,
        held,
        limit,
    )
}

/// [`corridor_limited`] with the half width of each segment given by `half_width(strip, k)` (segment `k` of the
/// strip) instead of the strip's own: a railway's bed is wider where it has two tracks.
///
/// # Errors
///
/// As [`corridor_limited`].
pub(super) fn corridor_widths(
    base: &Heightmap,
    strips: &[RoadStrip],
    half_width: &dyn Fn(&RoadStrip, usize) -> f64,
    spans: &[BridgeSpan],
    held: &[bool],
    limit: usize,
) -> Result<Corridor, GridSolveError> {
    let (size, cell) = grid_of(base, held)?;
    let union = footprints(base, strips, half_width, spans, cell)?;
    for &index in &union {
        // an edit may hold a vertex, but it cannot give it a height: the ground under the corridor is what the
        // solve moves, so it has to be there
        let height = base.h.get(index).copied().unwrap_or(f32::NAN);
        if !height.is_finite() {
            let (col, row) = (index % size, index / size);
            return Err(invalid(format!(
                "no ground height at vertex (col {col}, row {row})"
            )));
        }
    }
    let mut unknown: Vec<usize> = Vec::new();
    let mut fixed: Vec<usize> = Vec::new();
    for &index in &union {
        if held.get(index).copied().unwrap_or(false) {
            fixed.push(index);
        } else {
            unknown.push(index);
        }
    }
    if unknown.len() > limit {
        return Err(GridSolveError::TooLarge {
            unknowns: unknown.len(),
            limit,
        });
    }
    let edge = borders(&unknown, &union, size);
    let unknown_of: BTreeMap<usize, usize> = unknown
        .iter()
        .enumerate()
        .map(|(k, &index)| (index, k))
        .collect();
    Ok(Corridor {
        vertices: unknown,
        unknown_of,
        edge,
        fixed,
    })
}

/// The vertices of the beds of the railways of `strips`: within the half width of a segment of a railway that is no bridge
/// deck and no abandoned line's path (`is_track(k)` says it of segment `k` of a strip), sorted; and, where the water holds
/// one (`wet` says it of a vertex), the corners of every cell the bed crosses, which come back a second time on their own.
///
/// A railway's height is a constant for the water and for the roads (the maintainer's rule: the track never gives way), so
/// no row of the water binds these vertices and no bed the water holds fixes them. The height of the track is read between
/// the four corners of the cell it runs in, and a corner can lie outside the half width of its bed: held as the water's bed
/// beside the track, it pulled the track toward the river by metres (review finding R2). So where the water holds a corner of
/// a cell the bed crosses, all four are the track's. Where it holds none the set is the vertices within the half width
/// alone, which is what it was without the water.
pub(super) fn rail_footprint(
    base: &Heightmap,
    strips: &[RoadStrip],
    half_width: &dyn Fn(&RoadStrip, usize) -> f64,
    is_track: &dyn Fn(&RoadStrip, usize) -> bool,
    wet: &dyn Fn(usize) -> bool,
) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let cell = f64::from(base.cell_m);
    let mut set = BTreeSet::new();
    let mut widened = BTreeSet::new();
    if !cell.is_finite() || cell <= 0.0 {
        return (set, widened);
    }
    for strip in strips {
        for k in 0..strip.joints.len().saturating_sub(1) {
            if strip.bridge.get(k).copied().unwrap_or(false) || !is_track(strip, k) {
                continue;
            }
            let (Some(a), Some(b)) = (strip.joints.get(k), strip.joints.get(k + 1)) else {
                continue;
            };
            if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
                continue;
            }
            let radius = half_width(strip, k);
            if radius.is_finite() {
                capsule(&mut set, base, cell, (a.0, a.1), (b.0, b.1), radius);
                wet_cells(
                    &mut widened,
                    base,
                    cell,
                    (a.0, a.1),
                    (b.0, b.1),
                    radius,
                    wet,
                );
            }
        }
    }
    widened.retain(|vertex| !set.contains(vertex));
    set.extend(widened.iter().copied());
    (set, widened)
}

/// Adds the four corners of every cell the bed of the segment `a`–`b` (the points within `radius` of it) crosses, where
/// `wet` says one of the four is the water's.
fn wet_cells(
    out: &mut BTreeSet<usize>,
    base: &Heightmap,
    cell: f64,
    a: (f64, f64),
    b: (f64, f64),
    radius: f64,
    wet: &dyn Fn(usize) -> bool,
) {
    let size = base.size;
    if size < 2 || !radius.is_finite() {
        return;
    }
    let radius = radius.max(0.0);
    let last_cell = size - 2;
    let first = |value: f64| first_vertex(value.max(0.0) / cell, size).min(last_cell);
    let last = |value: f64| first_vertex(value.max(0.0) / cell, size).min(last_cell);
    let (c_lo, c_hi) = (first(a.0.min(b.0) - radius), last(a.0.max(b.0) + radius));
    let (r_lo, r_hi) = (first(a.1.min(b.1) - radius), last(a.1.max(b.1) + radius));
    for row in r_lo..=r_hi {
        for col in c_lo..=c_hi {
            let lo = (f64::from(col) * cell, f64::from(row) * cell);
            let hi = (lo.0 + cell, lo.1 + cell);
            if !segment_near_cell(a, b, lo, hi, radius) {
                continue;
            }
            let corners = [
                (col, row),
                (col + 1, row),
                (col, row + 1),
                (col + 1, row + 1),
            ];
            let indices: Vec<usize> = corners
                .iter()
                .filter_map(|&(c, r)| vertex_index(size, c, r))
                .collect();
            if indices.iter().any(|&vertex| wet(vertex)) {
                out.extend(indices);
            }
        }
    }
}

/// Whether the closed segment `a`–`b` comes within `radius` of the square of corners `lo` and `hi`.
fn segment_near_cell(
    a: (f64, f64),
    b: (f64, f64),
    lo: (f64, f64),
    hi: (f64, f64),
    radius: f64,
) -> bool {
    let gap = |p: (f64, f64)| {
        let dx = (lo.0 - p.0).max(0.0).max(p.0 - hi.0);
        let dy = (lo.1 - p.1).max(0.0).max(p.1 - hi.1);
        dx.hypot(dy)
    };
    if gap(a) <= radius || gap(b) <= radius {
        return true;
    }
    let corners = [lo, (hi.0, lo.1), (lo.0, hi.1), hi];
    if corners
        .iter()
        .any(|&corner| segment_distance(corner, a, b) <= radius)
    {
        return true;
    }
    // the segment runs across the square: it passes through the part of it between the two slabs
    let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
    for (start, step, from, to) in [(a.0, b.0 - a.0, lo.0, hi.0), (a.1, b.1 - a.1, lo.1, hi.1)] {
        if step.abs() < 1e-12 {
            if start < from || start > to {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((from - start) / step, (to - start) / step);
        enter = enter.max(t0.min(t1));
        leave = leave.min(t0.max(t1));
        if enter > leave {
            return false;
        }
    }
    true
}

/// The number of vertices a side and the cell size of `base` in metres, checked against the heights it carries and
/// against `held`.
fn grid_of(base: &Heightmap, held: &[bool]) -> Result<(usize, f64), GridSolveError> {
    let size = usize::try_from(base.size)
        .map_err(|e| invalid(format!("the terrain size {} does not fit: {e}", base.size)))?;
    let vertices = size
        .checked_mul(size)
        .ok_or_else(|| invalid(format!("a terrain of {size} vertices a side is too large")))?;
    if base.h.len() != vertices {
        return Err(invalid(format!(
            "the heightmap has {} heights, not size · size = {vertices}",
            base.h.len()
        )));
    }
    let cell = f64::from(base.cell_m);
    if !cell.is_finite() || cell <= 0.0 {
        return Err(invalid(format!(
            "the terrain cell is {cell} m, not a positive number of metres"
        )));
    }
    if !held.is_empty() && held.len() != vertices {
        return Err(invalid(format!(
            "held has {} entries, not size · size = {vertices}",
            held.len()
        )));
    }
    Ok((size, cell))
}

/// The union of the footprints of all road segments that are no bridge and of the ground under every bridge span,
/// as heightmap indices.
fn footprints(
    base: &Heightmap,
    strips: &[RoadStrip],
    half_width_of: &dyn Fn(&RoadStrip, usize) -> f64,
    spans: &[BridgeSpan],
    cell: f64,
) -> Result<BTreeSet<usize>, GridSolveError> {
    let mut union: BTreeSet<usize> = BTreeSet::new();
    for strip in strips {
        if !strip.half_width.is_finite() {
            return Err(invalid(format!(
                "a road has half width {}, which is no number",
                strip.half_width
            )));
        }
        for (k, joint) in strip.joints.iter().enumerate() {
            if !joint.0.is_finite() || !joint.1.is_finite() {
                return Err(invalid(format!(
                    "joint {k} of a road is at ({}, {}), which is no position",
                    joint.0, joint.1
                )));
            }
        }
        for k in 0..strip.joints.len().saturating_sub(1) {
            if strip.bridge.get(k).copied().unwrap_or(false) {
                continue;
            }
            let (Some(a), Some(b)) = (strip.joints.get(k), strip.joints.get(k + 1)) else {
                continue;
            };
            let slope = strip.side_slope.get(k).copied().unwrap_or(0.0);
            let half_width = half_width_of(strip, k);
            if !half_width.is_finite() {
                return Err(invalid(format!(
                    "a road has half width {half_width}, which is no number"
                )));
            }
            let radius = half_width + margin_m(cell, slope);
            capsule(&mut union, base, cell, (a.0, a.1), (b.0, b.1), radius);
        }
    }
    under_spans(&mut union, base, cell, spans);
    Ok(union)
}

/// Adds the ground under every span of `spans` to `union`: every vertex within [`widest_half_width`] plus
/// [`MARGIN_MIN_CELLS`] cells of the span from its first port to its second. A span without a direction covers
/// nothing.
fn under_spans(union: &mut BTreeSet<usize>, base: &Heightmap, cell: f64, spans: &[BridgeSpan]) {
    for span in spans {
        if span.axes().is_none() {
            continue;
        }
        let half_width = widest_half_width(span);
        if !half_width.is_finite() {
            continue;
        }
        let radius = half_width + MARGIN_MIN_CELLS * cell;
        capsule(
            union,
            base,
            cell,
            (span.first.0, span.first.1),
            (span.second.0, span.second.1),
            radius,
        );
    }
}

/// The widest place `span` reaches from its axis: its deck's half width, or what hangs below the deck there,
/// whichever is wider. It is what [`crate::conform`] walks the ground under the deck at, so
/// [`MARGIN_MIN_CELLS`] cells beyond it hold every vertex the build counts as in the deck.
fn widest_half_width(span: &BridgeSpan) -> f64 {
    let widest = span
        .shape
        .underside
        .half_width
        .iter()
        .fold(span.shape.deck_half_width, |widest, across| {
            widest.max(*across)
        });
    widest.max(0.0)
}

/// The unknown numbers with a neighbour that is outside the grid or outside the corridor, in ascending order.
fn borders(unknown: &[usize], union: &BTreeSet<usize>, size: usize) -> Vec<usize> {
    let mut edge: Vec<usize> = Vec::new();
    for (k, &index) in unknown.iter().enumerate() {
        let (col, row) = (index % size, index / size);
        let inside = |c: Option<usize>, r: Option<usize>| {
            let (Some(c), Some(r)) = (c, r) else {
                return false;
            };
            if c >= size || r >= size {
                return false;
            }
            r.checked_mul(size)
                .and_then(|at| at.checked_add(c))
                .is_some_and(|at| union.contains(&at))
        };
        if !inside(col.checked_sub(1), Some(row))
            || !inside(col.checked_add(1), Some(row))
            || !inside(Some(col), row.checked_sub(1))
            || !inside(Some(col), row.checked_add(1))
        {
            edge.push(k);
        }
    }
    edge
}

/// An invalid input to the solve, saying what and where.
fn invalid(what: String) -> GridSolveError {
    GridSolveError::Invalid { what }
}

/// How far the corridor reaches beyond a road's half width on ground whose side slope is `side_slope`: three cells
/// plus what [`limits::earthwork_allowance_m`] allows on that slope beyond flat ground, capped at
/// [`MARGIN_MAX_M`]. A NaN slope has no ground data behind it and gets the flat margin.
fn margin_m(cell: f64, side_slope: f64) -> f64 {
    let extra = limits::earthwork_allowance_m(side_slope) - limits::earthwork_allowance_m(0.0);
    (MARGIN_MIN_CELLS * cell + extra).min(MARGIN_MAX_M)
}

/// Adds every grid vertex within `radius` of the closed segment `a`–`b` to `union`.
fn capsule(
    union: &mut BTreeSet<usize>,
    base: &Heightmap,
    cell: f64,
    a: (f64, f64),
    b: (f64, f64),
    radius: f64,
) {
    near_segment(base, cell, a, b, radius, &mut |index, _, _| {
        union.insert(index);
    });
}

/// Calls `visit` for every grid vertex within `radius` of the closed segment `a`–`b` with its flat index in
/// [`Heightmap::h`], its distance to the segment and how far along the segment the nearest point lies (`0` at `a`,
/// `1` at `b`, clamped).
///
/// Only the vertices in the segment's bounding box grown by `radius` are tested, so a long map with a short road
/// costs what the road costs, and the box is clipped to the grid.
pub(crate) fn near_segment(
    base: &Heightmap,
    cell: f64,
    a: (f64, f64),
    b: (f64, f64),
    radius: f64,
    visit: &mut dyn FnMut(usize, f64, f64),
) {
    let size = base.size;
    let radius = radius.max(0.0);
    let map = f64::from(size.saturating_sub(1)) * cell;
    let (x_lo, x_hi) = (a.0.min(b.0) - radius, a.0.max(b.0) + radius);
    let (y_lo, y_hi) = (a.1.min(b.1) - radius, a.1.max(b.1) + radius);
    let c_lo = first_vertex(x_lo.max(0.0) / cell, size);
    let c_hi = last_vertex(x_hi.min(map) / cell, size);
    let r_lo = first_vertex(y_lo.max(0.0) / cell, size);
    let r_hi = last_vertex(y_hi.min(map) / cell, size);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    for row in r_lo..=r_hi {
        for col in c_lo..=c_hi {
            let at = (f64::from(col) * cell, f64::from(row) * cell);
            let distance = segment_distance(at, a, b);
            if distance > radius {
                continue;
            }
            let Some(index) = vertex_index(size, col, row) else {
                continue;
            };
            let along = if len2 > 0.0 {
                (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            visit(index, distance, along);
        }
    }
}

/// The first grid vertex at or beyond `t`: one vertex further out than strictly needed, the distance test then
/// decides. Clamped to the grid, so the loop never leaves it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "t is not negative and a grid vertex is a whole number far below the u32 range, so the clamp keeps the \
              cast exact"
)]
fn first_vertex(t: f64, size: u32) -> u32 {
    let last = f64::from(size.saturating_sub(1));
    (t.floor().clamp(0.0, last)) as u32
}

/// The last grid vertex at or below `t`, clamped to the grid like [`first_vertex`].
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "t is not negative and a grid vertex is a whole number far below the u32 range, so the clamp keeps the \
              cast exact"
)]
fn last_vertex(t: f64, size: u32) -> u32 {
    let last = f64::from(size.saturating_sub(1));
    (t.ceil().clamp(0.0, last)) as u32
}

/// The flat index of vertex (`col`, `row`) in a heightmap of `size` vertices a side, `None` if it is off the grid.
fn vertex_index(size: u32, col: u32, row: u32) -> Option<usize> {
    let index = u64::from(row) * u64::from(size) + u64::from(col);
    let vertices = u64::from(size) * u64::from(size);
    usize::try_from(index).ok().filter(|_| index < vertices)
}
