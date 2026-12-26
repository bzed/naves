// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where forest is (design 5.3), and the forest floor under it (design 5.4).
//!
//! [`forest`] makes a raster of tree cover on the cells of the [`SurfaceGrid`]: `WorldCover` tree cover plus the OSM
//! forest and wood areas, cleared where an OSM area says it is something else, cleaned of small clusters (tree
//! groups) and small holes. [`close_line_gaps`] lets forest grow over the strip of a road or path that the build
//! dropped or moved. [`super::floor`] gives the forest cells the forest ground class and takes it from cells that are
//! no forest.
//!
//! Sizes of clusters, holes and open areas are real hectares: the map area divided by `scale.horizontal` squared.
//! Distances to the lines are map metres, as the lines are, and those of the forest edge are real metres times
//! `scale.horizontal`.

use std::collections::BTreeMap;

use rayon::prelude::*;

use crate::heightmap::Heightmap;
use crate::landcover::LandCover;
use crate::lot::{LotArea, Placement};
use crate::osm::LandPolygon;
use crate::project::Project;
use crate::surface::GeoLattice;
use crate::surface::{
    SurfaceClass, SurfaceError, SurfaceGrid, SurfaceSources, osm_decided_classes, osm_leaf,
    osm_painted,
};

use crate::surround::Surroundings;

use super::tags::Leaf;

pub use crate::surface::osm_species;

/// Connected forest under this many real hectares is a tree group, not forest.
pub const GROUP_BELOW_HA: f64 = 0.1;
/// A hole in the forest under this many real hectares closes.
pub const HOLE_BELOW_HA: f64 = 0.05;
/// An open `WorldCover` area of at least this many real hectares inside an OSM forest stays open.
pub const OPEN_FROM_HA: f64 = 0.25;
/// A line has moved when part of it lies farther than this (map metres) from everything built of it.
pub const MOVED_M: f64 = 3.0;
/// Forest closes over a dropped or moved line this far (real metres) beyond the line's half width.
pub const GAP_EXTRA_REAL_M: f64 = 5.0;
/// ... if forest lies within this many real metres.
pub const GAP_FOREST_REAL_M: f64 = 15.0;

const SQM_PER_HA: f64 = 10_000.0;

/// `WorldCover` codes of tree cover and mangroves.
const TREE_CODES: [u8; 2] = [10, 95];
/// `WorldCover` codes of shrubland, grassland and bare ground: open land inside an OSM forest.
const OPEN_CODES: [u8; 3] = [20, 30, 60];

const FOREST: u8 = 1;
const BLOCKED: u8 = 2;

const LEAF_BROAD: u8 = 1;
const LEAF_NEEDLE: u8 = 2;

/// A small cluster of trees that is no forest: a place for a few trees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeGroup {
    /// The centre, in map metres.
    pub at: (f64, f64),
    /// The area, in square map metres.
    pub area_m2: f64,
}

/// A connected forest (4-neighbours).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wood {
    /// The first cell (column, row) of the wood in the order of the cells, south row first.
    pub first_cell: (u32, u32),
    /// The area in map square metres.
    pub area_m2: f64,
}

/// The cells `from..to` of one row that belong to one wood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WoodRun {
    from: u32,
    to: u32,
    wood: u32,
}

/// The forest outline: for every cell of the surface grid whether it is forest, how far it lies from the edge
/// (inside and outside), which leaf type and species OSM gives it, and which connected wood it belongs to.
///
/// Memory per cell: the flags, the distance inside, the distance outside and the leaf type, 4 bytes; the species
/// (2 bytes) only when some forest area names one; the woods as runs per row, not per cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Forest {
    size: usize,
    cell_m: f64,
    /// [`FOREST`] and [`BLOCKED`] (an OSM area or a lot made it no forest, and closing never touches it).
    cells: Vec<u8>,
    /// Cells to the nearest cell that is no forest (chamfer distance, at most 255).
    dist: Vec<u8>,
    /// Cells to the nearest forest cell, 0 for a forest cell (chamfer distance, at most 255).
    outside: Vec<u8>,
    leaf: Vec<u8>,
    /// The species list of the area of every cell (an index into `lists` plus one, 0 for none); empty when no
    /// area names a species.
    species: Vec<u16>,
    lists: Vec<Vec<String>>,
    groups: Vec<TreeGroup>,
    /// `size + 1` offsets into `runs`: the runs of row `r` are `runs[row_start[r]..row_start[r + 1]]`.
    row_start: Vec<u32>,
    runs: Vec<WoodRun>,
    woods: Vec<Wood>,
}

/// `v` as an index in `0..=max`; NaN counts as 0.
fn to_index(v: f64, max: usize) -> usize {
    if v.is_nan() || v <= 0.0 {
        0
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "positive, and clamped to max below"
        )]
        let i = v.min(f64::from(u32::MAX)) as usize;
        i.min(max)
    }
}

fn as_f64(v: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "cell counts are far below 2^53")]
    let f = v as f64;
    f
}

impl Forest {
    /// A forest on a grid of `size` cells of `cell_m` metres, `inside(col, row)` says which cells are forest.
    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    pub fn from_fn(size: u32, cell_m: f64, inwidth: impl Fn(u32, u32) -> bool) -> Forest {
        let width = usize::try_from(size).unwrap_or(0);
        let mut cells = Vec::with_capacity(width * width);
        for row in 0..size {
            for col in 0..size {
                cells.push(u8::from(inwidth(col, row)));
            }
        }
        let mut forest = Forest::with_cells(width, cell_m, cells);
        forest.refresh_distances();
        forest
    }

