// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The planes of the lakes: the plan of the squares, and the ground they raise (water plan Task 6, ruling 9, and fix round 1).
//!
//! **One frame.** A lake is covered in its own frame, the one of its narrowest rectangle: [`Frame::to_frame`] turns a
//! point of the map into it and [`Frame::to_map`] is its inverse. The squares, the grid they are laid on and
//! [`Plane::holds`] all go through those two, so that there is no second place where a turn can be the wrong way round.
//!
//! **Only squares that count are made.** The index range of the grid is clipped to the map before the loop, and a square
//! that meets no water of the outline is dropped, also after a split, so the number of planes is bounded by the area of the
//! map and by [`LAKE_PLANES_MAX`], and no plane lies on dry ground.
//!
//! **One raise.** [`needs`] says which vertices a plane would raise and by how much; the split of a square, the plan's
//! [`LakePlanes::raised`] and so the carve all read that one answer. A vertex is raised only where that takes
//! [`LAKE_RAISE_MAX_M`] or less. Elsewhere the ground stays, and the place is a leak ([`lake_leaks`]).

use std::collections::{BTreeMap, BTreeSet};

use super::{
    LAKE_GROUND_ABOVE_M, LAKE_PLANE_MIN_SIDE_M, LAKE_PLANE_OVERLAP_M, LAKE_PLANE_SIDE_M,
    LAKE_PLANES_MAX, LAKE_RAISE_MAX_M, LEAK_MIN_RISE_M, plane_pieces,
};
use crate::catalog::PieceCatalog;
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::validate::{Rule, Violation};
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, Lake};
use crate::water::stands::Stand;
use crate::water::wet::WET_MIN_M;

/// How much ground a lake may leave under its water outside its outline before it is reported, in square metres (fix
/// round 1, part B): a few vertices of a ragged shore are no finding.
pub const LAKE_LEAK_MIN_AREA_M2: f64 = 16.0;

/// The turn between the map and the frame of a lake: `yaw` radians. The frame's x axis is `(cos, -sin)` on the map and
/// its y axis `(sin, cos)`, as the model axes of a placed object are (`piece_transform`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    sin: f64,
    cos: f64,
}

impl Frame {
    /// The frame turned by `yaw` radians.
    #[must_use]
    pub fn new(yaw: f64) -> Frame {
        let (sin, cos) = yaw.sin_cos();
        Frame { sin, cos }
    }

    /// The place of the map point `p` in the frame.
    #[must_use]
    pub fn to_frame(self, p: Pt) -> Pt {
        (
            p.0 * self.cos - p.1 * self.sin,
            p.0 * self.sin + p.1 * self.cos,
        )
    }

    /// The map point of the place `q` of the frame: the inverse of [`Frame::to_frame`].
    #[must_use]
    pub fn to_map(self, q: Pt) -> Pt {
        (
            q.0 * self.cos + q.1 * self.sin,
            -q.0 * self.sin + q.1 * self.cos,
        )
    }
}

/// One plane of a lake: a square of the game's `lake_50x50`, turned and scaled.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    /// The lake it belongs to.
    pub lake: String,
    /// Its centre, in map metres.
    pub centre: Pt,
    /// Its turn in radians: the yaw that lays the square's local x axis along the narrowest rectangle's across side.
    pub yaw: f64,
    /// Its side, in metres.
    pub side_m: f64,
}

impl Plane {
    /// Whether the map point `p` lies in its square.
    #[must_use]
    pub fn holds(&self, p: Pt) -> bool {
        let half = self.side_m / 2.0;
        if !(half.is_finite() && half >= 0.0) {
            return false;
        }
        let (x, y) = Frame::new(self.yaw).to_frame((p.0 - self.centre.0, p.1 - self.centre.1));
        x.abs() <= half && y.abs() <= half
    }

    /// The box of the map the square lies in, as (low corner, high corner).
    pub(crate) fn map_box(&self) -> (Pt, Pt) {
        let frame = Frame::new(self.yaw);
        let half = self.side_m.abs() / 2.0;
        let mut lo = (f64::INFINITY, f64::INFINITY);
        let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for corner in [(-half, -half), (half, -half), (half, half), (-half, half)] {
            let at = frame.to_map(corner);
            let at = (self.centre.0 + at.0, self.centre.1 + at.1);
            lo = (lo.0.min(at.0), lo.1.min(at.1));
            hi = (hi.0.max(at.0), hi.1.max(at.1));
        }
        (lo, hi)
    }
}

