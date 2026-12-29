// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who of a village or a town stays (design 6.4). This is the ground that the budget of a group is made of; the choice
//! itself comes later.

use super::Site;
use crate::flat::{LIMIT, Point};
use crate::smooth::WaterTest;

/// The side of a cell of the grid the ground is measured on, in map metres. At 2 m a 10 x 10 m house comes out 5.2 %
/// small, more than the 5 % the figures of the design are compared within, so the cells are 1 m: they are then 4.7 %
/// small, and the work stays linear in the cells.
const CELL_M: f64 = 1.0;
/// A building grows by this much, in real metres, before the grounds of a group are joined.
const GROW_M: f64 = 25.0;
/// The joined ground shrinks by this much, in real metres.
const SHRINK_M: f64 = 15.0;
/// The grid reaches this far beyond the box of the buildings of a group, in map metres: one more than the growth, and
/// one cell beyond that, so that the cells just outside the grown ground are on the grid. Without the last cell the
/// grown ground reaches the edge of the grid, where nothing outside it is left to shrink it from.
const MARGIN_M: f64 = 26.0;
/// The most cells the grid of a group may have. A group whose box wants more is measured with coarser cells, which
/// keeps the largest group in the tens of megabytes.
const MOST_CELLS: usize = 4_194_304;
/// The cost of a cell that is no source: more than any squared distance on a grid of [`MOST_CELLS`] cells, so a value
/// that came from one never wins against a real one, and no difference of two infinities turns into a value that is no
/// number. A finite one is used for that reason, not `f64::INFINITY`.
const NO_SOURCE: f64 = 1.0e12;

/// The built-up ground of the buildings `members` of `sites`, in square map metres: the rectangles of the real
/// buildings at their scaled places and in their real size, each grown by 25 m, joined, the whole shrunk by 15 m, less
/// the water (design 6.4, rule 1).
///
/// Measured on a grid of cells 1 m a side over the box of the buildings grown by 26 m and one cell more, with two exact
/// Euclidean distance transforms in cells: a cell is of the grown ground when its middle is at most 25 m from the
/// nearest cell of a building, and of the built-up ground when it is more than 15 m from the nearest cell outside the
/// grown ground. A cell whose middle is in water is none of it. The cells are coarsened where a box would need more
/// than four million of them.
///
/// 0 for no building, for members that are no site, and for a box of buildings that is not on the map or that no grid
/// can hold. A building that is a whole map wide is measured, not refused: the cells are coarsened until they fit.
#[must_use]
pub fn built_up_m2(sites: &[Site], members: &[usize], water: WaterTest<'_>) -> f64 {
    let Some(grid) = Grid::of(sites, members) else {
        return 0.0;
    };
    let mut ground = vec![NO_SOURCE; grid.len()];
    for &i in members {
        if let Some(site) = sites.get(i) {
            grid.mark(&site.rect, &mut ground);
        }
    }
    // the ground of the buildings, grown, and then what of it stays when it is shrunk again: the sources of the second
    // transform are the cells outside it
    distance_sq(&mut ground, grid.wide, grid.tall);
    let grown = (GROW_M / grid.cell).powi(2);
    for cost in &mut ground {
        *cost = if *cost <= grown { NO_SOURCE } else { 0.0 };
    }
    distance_sq(&mut ground, grid.wide, grid.tall);
    let kept = (SHRINK_M / grid.cell).powi(2);
    let mut cells = 0_usize;
    for (at, cost) in ground.iter().enumerate() {
        if *cost > kept && !water(grid.middle(at)) {
            cells += 1;
        }
    }
    to_f64(cells) * grid.cell * grid.cell
}

/// The grid a group is measured on.
struct Grid {
    /// Where the first cell starts, in map metres.
    low: Point,
    /// The side of a cell, in map metres.
    cell: f64,
    /// The cells across and up.
    wide: usize,
    tall: usize,
}