    fn with_cells(size: usize, cell_m: f64, cells: Vec<u8>) -> Forest {
        let count = cells.len();
        Forest {
            size,
            cell_m,
            cells,
            dist: vec![0; count],
            outside: vec![0; count],
            leaf: vec![0; count],
            species: Vec::new(),
            lists: Vec::new(),
            groups: Vec::new(),
            row_start: Vec::new(),
            runs: Vec::new(),
            woods: Vec::new(),
        }
    }

    fn last(&self) -> usize {
        self.size.saturating_sub(1)
    }

    /// The cells of a side.
    pub(crate) fn size(&self) -> usize {
        self.size
    }

    /// The side of a cell (map metres).
    pub(crate) fn cell_m(&self) -> f64 {
        self.cell_m
    }

    /// Whether any cell of the map is forest.
    #[must_use]
    pub fn has_forest(&self) -> bool {
        self.cells.iter().any(|&flags| flags & FOREST != 0)
    }

    /// Whether the cell is forest.
    pub(crate) fn is_forest_cell(&self, col: u32, row: u32) -> bool {
        let index = |v: u32| usize::try_from(v).unwrap_or(0);
        self.flags(index(col), index(row)) & FOREST != 0
    }

    fn flags(&self, col: usize, row: usize) -> u8 {
        self.cells.get(row * self.size + col).copied().unwrap_or(0)
    }

    /// The cell that holds the map position, clamped to the map.
    fn cell_of(&self, at: (f64, f64)) -> (usize, usize) {
        let last = self.last();
        (
            to_index((at.0 / self.cell_m).floor(), last),
            to_index((at.1 / self.cell_m).floor(), last),
        )
    }

    /// The tree-cover share at a map position, 0 to 1: bilinear between the cell centres, so that it falls from 1 to
    /// 0 over one cell across an edge. 0 for a position that is not a number.
    #[must_use]
    pub fn share(&self, at: (f64, f64)) -> f64 {
        if !(at.0.is_finite() && at.1.is_finite()) || self.size == 0 {
            return 0.0;
        }
        let last = self.last();
        let axis = |v: f64| {
            let c = (v / self.cell_m - 0.5).clamp(0.0, as_f64(last));
            let c0 = to_index(c.floor(), last);
            (c0, (c0 + 1).min(last), c - as_f64(c0))
        };
        let (c0, c1, tx) = axis(at.0);
        let (r0, r1, ty) = axis(at.1);
        let v = |c: usize, r: usize| f64::from(self.flags(c, r) & FOREST);
        let south = v(c0, r0) * (1.0 - tx) + v(c1, r0) * tx;
        let north = v(c0, r1) * (1.0 - tx) + v(c1, r1) * tx;
        south * (1.0 - ty) + north * ty
    }

    /// Whether the position is forest: a share of 0.5 or more.
    #[must_use]
    pub fn is_forest(&self, at: (f64, f64)) -> bool {
        self.share(at) >= 0.5
    }

    /// The distance in map metres from the cell at the position to the nearest cell that is not forest (centre to
    /// centre, so a forest cell next to a clearing is one cell away); 0 for a cell that is no forest, at most 255
    /// cells. The border of the map is not an edge.
    #[must_use]
    pub fn edge_distance_m(&self, at: (f64, f64)) -> f64 {
        if !(at.0.is_finite() && at.1.is_finite()) || self.size == 0 {
            return 0.0;
        }
        let (col, row) = self.cell_of(at);
        let d = self.dist.get(row * self.size + col).copied().unwrap_or(0);
        f64::from(d) * self.cell_m
    }

    /// The small clusters that became tree groups, in the order of the cells (south row first).
    #[must_use]
    pub fn groups(&self) -> &[TreeGroup] {
        &self.groups
    }

    /// The leaf type that OSM gives the forest area at the position: `None` for no area, an area without a
    /// `leaf_type` (or `wood`) and a mixed one.
    #[must_use]
    pub fn osm_leaf(&self, at: (f64, f64)) -> Option<Leaf> {
        if !(at.0.is_finite() && at.1.is_finite()) || self.size == 0 {
            return None;
        }
        let (col, row) = self.cell_of(at);
        match self.leaf.get(row * self.size + col).copied()? {
            LEAF_BROAD => Some(Leaf::Broadleaved),
            LEAF_NEEDLE => Some(Leaf::Needleleaved),
            _ => None,
        }
    }

    /// The species OSM names for the forest area at the position (see [`osm_species`]): empty for no area, an
    /// area that names none (also one on top of an area that does) and a position that is not a number.
    #[must_use]
    pub fn osm_species(&self, at: (f64, f64)) -> &[String] {
        usize::from(self.osm_species_id(at))
            .checked_sub(1)
            .and_then(|i| self.lists.get(i))
            .map_or(&[], Vec::as_slice)
    }

    /// A number for the list of [`Forest::osm_species`] at the position: 0 for none, and the same number for the
    /// same list.
    pub(super) fn osm_species_id(&self, at: (f64, f64)) -> u16 {
        if !(at.0.is_finite() && at.1.is_finite()) || self.size == 0 {
            return 0;
        }
        let (col, row) = self.cell_of(at);
        self.species
            .get(row * self.size + col)
            .copied()
            .unwrap_or(0)
    }

    /// Every species name that some area of the map gives its forest, sorted and without repeats.
    #[must_use]
    pub fn osm_species_names(&self) -> std::collections::BTreeSet<&str> {
        self.lists.iter().flatten().map(String::as_str).collect()
    }