/// The planes of the lakes of a map, and the ground they raise: what [`crate::water::beds::carve`] digs the lake's bed
/// with (ruling 9).
///
/// The plan is made before the heights are solved, because the ground inside a plane and outside the outline must end
/// above the water, which is the carve's work. The carve applies [`LakePlanes::raised`] to every vertex that is not in a
/// channel and reports the places that still lie under the water.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LakePlanes {
    /// The planes of every lake, in the order of the network's lakes and then of the squares.
    pub planes: Vec<Plane>,
    /// Every vertex a plane raises, by its index in [`Heightmap::h`], with the height it is raised to, in ascending
    /// vertex order. A vertex whose raise would take more than [`LAKE_RAISE_MAX_M`] is not in it.
    pub raised: BTreeMap<usize, f64>,
    /// The squares left out because a road, a track or a lot in them lies under the level of the lake: where no other plane
    /// lies, the ground keeps its height and no bed is dug.
    pub left_out: Vec<Plane>,
    /// What a reader should know: a lake covered only as far as [`LAKE_PLANES_MAX`] allows, and a catalog with no plane model.
    pub warnings: Vec<String>,
}

impl LakePlanes {
    /// The squares of `lake`, in the order of the plan.
    pub fn of_lake<'a>(&'a self, lake: &'a str) -> impl Iterator<Item = &'a Plane> {
        self.planes.iter().filter(move |plane| plane.lake == lake)
    }

    /// Whether the point `p` of `lake` has lost its water to a road, a track or a lot.
    #[must_use]
    pub fn is_left_out(&self, lake: &str, p: Pt) -> bool {
        self.left_out
            .iter()
            .any(|plane| plane.lake == lake && plane.holds(p))
            && !self.of_lake(lake).any(|plane| plane.holds(p))
    }

    /// Whether it holds no plane at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.planes.is_empty()
    }
}

/// The index of the vertex at `col` and `row` in [`Heightmap::h`].
fn vertex_of(base: &Heightmap, col: u32, row: u32) -> usize {
    usize::try_from(u64::from(row) * u64::from(base.size) + u64::from(col)).unwrap_or(usize::MAX)
}

/// The grid index of `value` metres, floored and clamped to 0 to `last`.
fn clamped_index(value: f64, last: u32) -> u32 {
    if !value.is_finite() {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a grid index, clamped to the grid's own size"
    )]
    let index = value.floor().clamp(0.0, f64::from(last)) as u32;
    index
}

/// Whether the grid of `base` can be read: it has cells and as many heights as its side says.
fn readable(base: &Heightmap) -> bool {
    let cell = f64::from(base.cell_m);
    base.size > 0
        && cell.is_finite()
        && cell > 0.0
        && base.h.len() == usize::try_from(base.size).unwrap_or(0).pow(2)
}

/// The vertices of the grid that lie in the box from `lo` to `hi`, as (first column, last column, first row, last row),
/// or `None` for a box wholly beside the grid.
fn vertex_box(base: &Heightmap, lo: Pt, hi: Pt) -> Option<(u32, u32, u32, u32)> {
    let finite = lo.0.is_finite() && lo.1.is_finite() && hi.0.is_finite() && hi.1.is_finite();
    if !(readable(base) && finite) {
        return None;
    }
    let cell = f64::from(base.cell_m);
    let last = base.size.saturating_sub(1);
    let reach = f64::from(last) * cell;
    if hi.0 < 0.0 || hi.1 < 0.0 || lo.0 > reach || lo.1 > reach {
        return None;
    }
    let first = |value: f64| clamped_index((value / cell).ceil(), last);
    let end = |value: f64| clamped_index((value / cell).floor(), last);
    Some((first(lo.0), end(hi.0), first(lo.1), end(hi.1)))
}

/// Which vertices of the grid lie in the water of a lake, even-odd over its outline and its islands.
pub(crate) struct WaterMask {
    cols: (u32, u32),
    rows: (u32, u32),
    width: usize,
    bits: Vec<bool>,
}