impl Grid {
    /// The grid over the box of the buildings `members`, grown by [`MARGIN_M`], with cells coarsened until they fit
    /// [`MOST_CELLS`]. None for no building on the map.
    fn of(sites: &[Site], members: &[usize]) -> Option<Grid> {
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut any = false;
        for &i in members {
            let Some(site) = sites.get(i) else {
                continue;
            };
            let corners = site.rect.corners();
            if !corners.iter().all(|p| on_map(*p)) {
                continue;
            }
            for &(x, y) in &corners {
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            any = true;
        }
        if !any {
            return None;
        }
        let (across, up) = (
            high.0 - low.0 + 2.0 * MARGIN_M + 2.0 * CELL_M,
            high.1 - low.1 + 2.0 * MARGIN_M + 2.0 * CELL_M,
        );
        let mut cell = CELL_M;
        loop {
            let (wide, tall) = (count(across, cell)?, count(up, cell)?);
            if wide
                .checked_mul(tall)
                .is_some_and(|cells| cells <= MOST_CELLS)
            {
                return Some(Grid {
                    low: (low.0 - MARGIN_M - CELL_M, low.1 - MARGIN_M - CELL_M),
                    cell,
                    wide,
                    tall,
                });
            }
            cell *= 2.0;
            if !cell.is_finite() {
                return None;
            }
        }
    }

    fn len(&self) -> usize {
        self.wide * self.tall
    }

    /// Where cell `at` of the grid is, counted along the rows.
    fn middle(&self, at: usize) -> Point {
        let wide = self.wide.max(1);
        let (col, row) = (to_f64(at % wide), to_f64(at / wide));
        (
            self.low.0 + (col + 0.5) * self.cell,
            self.low.1 + (row + 0.5) * self.cell,
        )
    }

    /// Marks the cells the rectangle stands on as sources: those whose middle is inside it, and for a rectangle
    /// smaller than a cell the one its middle is in.
    fn mark(&self, rect: &crate::flat::Rect, ground: &mut [f64]) {
        let corners = rect.corners();
        if !corners.iter().all(|p| on_map(*p)) {
            return;
        }
        // the box of the corners: a turned rectangle reaches further than its half sides
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in &corners {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let first = (self.column(low.0), self.row(low.1));
        let last = (self.column(high.0), self.row(high.1));
        let mut inside = false;
        for col in first.0..=last.0 {
            for row in first.1..=last.1 {
                let at = row * self.wide + col;
                if rect.contains(self.middle(at))
                    && let Some(cost) = ground.get_mut(at)
                {
                    *cost = 0.0;
                    inside = true;
                }
            }
        }
        if !inside {
            let at = self.row(rect.centre.1) * self.wide + self.column(rect.centre.0);
            if let Some(cost) = ground.get_mut(at) {
                *cost = 0.0;
            }
        }
    }

    /// The column of the map metre `x`.
    fn column(&self, x: f64) -> usize {
        index((x - self.low.0) / self.cell, self.wide)
    }

    /// The row of the map metre `y`.
    fn row(&self, y: f64) -> usize {
        index((y - self.low.1) / self.cell, self.tall)
    }
}

/// Whether a point is on the map at all, as every coordinate of the input has to be.
fn on_map((x, y): Point) -> bool {
    x.is_finite() && y.is_finite() && x.abs() <= LIMIT && y.abs() <= LIMIT
}

/// How many cells of `cell` metres hold `extent` metres, at least one. None for a value that is no number or that no
/// grid of any length can hold.
fn count(extent: f64, cell: f64) -> Option<usize> {
    let cells = (extent / cell).ceil();
    if !cells.is_finite() || cells < 1.0 || cells > 1.0e9 {
        return None;
    }
    let cells = index(cells, MOST_CELLS);
    (cells > 0).then_some(cells)
}

/// The cell of `offset` cells from the start, kept within `count` cells.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to a range far inside i64"
)]
fn index(offset: f64, count: usize) -> usize {
    let at = if offset.is_finite() {
        offset.floor().clamp(0.0, 1.0e9) as i64
    } else {
        0
    };
    let last = i64::try_from(count.saturating_sub(1)).unwrap_or(i64::MAX);
    usize::try_from(at.min(last)).unwrap_or(0)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a cell index is at most MOST_CELLS, far inside the whole numbers of f64"
)]
fn to_f64(i: usize) -> f64 {
    i as f64
}

/// The exact squared Euclidean distance transform of a sampled function, in cells, after Felzenszwalb and Huttenlocher
/// ("Distance Transforms of Sampled Functions", 2012): a pass over the columns and one over the rows, each in time
/// linear in the line, so the whole in time linear in the cells.
///
/// `f` holds the cost of a source at each of the `wide * tall` cells, [`NO_SOURCE`] where there is none, and gets the
/// least cost of a source plus the squared distance to it, in cells.
#[expect(
    clippy::indexing_slicing,
    reason = "every index is a cell of a line whose length bounds it"
)]
fn distance_sq(f: &mut [f64], wide: usize, tall: usize) {
    if wide == 0 || tall == 0 || f.len() < wide * tall {
        return;
    }
    let longest = wide.max(tall);
    let mut line = vec![0.0; longest];
    let mut out = vec![0.0; longest];
    let mut where_of = vec![0_usize; longest];
    let mut meets = vec![0.0; longest + 1];
    for col in 0..wide {
        for row in 0..tall {
            line[row] = f[row * wide + col];
        }
        transform_1d(&line[..tall], &mut out[..tall], &mut where_of, &mut meets);
        for row in 0..tall {
            f[row * wide + col] = out[row];
        }
    }
    for row in 0..tall {
        let at = row * wide;
        line[..wide].copy_from_slice(&f[at..at + wide]);
        transform_1d(&line[..wide], &mut out[..wide], &mut where_of, &mut meets);
        f[at..at + wide].copy_from_slice(&out[..wide]);
    }
}