    /// The wood at the position. For a place that is no forest the wood of the nearest forest: of the 8 directions
    /// (the 4 along the axes, then the 4 diagonals, each at the rounded down and the rounded up offset) at the cell
    /// distance of the place, or one cell further (the chamfer distance is rounded up), the first that is forest.
    /// `None` when nothing is found there, and when the distance is capped at 255 cells.
    #[must_use]
    pub fn wood(&self, at: (f64, f64)) -> Option<Wood> {
        if !(at.0.is_finite() && at.1.is_finite()) || self.size == 0 {
            return None;
        }
        let (col, row) = self.cell_of(at);
        if self.flags(col, row) & FOREST != 0 {
            return self.wood_of_cell(col, row);
        }
        let d = usize::from(self.outside.get(row * self.size + col).copied()?);
        if d == 0 || d >= usize::from(u8::MAX) {
            return None;
        }
        for reach in [d, d + 1] {
            // a diagonal step costs 4/3 of a cell: the diagonal offset lies between these two
            let low = ((reach * 3) / 4).max(1);
            let high = (reach * 3).div_ceil(4).max(1);
            let probes = [
                (1, 0, reach),
                (-1, 0, reach),
                (0, 1, reach),
                (0, -1, reach),
                (1, 1, low),
                (-1, 1, low),
                (1, -1, low),
                (-1, -1, low),
                (1, 1, high),
                (-1, 1, high),
                (1, -1, high),
                (-1, -1, high),
            ];
            for (sx, sy, n) in probes {
                let (Some(c), Some(r)) =
                    (offset(col, sx, n, self.size), offset(row, sy, n, self.size))
                else {
                    continue;
                };
                if self.flags(c, r) & FOREST != 0 {
                    return self.wood_of_cell(c, r);
                }
            }
        }
        None
    }

    fn wood_of_cell(&self, col: usize, row: usize) -> Option<Wood> {
        let run = run_at(&self.row_start, &self.runs, col, row)?;
        self.woods.get(usize::try_from(run.wood).ok()?).copied()
    }

    /// The connected areas (4-neighbours) that are no forest, computed anew at every call.
    pub(crate) fn open_areas(&self) -> OpenAreas {
        let (row_start, mut runs, mut parent) =
            connected_runs(self.size, |col, row| self.flags(col, row) & FOREST == 0);
        let mut cells: Vec<u64> = Vec::new();
        // a root comes before every other run of its area
        for i in 0..runs.len() {
            let root = find(&mut parent, i);
            let id = if root == i {
                cells.push(0);
                u32::try_from(cells.len() - 1).unwrap_or(u32::MAX)
            } else {
                runs.get(root).map_or(0, |r| r.wood)
            };
            if let Some(run) = runs.get_mut(i) {
                run.wood = id;
                if let Some(n) = usize::try_from(id).ok().and_then(|k| cells.get_mut(k)) {
                    *n += u64::from(run.to - run.from);
                }
            }
        }
        OpenAreas {
            cell_m: self.cell_m,
            size: self.size,
            row_start,
            runs,
            cells,
        }
    }

    /// The distance to the forest outline in map metres, positive inside the forest and negative outside, bilinear
    /// between the cell centres. A forest cell next to a cell that is no forest is half a cell inside, that one half
    /// a cell outside, so the value is 0 on the outline and has no jump there. The map border is no outline; the
    /// distances are capped at 255 cells. 0 for a position that is not a number.
    #[must_use]
    pub fn signed_edge_m(&self, at: (f64, f64)) -> f64 {
        if !(at.0.is_finite() && at.1.is_finite()) || self.size == 0 {
            return 0.0;
        }
        let last = self.last();
        let axis = |v: f64| {
            let c = (v / self.cell_m - 0.5).clamp(0.0, as_f64(last));
            let c0 = to_index(c.floor(), last);
            (c0, (c0 + 1).min(last), c - as_f64(c0))
        };
        let (c0, c1, tx) = axis(at.0);
        let (r0, r1, ty) = axis(at.1);
        let v = |c: usize, r: usize| self.signed_cell_edge(c, r);
        let south = v(c0, r0) * (1.0 - tx) + v(c1, r0) * tx;
        let north = v(c0, r1) * (1.0 - tx) + v(c1, r1) * tx;
        (south * (1.0 - ty) + north * ty) * self.cell_m
    }

    /// The most that [`Forest::signed_edge_m`] gives in the box from `low` to `high`, up to rounding.
    pub(super) fn most_signed_edge_m(&self, low: (f64, f64), high: (f64, f64)) -> f64 {
        let last = self.last();
        let axis = |v: f64| to_index((v / self.cell_m - 0.5).max(0.0).floor(), last);
        let range = |from: f64, to: f64| axis(from)..=(axis(to) + 1).min(last);
        let mut most = f64::NEG_INFINITY;
        for row in range(low.1, high.1) {
            for col in range(low.0, high.0) {
                most = most.max(self.signed_cell_edge(col, row));
            }
        }
        most * self.cell_m
    }

    /// The distance of the centre of a cell to the outline in cells, positive inside the forest.
    fn signed_cell_edge(&self, col: usize, row: usize) -> f64 {
        let i = row * self.size + col;
        if self.flags(col, row) & FOREST != 0 {
            f64::from(self.dist.get(i).copied().unwrap_or(0)) - 0.5
        } else {
            0.5 - f64::from(self.outside.get(i).copied().unwrap_or(0))
        }
    }

    /// The distances inside and outside, and the woods.
    fn refresh_distances(&mut self) {
        self.dist = chamfer(&self.cells, self.size, |c| c & FOREST == 0);
        self.outside = chamfer(&self.cells, self.size, |c| c & FOREST != 0);
        self.refresh_woods();
    }