impl WaterMask {
    /// The mask of `lake` over the vertices of `base` its outline's box holds, or `None` for a lake with no vertex on the
    /// grid.
    pub(crate) fn new(base: &Heightmap, lake: &Lake) -> Option<WaterMask> {
        let mut lo = (f64::INFINITY, f64::INFINITY);
        let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in lake
            .outline
            .iter()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
        {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        let (c0, c1, r0, r1) = vertex_box(base, lo, hi)?;
        if c0 > c1 || r0 > r1 {
            return None;
        }
        let width = usize::try_from(c1 - c0).ok()?.checked_add(1)?;
        let height = usize::try_from(r1 - r0).ok()?.checked_add(1)?;
        let mut bits = vec![false; width.checked_mul(height)?];
        let cell = f64::from(base.cell_m);
        let mut crossings: Vec<f64> = Vec::new();
        for row in r0..=r1 {
            let y = f64::from(row) * cell;
            crossings.clear();
            for ring in std::iter::once(&lake.outline).chain(lake.holes.iter()) {
                for pair in ring.windows(2) {
                    let &[a, b] = pair else {
                        continue;
                    };
                    // the half-open rule: a point of the ring counts for the edge above it, so that a corner crosses once
                    if (a.1 > y) != (b.1 > y) {
                        let x = a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1);
                        if x.is_finite() {
                            crossings.push(x);
                        }
                    }
                }
            }
            crossings.sort_by(f64::total_cmp);
            let line = usize::try_from(row - r0).ok()?.checked_mul(width)?;
            for &[from, to] in crossings.as_chunks::<2>().0 {
                // the columns whose x lies in [from, to)
                let first = (from / cell).ceil().max(f64::from(c0));
                let after = (to / cell).ceil().min(f64::from(c1) + 1.0);
                let mut col = first;
                while col < after {
                    let at = clamped_index(col, c1);
                    if let Some(bit) = bits.get_mut(line + usize::try_from(at - c0).ok()?) {
                        *bit = true;
                    }
                    col += 1.0;
                }
            }
        }
        Some(WaterMask {
            cols: (c0, c1),
            rows: (r0, r1),
            width,
            bits,
        })
    }

    /// Whether the vertex at `col` and `row` lies in the water.
    pub(crate) fn holds(&self, col: u32, row: u32) -> bool {
        if col < self.cols.0 || col > self.cols.1 || row < self.rows.0 || row > self.rows.1 {
            return false;
        }
        let at = usize::try_from(row - self.rows.0)
            .unwrap_or(usize::MAX)
            .saturating_mul(self.width)
            .saturating_add(usize::try_from(col - self.cols.0).unwrap_or(usize::MAX));
        self.bits.get(at).copied().unwrap_or(false)
    }
}

/// The vertices a plane would raise, as (index, height it would be raised to, how far that is): every vertex of the grid
/// inside the square and outside the water of the lake that lies under the water's level plus [`LAKE_GROUND_ABOVE_M`].
///
/// This is the one place the raise is worked out: the split of a square, [`LakePlanes::raised`] and so the carve read it.
fn needs(base: &Heightmap, mask: &WaterMask, level: f64, plane: &Plane) -> Vec<(usize, f64, f64)> {
    let mut found = Vec::new();
    let (lo, hi) = plane.map_box();
    let Some((c0, c1, r0, r1)) = vertex_box(base, lo, hi) else {
        return found;
    };
    let cell = f64::from(base.cell_m);
    let target = level + LAKE_GROUND_ABOVE_M;
    for row in r0..=r1 {
        for col in c0..=c1 {
            let p = (f64::from(col) * cell, f64::from(row) * cell);
            if !plane.holds(p) || mask.holds(col, row) {
                continue;
            }
            let index = vertex_of(base, col, row);
            let Some(&ground) = base.h.get(index) else {
                continue;
            };
            let need = target - f64::from(ground);
            if ground.is_finite() && need > 0.0 {
                found.push((index, target, need));
            }
        }
    }
    found
}

/// The narrowest rectangle around a lake's outline, in the frame turned by `yaw`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rect {
    /// The turn of the frame, in radians.
    yaw: f64,
    /// The extent along the frame's x axis, in metres.
    width: f64,
    /// The extent along the frame's y axis, in metres.
    height: f64,
    /// The middle of the rectangle, in the frame.
    centre: Pt,
}

