// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A small raster of the plane: painting convex polygons, flooding, and connected cells.

use std::cell::Cell;

use naves_core::flat::{Point, segment_distance};

use super::shape::TooMuchWork;

/// Most cells from the middle of a [`Grid`] to one side.
const MAX_HALF_SIDE: u32 = 1100;

/// What reading one model may cost, in cells looked at, corners compared and the like.
#[derive(Debug)]
pub(super) struct Budget(Cell<u64>);

impl Budget {
    pub(super) fn new(limit: u64) -> Budget {
        Budget(Cell::new(limit))
    }

    /// Takes `work` off; an error when that much is not left.
    pub(super) fn spend(&self, work: usize) -> Result<(), TooMuchWork> {
        let work = u64::try_from(work).map_err(|_| TooMuchWork)?;
        let left = self.0.get().checked_sub(work).ok_or(TooMuchWork)?;
        self.0.set(left);
        Ok(())
    }
}

/// The centres of the cells, square and evenly spaced. A mask of the grid is a vector with one value per
/// cell, row by row (a row runs along x).
#[derive(Debug)]
pub(super) struct Grid<'a> {
    pub(super) step: f64,
    xs: Vec<f64>,
    zs: Vec<f64>,
    budget: &'a Budget,
}

impl<'a> Grid<'a> {
    /// The cells that cover the box from `low` to `high`, with a cell in its very middle: so a mirrored model has
    /// the mirrored cells. None for a box with too many cells on a side.
    pub(super) fn new(low: Point, high: Point, step: f64, budget: &'a Budget) -> Option<Grid<'a>> {
        let line = |from: f64, to: f64| {
            let middle = f64::midpoint(from, to);
            let half = (0..=MAX_HALF_SIDE).find(|i| f64::from(*i) * step >= to - middle)?;
            let back = (1..=half).rev().map(|i| middle - f64::from(i) * step);
            Some(
                back.chain((0..=half).map(|i| middle + f64::from(i) * step))
                    .collect(),
            )
        };
        Some(Grid {
            step,
            xs: line(low.0, high.0)?,
            zs: line(low.1, high.1)?,
            budget,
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

    /// `p` counted from the cell in the middle.
    pub(super) fn off_middle(&self, p: Point) -> Point {
        let middle = self.centre(self.cells() / 2);
        (p.0 - middle.0, p.1 - middle.1)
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

    /// The cell and the up to eight around it.
    pub(super) fn around(&self, cell: usize) -> impl Iterator<Item = usize> {
        let rows = (-1..=1).flat_map(|dz| (-1..=1).map(move |dx| (dx, dz)));
        rows.filter_map(move |(dx, dz)| self.offset(cell, dx, dz))
    }

    /// Calls `paint` with every cell whose centre is within half a cell of the convex `polygon`
    /// (counter-clockwise), and with that centre. So a wall thinner than a cell leaves no gap.
    pub(super) fn paint(
        &self,
        polygon: &[Point],
        mut paint: impl FnMut(usize, Point),
    ) -> Result<(), TooMuchWork> {
        let grow = self.step / 2.0;
        let range = |line: &[f64], of: fn(&Point) -> f64| {
            let low = polygon.iter().map(of).fold(f64::INFINITY, f64::min);
            let high = polygon.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
            line.partition_point(|at| *at < low - grow)
                ..line.partition_point(|at| *at <= high + grow)
        };
        let (columns, rows) = (range(&self.xs, |p| p.0), range(&self.zs, |p| p.1));
        self.budget
            .spend(columns.len() * rows.len() * polygon.len())?;
        for row in rows {
            for column in columns.clone() {
                if let (Some(&x), Some(&z)) = (self.xs.get(column), self.zs.get(row))
                    && is_near(polygon, (x, z), grow)
                {
                    paint(row * self.xs.len() + column, (x, z));
                }
            }
        }
        Ok(())
    }

    /// The cells that a flood from the first cell reaches without crossing a cell of `walls` or a corner
    /// between two of them.
    pub(super) fn flood(&self, walls: &[bool]) -> Result<Vec<bool>, TooMuchWork> {
        self.budget.spend(self.cells() * SIDES.len())?;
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
        Ok(reached)
    }

    /// [`flood`](Self::flood) of someone who needs three free cells side by side to get through: a crack between two
    /// boards lets nobody in.
    pub(super) fn walk(&self, walls: &[bool]) -> Result<Vec<bool>, TooMuchWork> {
        self.budget.spend(self.cells() * 9 * 2)?;
        let mut tight = walls.to_vec();
        for (cell, _) in walls.iter().enumerate().filter(|(_, wall)| **wall) {
            for beside in self.around(cell) {
                if let Some(beside) = tight.get_mut(beside) {
                    *beside = true;
                }
            }
        }
        let middle = self.flood(&tight)?;
        let mut reached = middle.clone();
        for (cell, _) in middle.iter().enumerate().filter(|(_, reached)| **reached) {
            for beside in self.around(cell) {
                if let Some(beside) = reached.get_mut(beside) {
                    *beside = true;
                }
            }
        }
        Ok(reached)
    }

    /// The groups of cells of `mask` that touch, also at a corner. The first cells of the groups ascend.
    pub(super) fn groups(&self, mask: &[bool]) -> Result<Vec<Vec<usize>>, TooMuchWork> {
        self.budget.spend(self.cells())?;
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
        Ok(groups)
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
        nearest = nearest.min(segment_distance(p, *a, *b));
    }
    inside || nearest <= within
}

pub(super) fn is_set(mask: &[bool], cell: usize) -> bool {
    mask.get(cell) == Some(&true)
}

pub(super) fn set(mask: &mut [bool], cell: usize) {
    if let Some(cell) = mask.get_mut(cell) {
        *cell = true;
    }
}

pub(super) fn count(n: usize) -> f64 {
    u32::try_from(n).map_or(f64::from(u32::MAX), f64::from)
}