    /// The connected woods as runs per row.
    fn refresh_woods(&mut self) {
        let side = self.size;
        let cell_area = self.cell_m * self.cell_m;
        let (row_start, runs, mut parent) =
            connected_runs(side, |col, row| self.flags(col, row) & FOREST != 0);
        self.row_start = row_start;
        self.runs = runs;
        self.woods.clear();
        // number the woods in the order of their first runs
        for row in 0..side {
            let from = self.row_start.get(row).copied().unwrap_or(0);
            let to = self.row_start.get(row + 1).copied().unwrap_or(0);
            for i in usize::try_from(from).unwrap_or(0)..usize::try_from(to).unwrap_or(0) {
                let root = find(&mut parent, i);
                let Some(&run) = self.runs.get(i) else {
                    continue;
                };
                let id = if root == i {
                    self.woods.push(Wood {
                        first_cell: (run.from, u32::try_from(row).unwrap_or(u32::MAX)),
                        area_m2: 0.0,
                    });
                    self.woods.len() - 1
                } else {
                    self.runs
                        .get(root)
                        .and_then(|r| usize::try_from(r.wood).ok())
                        .unwrap_or(0)
                };
                if let Some(r) = self.runs.get_mut(i) {
                    r.wood = u32::try_from(id).unwrap_or(u32::MAX);
                }
                if let Some(w) = self.woods.get_mut(id) {
                    w.area_m2 += f64::from(run.to - run.from) * cell_area;
                }
            }
        }
    }
}

/// The cells of `inside` as runs per row (`row_start` as in [`Forest`]) and the union-find of the runs: runs of
/// consecutive cells, joined where a run overlaps one of the row before. The earliest run of a part is its root.
fn connected_runs(
    side: usize,
    inside: impl Fn(usize, usize) -> bool,
) -> (Vec<u32>, Vec<WoodRun>, Vec<u32>) {
    let mut row_start = Vec::new();
    let mut runs: Vec<WoodRun> = Vec::new();
    let mut parent: Vec<u32> = Vec::new();
    let mut prev = 0..0;
    for row in 0..side {
        let start = runs.len();
        row_start.push(u32::try_from(start).unwrap_or(u32::MAX));
        let mut col = 0;
        while col < side {
            if !inside(col, row) {
                col += 1;
                continue;
            }
            let from = col;
            while col < side && inside(col, row) {
                col += 1;
            }
            let id = u32::try_from(runs.len()).unwrap_or(u32::MAX);
            parent.push(id);
            runs.push(WoodRun {
                from: u32::try_from(from).unwrap_or(u32::MAX),
                to: u32::try_from(col).unwrap_or(u32::MAX),
                wood: 0,
            });
        }
        let current = start..runs.len();
        let mut p = prev.start;
        for i in current.clone() {
            let Some(&run) = runs.get(i) else {
                continue;
            };
            while p < prev.end && runs.get(p).is_some_and(|r| r.to <= run.from) {
                p += 1;
            }
            let mut k = p;
            while k < prev.end && runs.get(k).is_some_and(|o| o.from < run.to) {
                join(&mut parent, k, i);
                k += 1;
            }
        }
        prev = current;
    }
    row_start.push(u32::try_from(runs.len()).unwrap_or(u32::MAX));
    (row_start, runs, parent)
}

/// The run of the row `row` that holds the column `col`.
fn run_at<'a>(
    row_start: &[u32],
    runs: &'a [WoodRun],
    col: usize,
    row: usize,
) -> Option<&'a WoodRun> {
    let from = usize::try_from(*row_start.get(row)?).ok()?;
    let to = usize::try_from(*row_start.get(row + 1)?).ok()?;
    let runs = runs.get(from..to)?;
    let col = u32::try_from(col).ok()?;
    let run = runs.get(runs.partition_point(|r| r.to <= col))?;
    (run.from <= col).then_some(run)
}

/// The connected areas of a [`Forest`] that are no forest.
#[derive(Debug, Clone)]
pub(crate) struct OpenAreas {
    cell_m: f64,
    size: usize,
    row_start: Vec<u32>,
    runs: Vec<WoodRun>,
    /// The cells of every area.
    cells: Vec<u64>,
}

impl OpenAreas {
    /// The size in square map metres of the open area that holds the position; 0 for a forest cell.
    pub(crate) fn area_m2(&self, at: (f64, f64)) -> f64 {
        if !(at.0.is_finite() && at.1.is_finite()) || self.size == 0 {
            return 0.0;
        }
        let last = self.size - 1;
        let col = to_index((at.0 / self.cell_m).floor(), last);
        let row = to_index((at.1 / self.cell_m).floor(), last);
        let cells = run_at(&self.row_start, &self.runs, col, row)
            .and_then(|r| usize::try_from(r.wood).ok())
            .and_then(|i| self.cells.get(i));
        cells.map_or(0.0, |&n| u64_f64(n) * self.cell_m * self.cell_m)
    }
}

/// The root of the run `i` (the earliest run of its wood), with path halving.
fn find(parent: &mut [u32], mut i: usize) -> usize {
    loop {
        let Some(&p) = parent.get(i) else { return i };
        let p = usize::try_from(p).unwrap_or(i);
        if p == i {
            return i;
        }
        let grand = parent.get(p).copied().unwrap_or(0);
        if let Some(slot) = parent.get_mut(i) {
            *slot = grand;
        }
        i = usize::try_from(grand).unwrap_or(p);
    }
}

/// Joins the woods of the runs `a` and `b`; the earlier root stays the root.
fn join(parent: &mut [u32], a: usize, b: usize) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    let (low, high) = (ra.min(rb), ra.max(rb));
    if low != high
        && let Some(slot) = parent.get_mut(high)
    {
        *slot = u32::try_from(low).unwrap_or(u32::MAX);
    }
}