/// The narrowest rectangle around `outline`, found by turning it a degree at a time.
fn narrowest_rectangle(outline: &[Pt]) -> Option<Rect> {
    let mut best: Option<(f64, Rect)> = None;
    // a degree of turn is fine enough for a lake: the squares are 7 m at the smallest and the overlap is 0.5 m
    for step in 0..90 {
        let yaw = f64::from(step) * std::f64::consts::PI / 180.0;
        let frame = Frame::new(yaw);
        let mut across = (f64::INFINITY, f64::NEG_INFINITY);
        let mut along = (f64::INFINITY, f64::NEG_INFINITY);
        for &p in outline
            .iter()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
        {
            let (u, v) = frame.to_frame(p);
            if u.is_finite() && v.is_finite() {
                across = (across.0.min(u), across.1.max(u));
                along = (along.0.min(v), along.1.max(v));
            }
        }
        let (width, height) = (across.1 - across.0, along.1 - along.0);
        if !(width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0) {
            continue;
        }
        let area = width * height;
        if best.is_none_or(|(have, _)| area < have) {
            let centre = (
                f64::midpoint(across.0, across.1),
                f64::midpoint(along.0, along.1),
            );
            best = Some((
                area,
                Rect {
                    yaw,
                    width,
                    height,
                    centre,
                },
            ));
        }
    }
    best.map(|(_, rect)| rect)
}

/// Where the squares of one axis of the rectangle stand: how many, the first one's middle and the gap between two.
#[derive(Debug, Clone, Copy)]
struct Axis {
    count: f64,
    first: f64,
    gap: f64,
}

impl Axis {
    /// The squares of `side` metres that cover `extent` metres around `centre`, overlapping at least
    /// [`LAKE_PLANE_OVERLAP_M`], the first flush with one end and the last with the other.
    fn new(extent: f64, centre: f64, side: f64) -> Axis {
        if !(extent.is_finite() && extent > side) {
            return Axis {
                count: 1.0,
                first: centre,
                gap: 0.0,
            };
        }
        let step = (side - LAKE_PLANE_OVERLAP_M).max(side / 2.0);
        let count = ((extent - side) / step).ceil().max(1.0) + 1.0;
        Axis {
            count,
            first: centre - extent / 2.0 + side / 2.0,
            gap: (extent - side) / (count - 1.0),
        }
    }

    /// The indices of the squares whose middle lies in `lo` to `hi`, or `None` for none.
    fn range(self, lo: f64, hi: f64) -> Option<(u64, u64)> {
        if self.count <= 1.0 {
            return Some((0, 0));
        }
        let from = ((lo - self.first) / self.gap).ceil().max(0.0);
        let to = ((hi - self.first) / self.gap).floor().min(self.count - 1.0);
        if !(from.is_finite() && to.is_finite()) || from > to {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "an index of squares, clamped to the count of the axis, which the map's own size bounds"
        )]
        let range = (from as u64, to as u64);
        Some(range)
    }

    /// The middle of square `index`, in the frame.
    fn at(self, index: u64) -> f64 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "an index of squares of one map: far below 2^52"
        )]
        let index = index as f64;
        self.first + index * self.gap
    }
}

/// A square of the plan, in the frame of its lake.
#[derive(Debug, Clone, Copy)]
struct Square {
    centre: Pt,
    side: f64,
}

/// What the plan of one lake is made of.
struct Layout<'a> {
    base: &'a Heightmap,
    lake: &'a Lake,
    frame: Frame,
    yaw: f64,
    level: f64,
    mask: WaterMask,
    /// The outline and the islands of the lake, in the frame.
    rings: Vec<Vec<Pt>>,
    /// The far edge of the map, in metres.
    reach: f64,
    /// The roads, tracks and lots around the lake that lie under its level, in the frame, each with how far to either side
    /// it has to be dry.
    low: Vec<(Pt, f64)>,
}

/// Whether the segment from `a` to `b` meets the box from `lo` to `hi`.
fn segment_meets_box(a: Pt, b: Pt, lo: Pt, hi: Pt) -> bool {
    let (mut near, mut far) = (0.0_f64, 1.0_f64);
    for (from, to, low, high) in [(a.0, b.0, lo.0, hi.0), (a.1, b.1, lo.1, hi.1)] {
        let d = to - from;
        if d.abs() < f64::EPSILON {
            if from < low || from > high {
                return false;
            }
        } else {
            let (t0, t1) = ((low - from) / d, (high - from) / d);
            near = near.max(t0.min(t1));
            far = far.min(t0.max(t1));
            if near > far {
                return false;
            }
        }
    }
    true
}

