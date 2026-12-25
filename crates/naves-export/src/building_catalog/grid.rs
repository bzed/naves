// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A small raster of the plane: painting convex polygons, flooding, and connected cells.

use naves_core::flat::Point;

/// Most cells along one side of a [`Grid`].
const MAX_SIDE_CELLS: u32 = 2000;

/// The centres of the cells, square and evenly spaced. A mask of the grid is a vector with one value per
/// cell, row by row (a row runs along x).
#[derive(Debug)]
pub(super) struct Grid {
    pub(super) step: f64,
    xs: Vec<f64>,
    zs: Vec<f64>,
}

impl Grid {
    /// The cells from `low` to `high`; None for more than [`MAX_SIDE_CELLS`] a side, or for none.
    pub(super) fn new(low: Point, high: Point, step: f64) -> Option<Grid> {
        let line = |from: f64, to: f64| {
            let cells = (0..=MAX_SIDE_CELLS)
                .map(|i| from + f64::from(i) * step)
                .take_while(|at| *at < to);
            let cells: Vec<f64> = cells.collect();
            let most = usize::try_from(MAX_SIDE_CELLS).ok()?;
            (!cells.is_empty() && cells.len() <= most).then_some(cells)
        };
        Some(Grid {
            step,
            xs: line(low.0, high.0)?,
            zs: line(low.1, high.1)?,
        })
    }

    pub(super) fn cells(&self) -> usize {
        self.xs.len() * self.zs.len()
    }

    /// The centre of a cell.
    pub(super) fn centre(&self, cell: usize) -> Point {
        let columns = self.xs.len();
        let at = |line: &[f64], i: usize| line.get(i).copied().unwrap_or_default();
        (at(&self.xs, cell % columns), at(&self.zs, cell / columns))
    }

    /// The cell that holds `p`; None beside the grid.
    pub(super) fn cell_at(&self, p: Point) -> Option<usize> {
        let half = self.step / 2.0;
        let find = |line: &[f64], v: f64| {
            let after = line.partition_point(|at| *at <= v + half);
            let i = after.checked_sub(1)?;
            line.get(i).filter(|at| v - **at <= half).map(|_| i)
        };
        Some(find(&self.zs, p.1)? * self.xs.len() + find(&self.xs, p.0)?)
    }

    /// The cell `dx` columns and `dz` rows from `cell`; None beside the grid.
    pub(super) fn offset(&self, cell: usize, dx: isize, dz: isize) -> Option<usize> {
        let columns = self.xs.len();
        let column = (cell % columns).checked_add_signed(dx)?;
        let row = (cell / columns).checked_add_signed(dz)?;
        (column < columns && row < self.zs.len()).then_some(row * columns + column)
    }

    /// Calls `paint` with every cell whose centre is within half a cell of the convex `polygon`
    /// (counter-clockwise), and with that centre. So a wall thinner than a cell leaves no gap.
    pub(super) fn paint(&self, polygon: &[Point], mut paint: impl FnMut(usize, Point)) {
        let grow = self.step / 2.0;
        let range = |line: &[f64], of: fn(&Point) -> f64| {
            let low = polygon.iter().map(of).fold(f64::INFINITY, f64::min);
            let high = polygon.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
            line.partition_point(|at| *at < low - grow)
                ..line.partition_point(|at| *at <= high + grow)
        };
        let columns = range(&self.xs, |p| p.0);
        for row in range(&self.zs, |p| p.1) {
            for column in columns.clone() {
                if let (Some(&x), Some(&z)) = (self.xs.get(column), self.zs.get(row))
                    && is_near(polygon, (x, z), grow)
                {
                    paint(row * self.xs.len() + column, (x, z));
                }
            }
        }
    }

    /// The cells that a flood from the first cell reaches without crossing a cell of `walls` or a corner
    /// between two of them.
    pub(super) fn flood(&self, walls: &[bool]) -> Vec<bool> {
        let mut reached = vec![false; self.cells()];
        let mut open = vec![0];
        while let Some(cell) = open.pop() {
            if walls.get(cell) != Some(&false) {
                continue;
            }
            let Some(seen) = reached.get_mut(cell).filter(|seen| !**seen) else {
                continue;
            };
            *seen = true;
            open.extend(
                SIDES
                    .iter()
                    .filter_map(|(dx, dz)| self.offset(cell, *dx, *dz)),
            );
        }
        reached
    }

    /// `mask` and the cells of `ground` that touch it, also at a corner.
    pub(super) fn grown(&self, mask: &[bool], ground: &[bool]) -> Vec<bool> {
        let mut grown = mask.to_vec();
        let around = |cell| {
            (-1..=1).flat_map(move |dz| (-1..=1).filter_map(move |dx| self.offset(cell, dx, dz)))
        };
        for cell in (0..mask.len()).filter(|cell| mask.get(*cell) == Some(&true)) {
            for next in around(cell).filter(|next| ground.get(*next) == Some(&true)) {
                if let Some(next) = grown.get_mut(next) {
                    *next = true;
                }
            }
        }
        grown
    }

    /// The groups of cells of `mask` that touch, also at a corner. The first cells of the groups ascend.
    pub(super) fn groups(&self, mask: &[bool]) -> Vec<Vec<usize>> {
        let mut left = mask.to_vec();
        let mut groups = Vec::new();
        for first in 0..left.len() {
            let mut group = Vec::new();
            let mut open = vec![first];
            while let Some(cell) = open.pop() {
                if left.get(cell) != Some(&true) {
                    continue;
                }
                if let Some(cell) = left.get_mut(cell) {
                    *cell = false;
                }
                group.push(cell);
                for dz in -1..=1 {
                    open.extend((-1..=1).filter_map(|dx| self.offset(cell, dx, dz)));
                }
            }
            if !group.is_empty() {
                groups.push(group);
            }
        }
        groups
    }
}

/// The steps to the four neighbours of a cell.
const SIDES: [(isize, isize); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// Whether `p` is in the convex `polygon` (counter-clockwise) or at most `within` from it. Never for less
/// than three corners.
pub(super) fn is_near(polygon: &[Point], p: Point, within: f64) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = true;
    let mut nearest = f64::INFINITY;
    for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let way = (b.0 - a.0, b.1 - a.1);
        let to = (p.0 - a.0, p.1 - a.1);
        let length = way.0.hypot(way.1);
        if length <= 0.0 {
            continue;
        }
        let outside = (way.1 * to.0 - way.0 * to.1) / length;
        if outside > within {
            return false;
        }
        inside &= outside <= 0.0;
        let along = ((to.0 * way.0 + to.1 * way.1) / (length * length)).clamp(0.0, 1.0);
        nearest = nearest.min((to.0 - along * way.0).hypot(to.1 - along * way.1));
    }
    inside || nearest <= within
}