/// `v` moved by `n` cells in the direction `sign` (1 or -1), `None` outside `0..size`.
fn offset(v: usize, sign: i8, n: usize, size: usize) -> Option<usize> {
    let moved = match sign {
        0 => Some(v),
        1 => v.checked_add(n),
        _ => v.checked_sub(n),
    }?;
    (moved < size).then_some(moved)
}

/// Chamfer distance transform (3 for a step, 4 for a diagonal) to the nearest cell for which `seed` is true, in
/// cells rounded up, at most 255. 255 where there is no such cell.
fn chamfer(cells: &[u8], side: usize, seed: impl Fn(u8) -> bool) -> Vec<u8> {
    let mut d: Vec<u16> = cells
        .iter()
        .map(|&c| if seed(c) { 0 } else { u16::MAX })
        .collect();
    let relax = |d: &mut [u16], at: usize, from: Option<usize>, cost: u16| {
        let Some(from) = from else { return };
        let Some(&other) = d.get(from) else { return };
        let candidate = other.saturating_add(cost);
        if let Some(cell) = d.get_mut(at)
            && candidate < *cell
        {
            *cell = candidate;
        }
    };
    for row in 0..side {
        for col in 0..side {
            let at = row * side + col;
            let up = row.checked_sub(1).map(|r| r * side);
            let left = col.checked_sub(1);
            relax(&mut d, at, left.map(|c| row * side + c), 3);
            if let Some(u) = up {
                relax(&mut d, at, Some(u + col), 3);
                relax(&mut d, at, left.map(|c| u + c), 4);
                relax(&mut d, at, (col + 1 < side).then_some(u + col + 1), 4);
            }
        }
    }
    for row in (0..side).rev() {
        for col in (0..side).rev() {
            let at = row * side + col;
            let down = (row + 1 < side).then(|| (row + 1) * side);
            let right = (col + 1 < side).then_some(col + 1);
            relax(&mut d, at, right.map(|c| row * side + c), 3);
            if let Some(u) = down {
                relax(&mut d, at, Some(u + col), 3);
                relax(&mut d, at, right.map(|c| u + c), 4);
                relax(&mut d, at, col.checked_sub(1).map(|c| u + c), 4);
            }
        }
    }
    d.iter()
        .map(|&v| u8::try_from(u32::from(v).div_ceil(3).min(255)).unwrap_or(u8::MAX))
        .collect()
}

/// A connected area found by [`label`].
struct Component {
    seed: usize,
    count: usize,
    sum_col: u64,
    sum_row: u64,
    touches_border: bool,
}

fn neighbours(col: usize, row: usize, side: usize) -> [Option<usize>; 4] {
    [
        col.checked_sub(1).map(|c| row * side + c),
        (col + 1 < side).then(|| row * side + col + 1),
        row.checked_sub(1).map(|r| r * side + col),
        (row + 1 < side).then(|| (row + 1) * side + col),
    ]
}

/// Labels the 4-connected areas of cells whose state is 1: their cells become 2, and the areas come back in the
/// order of their first cell. Iterative, linear in the number of cells.
fn label(state: &mut [u8], side: usize) -> Vec<Component> {
    let mut found = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for seed in 0..state.len() {
        if state.get(seed) != Some(&1) {
            continue;
        }
        let mut comp = Component {
            seed,
            count: 0,
            sum_col: 0,
            sum_row: 0,
            touches_border: false,
        };
        if let Some(s) = state.get_mut(seed) {
            *s = 2;
        }
        stack.push(u32::try_from(seed).unwrap_or(u32::MAX));
        while let Some(i) = stack.pop() {
            let i = usize::try_from(i).unwrap_or(usize::MAX);
            let (col, row) = (i % side, i / side);
            comp.count += 1;
            comp.sum_col += u64::try_from(col).unwrap_or(0);
            comp.sum_row += u64::try_from(row).unwrap_or(0);
            comp.touches_border |= col == 0 || row == 0 || col + 1 == side || row + 1 == side;
            for n in neighbours(col, row, side).into_iter().flatten() {
                if let Some(s) = state.get_mut(n)
                    && *s == 1
                {
                    *s = 2;
                    stack.push(u32::try_from(n).unwrap_or(u32::MAX));
                }
            }
        }
        found.push(comp);
    }
    found
}

/// Gives the labelled area that contains `seed` the state `to` (a labelled area is state 2).
fn repaint(state: &mut [u8], side: usize, seed: usize, to: u8) {
    let mut stack: Vec<u32> = Vec::new();
    if let Some(s) = state.get_mut(seed) {
        *s = to;
    }
    stack.push(u32::try_from(seed).unwrap_or(u32::MAX));
    while let Some(i) = stack.pop() {
        let i = usize::try_from(i).unwrap_or(usize::MAX);
        for n in neighbours(i % side, i / side, side).into_iter().flatten() {
            if let Some(s) = state.get_mut(n)
                && *s == 2
            {
                *s = to;
                stack.push(u32::try_from(n).unwrap_or(u32::MAX));
            }
        }
    }
}

fn blocks_forest(class: SurfaceClass) -> bool {
    matches!(
        class,
        SurfaceClass::Meadow
            | SurfaceClass::Grass
            | SurfaceClass::Farmland
            | SurfaceClass::Orchard
            | SurfaceClass::Scrub
            | SurfaceClass::Settlement
            | SurfaceClass::Sand
            | SurfaceClass::Rock
            | SurfaceClass::Snow
            | SurfaceClass::WaterBed
            | SurfaceClass::Tarmac
    )
}

pub(super) fn is_forest_class(class: SurfaceClass) -> bool {
    matches!(
        class,
        SurfaceClass::ForestConifer | SurfaceClass::ForestDeciduous
    )
}