impl Layout<'_> {
    /// The plane of `square`, with no lake named yet.
    fn plane(&self, square: Square) -> Plane {
        let at = self.frame.to_map(square.centre);
        Plane {
            lake: String::new(),
            centre: at,
            yaw: self.yaw,
            side_m: square.side,
        }
    }

    /// Whether the square meets the map.
    fn meets_map(&self, square: Square) -> bool {
        let (lo, hi) = self.plane(square).map_box();
        hi.0 >= 0.0 && hi.1 >= 0.0 && lo.0 <= self.reach && lo.1 <= self.reach
    }

    /// Whether the square touches water of the lake: an edge of the outline or of an island crosses it, or it lies in the
    /// water as a whole.
    fn touches_water(&self, square: Square) -> bool {
        let half = square.side / 2.0;
        let (lo, hi) = (
            (square.centre.0 - half, square.centre.1 - half),
            (square.centre.0 + half, square.centre.1 + half),
        );
        for ring in &self.rings {
            for pair in ring.windows(2) {
                if let &[a, b] = pair
                    && segment_meets_box(a, b, lo, hi)
                {
                    return true;
                }
            }
        }
        self.lake.in_water(self.frame.to_map(square.centre))
    }

    /// The worst raise a square would take, in metres.
    fn worst_need(&self, square: Square) -> f64 {
        needs(self.base, &self.mask, self.level, &self.plane(square))
            .into_iter()
            .map(|(_, _, need)| need)
            .fold(0.0, f64::max)
    }

    /// Whether the water of the square would lie on a road, a track or a lot.
    fn floods(&self, square: Square) -> bool {
        let half = square.side / 2.0;
        self.low.iter().any(|&((x, y), beside)| {
            (x - square.centre.0).abs() <= half + beside
                && (y - square.centre.1).abs() <= half + beside
        })
    }

    /// Adds the squares that cover `square` to `out`: itself, or four of half its side where a raise would take more than
    /// [`LAKE_RAISE_MAX_M`] or a road lies under the water, and the quarters stay no smaller than
    /// [`LAKE_PLANE_MIN_SIDE_M`]. A square that touches no water is dropped, and so is one off the map; the smallest one
    /// with a road under its water goes to `left_out`.
    fn refine(&self, square: Square, out: &mut Vec<Square>, left_out: &mut Vec<Square>) {
        if !self.meets_map(square) || !self.touches_water(square) {
            return;
        }
        let half = square.side / 2.0;
        // each quarter is a square of half the side plus the overlap, centred a quarter of the parent out: the four of them
        // cover their parent and no more than that
        let child = half + LAKE_PLANE_OVERLAP_M;
        let floods = self.floods(square);
        if (floods || self.worst_need(square) > LAKE_RAISE_MAX_M)
            && child >= LAKE_PLANE_MIN_SIDE_M
            && child < square.side
        {
            let quarter = half / 2.0;
            for (dx, dy) in [
                (-quarter, -quarter),
                (quarter, -quarter),
                (-quarter, quarter),
                (quarter, quarter),
            ] {
                self.refine(
                    Square {
                        centre: (square.centre.0 + dx, square.centre.1 + dy),
                        side: child,
                    },
                    out,
                    left_out,
                );
            }
            return;
        }
        if floods {
            left_out.push(square);
        } else {
            out.push(square);
        }
    }
}

/// The squares of a rectangle that can meet the map: the two axes and the index range of each.
struct Grid {
    across: Axis,
    along: Axis,
    columns: (u64, u64),
    rows: (u64, u64),
}

impl Grid {
    /// The grid over `rect`, clipped to a map of `reach` metres a side, or `None` where no square meets it.
    fn on_map(rect: Rect, reach: f64) -> Option<Grid> {
        let frame = Frame::new(rect.yaw);
        // the box of the map in the frame, widened by half a square: the squares whose middle lies outside it meet no map
        let corners =
            [(0.0, 0.0), (reach, 0.0), (0.0, reach), (reach, reach)].map(|p| frame.to_frame(p));
        let (mut lo, mut hi) = (
            (f64::INFINITY, f64::INFINITY),
            (f64::NEG_INFINITY, f64::NEG_INFINITY),
        );
        for (u, v) in corners {
            lo = (lo.0.min(u), lo.1.min(v));
            hi = (hi.0.max(u), hi.1.max(v));
        }
        let half = LAKE_PLANE_SIDE_M / 2.0;
        // the rectangle is covered half of the overlap past every side, so that a point of the outline on its edge is not
        // left out by the rounding of a turn
        let margin = LAKE_PLANE_OVERLAP_M;
        let across = Axis::new(rect.width + margin, rect.centre.0, LAKE_PLANE_SIDE_M);
        let along = Axis::new(rect.height + margin, rect.centre.1, LAKE_PLANE_SIDE_M);
        Some(Grid {
            across,
            along,
            columns: across.range(lo.0 - half, hi.0 + half)?,
            rows: along.range(lo.1 - half, hi.1 + half)?,
        })
    }
}