/// The transform of one line, in place into `out`: `out[q]` is the least cost of a source plus the squared distance to
/// it, over the line.
#[expect(
    clippy::indexing_slicing,
    reason = "every index is a cell of a line whose length bounds it"
)]
fn transform_1d(costs: &[f64], out: &mut [f64], where_of: &mut [usize], meets: &mut [f64]) {
    let len = costs.len();
    if len == 0 || out.len() < len || where_of.len() < len || meets.len() < len + 1 {
        return;
    }
    // the parabolas of the lower envelope, from the left
    let mut top = 0;
    where_of[0] = 0;
    meets[0] = f64::NEG_INFINITY;
    meets[1] = f64::INFINITY;
    for at in 1..len {
        let mut cross = meet(costs[where_of[top]], where_of[top], costs[at], at);
        while top > 0 && cross <= meets[top] {
            top -= 1;
            cross = meet(costs[where_of[top]], where_of[top], costs[at], at);
        }
        top += 1;
        where_of[top] = at;
        meets[top] = cross;
        meets[top + 1] = f64::INFINITY;
    }
    let mut top = 0;
    for (at, slot) in out.iter_mut().enumerate().take(len) {
        while meets[top + 1] < to_f64(at) {
            top += 1;
        }
        let apart = to_f64(at) - to_f64(where_of[top]);
        *slot = apart * apart + costs[where_of[top]];
    }
}

/// Where the parabolas `f[p] + (x - p)²` and `f[q] + (x - q)²` meet.
fn meet(fp: f64, p: usize, fq: f64, q: usize) -> f64 {
    let (p, q) = (to_f64(p), to_f64(q));
    ((fq + q * q) - (fp + p * p)) / (2.0 * q - 2.0 * p)
}

#[cfg(test)]
mod tests {
    use super::{NO_SOURCE, distance_sq, to_f64};

    /// The distances of every cell to every source, one by one.
    fn brute_force(f: &[f64], wide: usize, tall: usize) -> Vec<f64> {
        let mut out = Vec::with_capacity(f.len());
        for row in 0..tall {
            for col in 0..wide {
                let least = (0..tall)
                    .flat_map(|r| (0..wide).map(move |c| (c, r)))
                    .map(|(c, r)| {
                        let (dx, dy) = (to_f64(col) - to_f64(c), to_f64(row) - to_f64(r));
                        f[r * wide + c] + dx * dx + dy * dy
                    })
                    .fold(f64::INFINITY, f64::min);
                out.push(least);
            }
        }
        out
    }

    #[test]
    fn the_distance_transform_takes_the_nearest_source() {
        let (wide, tall) = (9, 7);
        let mut f = vec![NO_SOURCE; wide * tall];
        for (col, row) in [(0, 0), (3, 5), (8, 6), (4, 3)] {
            f[row * wide + col] = 0.0;
        }
        let want = brute_force(&f, wide, tall);
        distance_sq(&mut f, wide, tall);
        for (at, (got, want)) in f.iter().zip(&want).enumerate() {
            assert!((got - want).abs() < 1e-9, "cell {at}: {got} against {want}");
        }
    }

    #[test]
    fn the_distance_transform_takes_the_cheapest_source() {
        // a source that is near but costly against one that is far and cheap
        let (wide, tall) = (6, 4);
        let mut f = vec![NO_SOURCE; wide * tall];
        f[0] = 30.0;
        f[3 * wide + 5] = 0.0;
        let want = brute_force(&f, wide, tall);
        distance_sq(&mut f, wide, tall);
        for (at, (got, want)) in f.iter().zip(&want).enumerate() {
            assert!((got - want).abs() < 1e-9, "cell {at}: {got} against {want}");
        }
        // a line without a source stays without one
        let mut none = vec![NO_SOURCE; wide * tall];
        distance_sq(&mut none, wide, tall);
        assert!(none.iter().all(|cost| *cost >= NO_SOURCE));
    }
}