const F_TREE: u8 = 1;
const F_OSM_FOREST: u8 = 2;
const F_OPEN: u8 = 4;
const F_BLOCK: u8 = 8;

/// A forest area of OSM with what it says about its trees.
struct LeafArea {
    polygon: LandPolygon,
    leaf: u8,
    species: Vec<String>,
}

/// The forest areas with the leaf type and the species they name.
fn leaf_areas(sources: &SurfaceSources<'_>) -> Vec<LeafArea> {
    let area = |class, outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>], leaf, species| LeafArea {
        polygon: LandPolygon {
            class,
            priority: 0,
            outer: outer.to_vec(),
            holes: holes.to_vec(),
        },
        leaf,
        species,
    };
    if let Some(land) = sources.osm {
        land.ground
            .iter()
            .filter(|a| {
                a.tags.get("landuse").map(String::as_str) == Some("forest")
                    || a.tags.get("natural").map(String::as_str) == Some("wood")
            })
            .map(|a| {
                let (class, leaf) = match osm_leaf(&a.tags) {
                    Some(Leaf::Broadleaved) => (SurfaceClass::ForestDeciduous, LEAF_BROAD),
                    Some(Leaf::Needleleaved) => (SurfaceClass::ForestConifer, LEAF_NEEDLE),
                    None => (SurfaceClass::Grass, 0),
                };
                area(class, &a.outer, &a.holes, leaf, osm_species(&a.tags))
            })
            .collect()
    } else {
        // without the tags only the class says it: a deciduous floor is broadleaved, a conifer floor may be no
        // statement at all (the default of an untagged area), so it says nothing
        sources
            .osm_ground
            .iter()
            .filter(|(_, class)| *class == SurfaceClass::ForestDeciduous)
            .map(|(p, class)| area(*class, &p.outer, &p.holes, LEAF_BROAD, Vec::new()))
            .collect()
    }
}

/// The land cover code of every cell, `None` without land cover.
fn land_cover_codes(
    project: &Project,
    cover: Option<&LandCover>,
    side: u32,
    cell_m: f64,
) -> Result<Option<Vec<u8>>, SurfaceError> {
    let Some(cover) = cover else { return Ok(None) };
    let lattice = GeoLattice::new(project, side, cell_m)?;
    let rows: Vec<Vec<u8>> = (0..side)
        .into_par_iter()
        .map(|row| {
            (0..side)
                .map(|col| {
                    lattice
                        .at(col, row)
                        .and_then(|(lat, lon)| cover.class_code(lat, lon))
                        .unwrap_or(0)
                })
                .collect()
        })
        .collect();
    Ok(Some(rows.into_iter().flatten().collect()))
}

/// The facts about every cell that the outline is made from: tree cover, OSM forest, open land, and what blocks forest.
fn cell_flags(
    project: &Project,
    sources: &SurfaceSources<'_>,
    surfaces: &SurfaceGrid,
    lots: &[LotArea],
) -> Result<Vec<u8>, SurfaceError> {
    let (size, cell_m) = (surfaces.size, surfaces.cell_m);
    let width = usize::try_from(size).unwrap_or(0);
    let decided = osm_decided_classes(project, sources.osm, sources.osm_ground, size, cell_m)?;
    let codes = land_cover_codes(project, sources.land_cover, size, cell_m)?;
    let mut flags: Vec<u8> = decided
        .par_iter()
        .enumerate()
        .map(|(i, class)| {
            let mut f = 0;
            if let Some(&code) = codes.as_ref().and_then(|c| c.get(i)) {
                if TREE_CODES.contains(&code) {
                    f |= F_TREE;
                }
                if OPEN_CODES.contains(&code) {
                    f |= F_OPEN;
                }
            }
            match class {
                Some(c) if is_forest_class(*c) => f |= F_OSM_FOREST,
                Some(c) if blocks_forest(*c) => f |= F_BLOCK,
                _ => {}
            }
            match surfaces.class_of(i) {
                Some(SurfaceClass::Tarmac) => f |= F_BLOCK,
                // the user's word: an edit to a class that is no forest
                Some(c) if surfaces.is_edited(i) && !is_forest_class(c) => f |= F_BLOCK,
                _ => {}
            }
            f
        })
        .collect();
    // every lot that lies on the ground keeps its ground (paved or not): no forest on it
    for lot in lots
        .iter()
        .filter(|l| l.placement != Placement::NotAtGround)
    {
        for span in surfaces.polygon_spans(&lot.outer, &lot.holes) {
            let row = usize::try_from(span.row).unwrap_or(0) * width;
            let (from, to) = (
                usize::try_from(span.from).unwrap_or(0),
                usize::try_from(span.to).unwrap_or(0),
            );
            for f in flags.iter_mut().take(row + to).skip(row + from) {
                *f |= F_BLOCK;
            }
        }
    }
    Ok(flags)
}