/// The planes of one lake at `level`, added to `plan`: the squares that cover it, their raise, and a warning where the cap
/// of [`LAKE_PLANES_MAX`] is met.
fn plan_lake(base: &Heightmap, lake: &Lake, level: f64, stands: &[Stand], plan: &mut LakePlanes) {
    let reach = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
    let Some(rect) = narrowest_rectangle(&lake.outline) else {
        return;
    };
    let Some(mask) = WaterMask::new(base, lake) else {
        return;
    };
    let frame = Frame::new(rect.yaw);
    let rings = std::iter::once(&lake.outline)
        .chain(lake.holes.iter())
        .map(|ring| {
            ring.iter()
                .filter(|p| p.0.is_finite() && p.1.is_finite())
                .map(|&p| frame.to_frame(p))
                .collect()
        })
        .collect();
    let low = stands
        .iter()
        .filter(|stand| stand.height_m - WET_MIN_M < level)
        .map(|stand| (frame.to_frame(stand.at), stand.half_m))
        .filter(|&((x, y), beside)| {
            (x - rect.centre.0).abs() <= rect.width / 2.0 + LAKE_PLANE_SIDE_M + beside
                && (y - rect.centre.1).abs() <= rect.height / 2.0 + LAKE_PLANE_SIDE_M + beside
        })
        .collect();
    let layout = Layout {
        base,
        lake,
        frame,
        yaw: rect.yaw,
        level,
        mask,
        rings,
        reach,
        low,
    };
    let Some(Grid {
        across,
        along,
        columns: (c0, c1),
        rows: (r0, r1),
    }) = Grid::on_map(rect, reach)
    else {
        return;
    };
    let mut kept: Vec<Square> = Vec::new();
    let mut left_out: Vec<Square> = Vec::new();
    'rows: for row in r0..=r1 {
        for column in c0..=c1 {
            if plan.planes.len().saturating_add(kept.len()) >= LAKE_PLANES_MAX {
                plan.warnings.push(format!(
                    "the lake {} is covered with water planes only as far as the cap of {LAKE_PLANES_MAX} planes for the \
                     map allows: the rest of it has no water surface",
                    lake.id
                ));
                break 'rows;
            }
            let square = Square {
                centre: (across.at(column), along.at(row)),
                side: LAKE_PLANE_SIDE_M,
            };
            layout.refine(square, &mut kept, &mut left_out);
        }
    }
    plan.left_out
        .extend(left_out.into_iter().map(|square| Plane {
            lake: lake.id.clone(),
            ..layout.plane(square)
        }));
    kept.truncate(LAKE_PLANES_MAX.saturating_sub(plan.planes.len()));
    for square in kept {
        let mut plane = layout.plane(square);
        plane.lake.clone_from(&lake.id);
        for (index, target, need) in needs(base, &layout.mask, level, &plane) {
            if need <= LAKE_RAISE_MAX_M {
                let entry = plan.raised.entry(index).or_insert(target);
                if target > *entry {
                    *entry = target;
                }
            }
        }
        plan.planes.push(plane);
    }
}

/// The planes of the lakes of `net`: the squares that cover every lake that holds water, turned to its narrowest
/// rectangle, all at one level, and the ground they raise out of the water (ruling 9).
///
/// A lake OpenStreetMap draws intermittent, and an area of a river, which has no level of its own, get no plane, and a
/// catalog with no plane model gets no plane and no raise. The plan is made on `base`, the ground before the beds are dug,
/// because the carve raises the ground inside a plane with it.
#[must_use]
pub fn lake_planes(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    catalog: &PieceCatalog,
) -> LakePlanes {
    lake_planes_beside(base, net, levels, catalog, &[])
}