/// The forest outline of the map (design 5.3), in this order:
///
/// 1. `WorldCover` tree cover (codes 10 and 95) is forest;
/// 2. an OSM `landuse=forest` or `natural=wood` area adds forest, except on a connected `WorldCover` area of
///    shrubland, grassland or bare ground (20, 30, 60) of 0.25 ha real or more inside it, which stays open;
/// 3. cells that an OSM area decided to be meadow, grass, farmland, orchard, scrub, settlement, sand, rock, snow or a
///    water bed, and cells of tarmac, are not forest;
/// 4. connected forest under 0.1 ha real becomes a [`TreeGroup`] and is not forest;
/// 5. holes under 0.05 ha real (not on the border of the map, not cleared by an OSM area) close, and a group inside
///    one is forest again, not a group.
///
/// Cells that a lot of `lots` covers (the lots of the build that lie on the ground; paved or not) and cells that
/// the user edited to a class that is no forest are never forest and stay open when lines close.
///
/// Without land cover only the OSM areas count. `surfaces` gives the grid (its cells and size) and where tarmac is;
/// the heightmap is not read.
///
/// # Errors
///
/// [`SurfaceError::Projection`] if a position cannot be converted.
pub fn forest(
    project: &Project,
    _hm: &Heightmap,
    sources: &SurfaceSources<'_>,
    surfaces: &SurfaceGrid,
    lots: &[LotArea],
) -> Result<Forest, SurfaceError> {
    let (size, cell_m) = (surfaces.size, surfaces.cell_m);
    let width = usize::try_from(size).unwrap_or(0);
    let h = project.scale.horizontal;
    let flags = cell_flags(project, sources, surfaces, lots)?;

    let cell_area = cell_m * cell_m;
    let real_ha = |count: usize| as_f64(count) * cell_area / (h * h) / SQM_PER_HA;

    // 2: large open land inside an OSM forest stays open
    let mut flags = flags;
    let mut state: Vec<u8> = flags
        .iter()
        .map(|&f| u8::from(f & (F_OSM_FOREST | F_OPEN | F_BLOCK) == F_OSM_FOREST | F_OPEN))
        .collect();
    for comp in label(&mut state, width) {
        if real_ha(comp.count) >= OPEN_FROM_HA {
            repaint(&mut state, width, comp.seed, 3);
        }
    }
    let cells: Vec<u8> = flags
        .iter_mut()
        .zip(&state)
        .map(|(f, &s)| {
            let blocked = *f & F_BLOCK != 0 || s == 3;
            if blocked {
                BLOCKED
            } else if *f & (F_TREE | F_OSM_FOREST) != 0 {
                FOREST
            } else {
                0
            }
        })
        .collect();
    drop(flags);
    let mut forest = Forest::with_cells(width, cell_m, cells);

    // 4: small clusters are tree groups; a group that a closing hole then covers is forest again
    state = forest.cells.iter().map(|&c| c & FOREST).collect();
    let mut groups: Vec<(usize, TreeGroup)> = Vec::new();
    for comp in label(&mut state, width) {
        if real_ha(comp.count) < GROUP_BELOW_HA {
            repaint(&mut state, width, comp.seed, 0);
            let n = as_f64(comp.count);
            groups.push((
                comp.seed,
                TreeGroup {
                    at: (
                        (u64_f64(comp.sum_col) / n + 0.5) * cell_m,
                        (u64_f64(comp.sum_row) / n + 0.5) * cell_m,
                    ),
                    area_m2: n * cell_area,
                },
            ));
        }
    }
    for (cell, &s) in forest.cells.iter_mut().zip(&state) {
        if s == 0 {
            *cell &= !FOREST;
        }
    }

    // 5: small holes close
    state = forest.cells.iter().map(|&c| u8::from(c == 0)).collect();
    for comp in label(&mut state, width) {
        if !comp.touches_border && real_ha(comp.count) < HOLE_BELOW_HA {
            repaint(&mut state, width, comp.seed, 3);
        }
    }
    for (cell, &s) in forest.cells.iter_mut().zip(&state) {
        if s == 3 {
            *cell |= FOREST;
        }
    }
    forest.groups = groups
        .into_iter()
        .filter(|(seed, _)| forest.cells.get(*seed).is_some_and(|c| c & FOREST == 0))
        .map(|(_, group)| group)
        .collect();
    drop(state);

    forest.fill_leaves(project, sources)?;
    forest.refresh_distances();
    Ok(forest)
}

fn u64_f64(v: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "sums of cell indices, below 2^53"
    )]
    let f = v as f64;
    f
}

impl Forest {
    /// Gives every cell the leaf type and the species of the smallest forest area that covers it.
    fn fill_leaves(
        &mut self,
        project: &Project,
        sources: &SurfaceSources<'_>,
    ) -> Result<(), SurfaceError> {
        let areas = leaf_areas(sources);
        if areas.is_empty() {
            return Ok(());
        }
        let size = u32::try_from(self.size).unwrap_or(0);
        // the distinct non-empty lists, numbered from 1 (a map with more than 65535 of them leaves the rest unnamed)
        let mut numbered: BTreeMap<Vec<String>, u16> = BTreeMap::new();
        let mut painted: Vec<(LandPolygon, (u8, u16))> = Vec::with_capacity(areas.len());
        for area in areas {
            let id = if area.species.is_empty() {
                0
            } else if let Some(&id) = numbered.get(&area.species) {
                id
            } else if let Ok(id) = u16::try_from(numbered.len() + 1) {
                numbered.insert(area.species.clone(), id);
                self.lists.push(area.species);
                id
            } else {
                0
            };
            painted.push((area.polygon, (area.leaf, id)));
        }
        let layer = osm_painted(project, &painted, size, self.cell_m)?;
        drop(painted);
        self.leaf = layer.iter().map(|&(leaf, _)| leaf).collect();
        if !self.lists.is_empty() {
            self.species = layer.iter().map(|&(_, list)| list).collect();
        }
        Ok(())
    }
}

fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// A run of a built line with its bounding box grown by [`MOVED_M`].
struct Run<'a> {
    points: &'a [(f64, f64)],
    low: (f64, f64),
    high: (f64, f64),
}

impl<'a> Run<'a> {
    fn new(points: &'a [(f64, f64)]) -> Run<'a> {
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in points {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        Run {
            points,
            low: (low.0 - MOVED_M, low.1 - MOVED_M),
            high: (high.0 + MOVED_M, high.1 + MOVED_M),
        }
    }

    /// Whether some part of the run lies within [`MOVED_M`] of `p`.
    fn is_near(&self, p: (f64, f64)) -> bool {
        if p.0 < self.low.0 || p.0 > self.high.0 || p.1 < self.low.1 || p.1 > self.high.1 {
            return false;
        }
        if let [only] = self.points {
            return (p.0 - only.0).hypot(p.1 - only.1) <= MOVED_M;
        }
        self.points
            .windows(2)
            .any(|w| matches!(*w, [a, b] if segment_distance(p, a, b) <= MOVED_M))
    }
}

/// A point of a line and the direction of the segment it lies on (not normalised; (1, 0) for a lone point).
type Sample = ((f64, f64), (f64, f64));

/// Points along `line` about `step` apart, the vertices included.
fn samples(line: &[(f64, f64)], step: f64) -> Vec<Sample> {
    let mut out = Vec::new();
    if let [only] = line {
        out.push((*only, (1.0, 0.0)));
    }
    let mut last_dir = (1.0, 0.0);
    for w in line.windows(2) {
        let [a, b] = *w else { continue };
        let dir = (b.0 - a.0, b.1 - a.1);
        last_dir = dir;
        let parts = to_index((dir.0.hypot(dir.1) / step).ceil(), 100_000).max(1);
        for i in 0..parts {
            let t = as_f64(i) / as_f64(parts);
            out.push(((a.0 + dir.0 * t, a.1 + dir.1 * t), dir));
        }
    }
    if let Some(&last) = line.last()
        && line.len() > 1
    {
        out.push((last, last_dir));
    }
    out.retain(|(p, d)| p.0.is_finite() && p.1.is_finite() && d.0.is_finite() && d.1.is_finite());
    out
}

/// Forest closes over a line that left (design 9.2, rule 4): cells without tree cover within the half width of the
/// line plus 5 m real of a line the build dropped, or of the stretches of a line that lie more than 3 m (map metres)
/// from everything built of it, become forest if forest lies on both sides of the line within 15 m real of the cell
/// (a line along the edge of a forest closes nothing). An area that an OSM area cleared
/// stays open. Whether a stretch moved is measured on points of the OSM line about a cell apart; a line that moved
/// only in part closes only there. Returns the number of cells that became forest.
///
/// Decisions are made on the forest as it was before the call.
pub fn close_line_gaps(forest: &mut Forest, s: &Surroundings, scale_h: f64) -> usize {
    if forest.size == 0 || !(scale_h.is_finite() && scale_h > 0.0) {
        return 0;
    }
    let side = forest.size;
    let cell_m = forest.cell_m;
    // the cell, the line point that reached it and the direction of the line there
    let mut candidates: Vec<(usize, Sample)> = Vec::new();
    for line in &s.lines {
        let runs: Vec<Run<'_>> = line
            .built
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| Run::new(r))
            .collect();
        let half = if line.half_width_m.is_finite() {
            line.half_width_m.max(0.0)
        } else {
            0.0
        };
        let radius = half + GAP_EXTRA_REAL_M * scale_h;
        let reach = to_index((radius / cell_m).ceil(), 1000);
        for sample in samples(&line.original, cell_m) {
            let p = sample.0;
            if runs.iter().any(|r| r.is_near(p)) {
                continue;
            }
            let (pc, pr) = forest.cell_of(p);
            for row in pr.saturating_sub(reach)..=(pr + reach).min(side - 1) {
                for col in pc.saturating_sub(reach)..=(pc + reach).min(side - 1) {
                    let centre = ((as_f64(col) + 0.5) * cell_m, (as_f64(row) + 0.5) * cell_m);
                    if (centre.0 - p.0).hypot(centre.1 - p.1) <= radius
                        && forest.flags(col, row) == 0
                    {
                        candidates.push((row * side + col, sample));
                    }
                }
            }
        }
    }
    // one decision per cell, by the first line point that reached it
    candidates.sort_by_key(|c| c.0);
    candidates.dedup_by_key(|c| c.0);
    let near = to_index((GAP_FOREST_REAL_M * scale_h / cell_m).ceil(), 1000);
    let near_m = GAP_FOREST_REAL_M * scale_h;
    let grow: Vec<usize> = candidates
        .into_iter()
        .filter(|&(i, (p, dir))| {
            let (col, row) = (i % side, i / side);
            let centre = ((as_f64(col) + 0.5) * cell_m, (as_f64(row) + 0.5) * cell_m);
            // forest within reach on both sides of the line (the half-planes of its segment)
            let (mut left, mut right) = (false, false);
            'rows: for r in row.saturating_sub(near)..=(row + near).min(side - 1) {
                for c in col.saturating_sub(near)..=(col + near).min(side - 1) {
                    if forest.flags(c, r) & FOREST == 0 {
                        continue;
                    }
                    let other = ((as_f64(c) + 0.5) * cell_m, (as_f64(r) + 0.5) * cell_m);
                    if (other.0 - centre.0).hypot(other.1 - centre.1) > near_m {
                        continue;
                    }
                    let cross = dir.0 * (other.1 - p.1) - dir.1 * (other.0 - p.0);
                    left |= cross > 0.0;
                    right |= cross < 0.0;
                    if left && right {
                        break 'rows;
                    }
                }
            }
            left && right
        })
        .map(|(i, _)| i)
        .collect();
    for &i in &grow {
        if let Some(cell) = forest.cells.get_mut(i) {
            *cell |= FOREST;
        }
    }
    if !grow.is_empty() {
        forest.refresh_distances();
    }
    grow.len()
}