/// [`lake_planes`] beside the roads, tracks and lots that are built: a plane that would lie on one of `stands` under the
/// level of the lake is split down to the smallest square and left out there ([`LakePlanes::left_out`]), so that the lake is
/// smaller and the road dry.
#[must_use]
pub fn lake_planes_beside(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    catalog: &PieceCatalog,
    stands: &[Stand],
) -> LakePlanes {
    let _span = tracing::debug_span!("fn.water.lake_planes").entered();
    let mut plan = LakePlanes::default();
    if !readable(base) {
        return plan;
    }
    let wanted = |lake: &Lake| {
        !lake.intermittent
            && lake.has_level()
            && lake.outline.len() >= 4
            && levels
                .lake_level
                .get(&lake.id)
                .is_some_and(|level| level.is_finite())
    };
    if plane_pieces(catalog).is_empty() {
        if net.lakes.iter().any(wanted) {
            plan.warnings.push(
                "the catalog holds no water plane, so the lakes of the map are laid without a water surface".to_string(),
            );
        }
        return plan;
    }
    for lake in net.lakes.iter().filter(|lake| wanted(lake)) {
        if let Some(&level) = levels.lake_level.get(&lake.id) {
            plan_lake(base, lake, level, stands, &mut plan);
        }
    }
    plan
}

/// The water that stands over dry ground in the planes of the lakes, one finding per lake at the worst place (fix round 1,
/// part B).
///
/// `ground` is the ground of a vertex as the carve leaves it. A vertex in a plane and outside the lake's water whose ground
/// lies more than [`LEAK_MIN_RISE_M`] under the lake's level shows the water over land, next to a channel as anywhere else.
/// The finding comes where those vertices make [`LAKE_LEAK_MIN_AREA_M2`] square metres or more, and names the lake, that
/// area, and the deepest of them.
pub(crate) fn lake_leaks(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
    ground: &dyn Fn(usize) -> Option<f64>,
) -> Vec<Violation> {
    let mut found = Vec::new();
    if !readable(base) {
        return found;
    }
    let cell = f64::from(base.cell_m);
    let mut by_lake: BTreeMap<&str, Vec<&Plane>> = BTreeMap::new();
    for plane in &planes.planes {
        by_lake.entry(plane.lake.as_str()).or_default().push(plane);
    }
    for lake in &net.lakes {
        let (Some(ones), Some(&level)) = (
            by_lake.get(lake.id.as_str()),
            levels.lake_level.get(&lake.id),
        ) else {
            continue;
        };
        let Some(mask) = WaterMask::new(base, lake) else {
            continue;
        };
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut area = 0.0_f64;
        let mut worst: Option<(f64, Pt)> = None;
        for plane in ones {
            let (lo, hi) = plane.map_box();
            let Some((c0, c1, r0, r1)) = vertex_box(base, lo, hi) else {
                continue;
            };
            for row in r0..=r1 {
                for col in c0..=c1 {
                    let p = (f64::from(col) * cell, f64::from(row) * cell);
                    if !plane.holds(p) || mask.holds(col, row) {
                        continue;
                    }
                    let index = vertex_of(base, col, row);
                    let Some(height) = ground(index) else {
                        continue;
                    };
                    let depth = level - height;
                    if depth.is_finite() && depth > LEAK_MIN_RISE_M && seen.insert(index) {
                        area += cell * cell;
                        if worst.is_none_or(|(have, _)| depth > have) {
                            worst = Some((depth, p));
                        }
                    }
                }
            }
        }
        if let Some((depth, at)) = worst
            && area >= LAKE_LEAK_MIN_AREA_M2
        {
            found.push(Violation {
                rule: Rule::WaterLeak,
                at,
                message: format!(
                    "the water of lake {} lies over {area:.0} m2 of ground outside its outline, up to {depth:.2} m at the \
                     worst place: the ground inside its planes stands under the water where raising it would take more than \
                     {LAKE_RAISE_MAX_M:.0} m, and the channel of a waterway that flows in or out of the lake keeps its own \
                     ground",
                    lake.id
                ),
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_of_a_huge_ring_holds_only_the_squares_of_the_map() {
        for yaw in [0.0, 0.3, 0.8] {
            let rect = Rect {
                yaw,
                width: 6.0e8,
                height: 6.0e8,
                centre: Frame::new(yaw).to_frame((1024.0, 1024.0)),
            };
            let grid = Grid::on_map(rect, 2048.0).unwrap();
            for (from, to) in [grid.columns, grid.rows] {
                assert!(
                    (40..70).contains(&(to - from + 1)),
                    "{yaw}: {} squares along an axis",
                    to - from + 1
                );
            }
        }
    }
}
