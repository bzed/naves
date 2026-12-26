// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which vertices of the terrain a lake is dug at and which are its shore, and the squares its water is laid with.
//!
//! **The shore is ground.** The water of a lake is one level surface, seen wherever the ground lies under it. So every vertex
//! next to one the lake holds must stand above the water, by itself or raised a little ([`Basin::settled`]). A vertex of the
//! lake beside a lower place is not dug: it is shore itself, with the height it has, and where it is too low for that as well
//! the shore goes on further into the lake. What is left has ground around it on all sides. Only a small hollow that the
//! ground closes behind is filled ([`Basin::fill`]).
//!
//! **The bed of a small stream may rise to the shore** (`Site::Bed`): where its V cuts into the shore of a lake, the vertex is
//! raised to a sill just over the water ([`sill_allowed`]), so that the lake ends there and the stream comes in
//! over it.
//!
//! **The squares lie on the terrain's own grid** ([`Basin::tiles`]). Each covers whole cells, every cell that touches the
//! lake's water lies in one, and beside those only cells whose ground is above the water. The edges of the squares then run
//! along ground that stands over them, and the line one sees is where the ground meets the water.

use std::collections::{BTreeMap, BTreeSet};

use super::lakes::WaterMask;
use super::{
    LAKE_GROUND_ABOVE_M, LAKE_PLANE_OVERLAP_M, LAKE_PLANE_SIDE_M, LAKE_RAISE_MAX_M, OTHER_WATER_M,
    SHEET_SHOWS_M,
};
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::water::beds::{ChannelAt, shore_depth};
use crate::water::network::Lake;

/// A part of a lake smaller than this many vertices of the terrain is no lake but a hole of the grid.
pub(super) const PART_MIN: usize = 6;

/// The water of a lake goes on into hollows beside it of one part in this many of the lake, all together.
const HOLLOW_SHARE: usize = 10;

/// The most vertices a lake has whose shore is compared with its outline ([`Basin::agreement`]): the grid is fine enough for a
/// larger one.
const AGREEMENT_MAX: usize = 400;

/// How many places are read along the side of a cell for that.
const AGREEMENT_STEPS: i64 = 4;

/// How far the bed of a small stream is raised to a sill where it meets a lake, in metres, and how far where the ground it was
/// dug into stands as high as the sill: that only fills the end of its channel again.
const BED_RAISE_MAX_M: f64 = 1.0;
const BED_FILL_MAX_M: f64 = 1.7;

/// Whether the bed of a small stream at the height `bed`, dug into ground at `own`, may be raised to `target`.
pub(crate) fn sill_allowed(bed: f64, own: f64, target: f64) -> bool {
    let most = if target - own <= LAKE_RAISE_MAX_M {
        BED_FILL_MAX_M
    } else {
        BED_RAISE_MAX_M
    };
    target - bed <= most
}

/// The ground of a vertex beside a lake.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Site {
    /// Beyond the edge of the map.
    Off,
    /// Under another water that stands about as high.
    Water,
    /// A height the lake cannot change: a road, a track or a lot, or the bed of another water.
    Fixed(f64),
    /// The ground as it is, which can be raised.
    Own(f64),
    /// The bed of a small stream that meets the lake, which can be raised to a sill, and the ground it is dug into.
    Bed(f64, f64),
}

/// What a lake is planned on.
pub(super) struct Around<'a> {
    pub base: &'a Heightmap,
    pub lake: &'a Lake,
    pub level: f64,
    /// The vertices a road, a track or a lot stands on, with their height.
    pub roads: &'a BTreeMap<usize, f64>,
    /// The vertices in the channel of a waterway, with its water and its ground there.
    pub channels: &'a BTreeMap<usize, ChannelAt>,
    /// The other lakes, with their level.
    pub lakes: Vec<(&'a WaterMask, f64)>,
}

/// A square of whole cells: its first column and row and its cells along a side.
type Tile = (i64, i64, i64);

/// The vertices around a lake, and which of them it holds.
pub(super) struct Basin<'a> {
    around: Around<'a>,
    mask: &'a WaterMask,
    /// The first column and row of the vertices looked at, which may lie off the map.
    from: (i64, i64),
    width: i64,
    height: i64,
    /// How far a vertex of the shore may be raised, in metres.
    raise_max_m: f64,
    sites: Vec<Site>,
    /// The vertices with the lake's water over them.
    pool: Vec<bool>,
    /// How many vertices the lake has on the map, roads and other water apart.
    wanted: usize,
}

/// The most cells along the side of a square of water.
fn tile_max(cell: f64) -> i64 {
    let most = ((LAKE_PLANE_SIDE_M - LAKE_PLANE_OVERLAP_M) / cell)
        .floor()
        .clamp(1.0, 256.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "held between 1 and 256 just before"
    )]
    let most = most as i64;
    most
}

impl<'a> Basin<'a> {
    /// The vertices of the lake of `mask` and those around it, with every one of the lake's that no road, track or lot stands on.
    /// With `filled`, the lake without its islands, one that lies too low to stand over the water goes under it.
    pub(super) fn new(
        around: Around<'a>,
        mask: &'a WaterMask,
        filled: Option<&WaterMask>,
        raise_max_m: f64,
    ) -> Option<Basin<'a>> {
        let beside = tile_max(f64::from(around.base.cell_m)) + 1;
        let ((c0, c1), (r0, r1)) = mask.extent();
        let from = (i64::from(c0) - beside, i64::from(r0) - beside);
        let width = i64::from(c1) + beside + 1 - from.0;
        let height = i64::from(r1) + beside + 1 - from.1;
        let count = usize::try_from(width.checked_mul(height)?).ok()?;
        let mut basin = Basin {
            around,
            mask,
            from,
            width,
            height,
            raise_max_m,
            sites: Vec::with_capacity(count),
            pool: Vec::with_capacity(count),
            wanted: 0,
        };
        for row in from.1..from.1 + height {
            for col in from.0..from.0 + width {
                let site = basin.read(col, row);
                let on = |mask: &WaterMask| match (u32::try_from(col), u32::try_from(row)) {
                    (Ok(col), Ok(row)) => mask.holds(col, row),
                    _ => false,
                };
                let road = basin
                    .vertex(col, row)
                    .is_none_or(|vertex| basin.around.roads.contains_key(&vertex));
                let lake = !road && on(mask);
                let sunk = !road && filled.is_some_and(on) && !basin.stands(site);
                basin.sites.push(site);
                basin.pool.push(lake || sunk);
                basin.wanted += usize::from(lake);
            }
        }
        Some(basin)
    }

    /// The index of the vertex in the heightmap, or `None` off the map.
    fn vertex(&self, col: i64, row: i64) -> Option<usize> {
        let size = i64::from(self.around.base.size);
        ((0..size).contains(&col) && (0..size).contains(&row))
            .then(|| usize::try_from(row * size + col).ok())
            .flatten()
    }

    /// Its index among those looked at, or `None` for one that is not.
    fn index(&self, col: i64, row: i64) -> Option<usize> {
        let (x, y) = (col - self.from.0, row - self.from.1);
        ((0..self.width).contains(&x) && (0..self.height).contains(&y))
            .then(|| usize::try_from(y * self.width + x).ok())
            .flatten()
    }

    fn read(&self, col: i64, row: i64) -> Site {
        let Some(vertex) = self.vertex(col, row) else {
            return Site::Off;
        };
        if let Some(&road) = self.around.roads.get(&vertex) {
            return Site::Fixed(road);
        }
        let own = self
            .around
            .base
            .h
            .get(vertex)
            .map_or(f64::NAN, |&h| f64::from(h));
        let channel = self.around.channels.get(&vertex);
        if self.mask_holds(col, row) {
            // where the lake ends before its outline, the bed of a small stream that flows into it is dug into its shore
            return match channel {
                Some(channel) if channel.water.is_none() && channel.ground < own => {
                    Site::Bed(channel.ground, own)
                }
                _ => Site::Own(own),
            };
        }
        let lakes = self.around.lakes.iter().filter_map(|(mask, level)| {
            let (Ok(col), Ok(row)) = (u32::try_from(col), u32::try_from(row)) else {
                return None;
            };
            mask.holds(col, row).then_some(*level)
        });
        let other = lakes
            .chain(channel.and_then(|channel| channel.water))
            .fold(f64::NAN, f64::max);
        if other.is_nan() {
            channel.map_or(Site::Own(own), |channel| {
                if channel.ground < own {
                    Site::Bed(channel.ground, own)
                } else {
                    Site::Own(own)
                }
            })
        } else if other > self.around.level - OTHER_WATER_M {
            Site::Water
        } else {
            Site::Fixed(own.min(other))
        }
    }

    fn mask_holds(&self, col: i64, row: i64) -> bool {
        match (u32::try_from(col), u32::try_from(row)) {
            (Ok(col), Ok(row)) => self.mask.holds(col, row),
            _ => false,
        }
    }

    /// The height of the lowest ground at the edge of a square.
    fn over_water(&self) -> f64 {
        self.around.level + LAKE_GROUND_ABOVE_M
    }

    /// Whether the water can end at a vertex of this ground.
    fn stands(&self, site: Site) -> bool {
        match site {
            Site::Off | Site::Water => true,
            Site::Fixed(height) => height > self.around.level - SHEET_SHOWS_M,
            Site::Own(height) => self.over_water() - height <= self.raise_max_m + 1e-6,
            Site::Bed(height, own) => sill_allowed(height, own, self.over_water()),
        }
    }

    fn site(&self, col: i64, row: i64) -> Site {
        self.index(col, row)
            .and_then(|index| self.sites.get(index).copied())
            .unwrap_or(Site::Fixed(f64::NAN))
    }

    fn holds(&self, col: i64, row: i64) -> bool {
        self.index(col, row)
            .is_some_and(|index| self.pool.get(index).copied().unwrap_or(false))
    }

    /// The place of the vertex `index` of those looked at.
    fn place(&self, index: usize) -> (i64, i64) {
        let index = i64::try_from(index).unwrap_or(0);
        (
            self.from.0 + index % self.width.max(1),
            self.from.1 + index / self.width.max(1),
        )
    }

    /// The eight vertices around one.
    fn beside((col, row): (i64, i64)) -> impl Iterator<Item = (i64, i64)> {
        (-1..=1)
            .flat_map(|y| (-1..=1).map(move |x| (x, y)))
            .filter(|&at| at != (0, 0))
            .map(move |(x, y)| (col + x, row + y))
    }

    /// Lets the water into the hollows beside the lake that the ground closes behind, as long as they make no more than
    /// [`HOLLOW_SHARE`] of the lake together. They are under water and not dug: left dry, each would be a pit beside the lake.
    pub(super) fn fill(&mut self) {
        let mut seen = vec![false; self.pool.len()];
        let mut left = self.wanted / HOLLOW_SHARE;
        for first in 0..self.pool.len() {
            if !self.pool.get(first).copied().unwrap_or(false) {
                continue;
            }
            for start in Self::beside(self.place(first)) {
                let mut hollow: Vec<usize> = Vec::new();
                let mut closed = true;
                let mut open = vec![start];
                while let Some((col, row)) = open.pop() {
                    let site = self.site(col, row);
                    if self.holds(col, row) || self.stands(site) {
                        continue;
                    }
                    let Some(index) = self.index(col, row) else {
                        closed = false;
                        continue;
                    };
                    if seen.get(index).copied().unwrap_or(true) {
                        continue;
                    }
                    if let Some(flag) = seen.get_mut(index) {
                        *flag = true;
                    }
                    closed &= matches!(site, Site::Own(_));
                    hollow.push(index);
                    open.extend(Self::beside((col, row)));
                }
                if closed && hollow.len() <= left {
                    left -= hollow.len();
                    for index in hollow {
                        if let Some(flag) = self.pool.get_mut(index) {
                            *flag = true;
                        }
                    }
                }
            }
        }
    }

    /// Takes back every vertex the water could not end beside, and the parts that are left too small.
    pub(super) fn settle(&mut self) {
        let mut open: Vec<usize> = (0..self.pool.len())
            .filter(|&index| self.pool.get(index).copied().unwrap_or(false))
            .collect();
        while let Some(index) = open.pop() {
            if !self.pool.get(index).copied().unwrap_or(false) {
                continue;
            }
            let at = self.place(index);
            let ends = Self::beside(at)
                .all(|(col, row)| self.holds(col, row) || self.stands(self.site(col, row)));
            if ends {
                continue;
            }
            if let Some(flag) = self.pool.get_mut(index) {
                *flag = false;
            }
            if !self.stands(self.site(at.0, at.1)) {
                open.extend(Self::beside(at).filter_map(|(col, row)| self.index(col, row)));
            }
        }
        for part in self.parts() {
            if part.len() < PART_MIN {
                for index in part {
                    if let Some(flag) = self.pool.get_mut(index) {
                        *flag = false;
                    }
                }
            }
        }
    }

    /// The parts of the lake that hang together, each in ascending order.
    fn parts(&self) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.pool.len()];
        let mut out = Vec::new();
        for first in 0..self.pool.len() {
            let mut part = Vec::new();
            let mut open = vec![first];
            while let Some(index) = open.pop() {
                if !self.pool.get(index).copied().unwrap_or(false)
                    || seen.get(index).copied().unwrap_or(true)
                {
                    continue;
                }
                if let Some(flag) = seen.get_mut(index) {
                    *flag = true;
                }
                part.push(index);
                open.extend(
                    Self::beside(self.place(index)).filter_map(|(col, row)| self.index(col, row)),
                );
            }
            if !part.is_empty() {
                part.sort_unstable();
                out.push(part);
            }
        }
        out
    }

    /// The part of the lake that keeps its water, of the vertices no road stands on.
    pub(super) fn kept(&self) -> f64 {
        let held = self
            .pool
            .iter()
            .enumerate()
            .filter(|&(index, &pool)| {
                let (col, row) = self.place(index);
                pool && self.mask_holds(col, row)
            })
            .count();
        let count = |n: usize| f64::from(u32::try_from(n).unwrap_or(u32::MAX));
        if self.wanted == 0 {
            0.0
        } else {
            count(held) / count(self.wanted)
        }
    }

    /// The vertices of the lake that are not dug.
    pub(super) fn undug(&self) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        for (index, _) in self.pool.iter().enumerate().filter(|(_, pool)| !**pool) {
            let (col, row) = self.place(index);
            if self.mask_holds(col, row) {
                out.extend(self.vertex(col, row));
            }
        }
        out
    }

    /// The vertices of the shore that are raised, with the height each is raised to.
    pub(super) fn raised(&self) -> BTreeMap<usize, f64> {
        self.beside_pool()
            .filter(|&(_, site)| {
                matches!(site, Site::Own(height) | Site::Bed(height, _) if height < self.over_water())
            })
            .map(|(vertex, _)| (vertex, self.over_water()))
            .collect()
    }

    /// The vertices of the shore whose ground no other water or road makes, and how high they have to stand.
    pub(super) fn shore(&self) -> BTreeMap<usize, f64> {
        self.beside_pool()
            .filter(|&(_, site)| matches!(site, Site::Own(_) | Site::Bed(..)))
            .map(|(vertex, _)| (vertex, self.over_water()))
            .collect()
    }

    /// The vertices on the map beside those the lake holds.
    fn beside_pool(&self) -> impl Iterator<Item = (usize, Site)> + '_ {
        self.pool
            .iter()
            .enumerate()
            .filter(|(_, pool)| **pool)
            .flat_map(|(index, _)| Self::beside(self.place(index)))
            .filter(|&(col, row)| !self.holds(col, row))
            .filter_map(|(col, row)| Some((self.vertex(col, row)?, self.site(col, row))))
    }

    /// Whether the cell with its first vertex at (`col`, `row`) has the lake's water in it.
    fn wet(&self, col: i64, row: i64) -> bool {
        [(0, 0), (1, 0), (0, 1), (1, 1)]
            .iter()
            .any(|(x, y)| self.holds(col + x, row + y))
    }

    /// Whether a square may lie over that cell though the lake has no water in it: its ground stands over the water.
    fn buried(&self, col: i64, row: i64) -> bool {
        [(0, 0), (1, 0), (0, 1), (1, 1)]
            .iter()
            .all(|(x, y)| match self.site(col + x, row + y) {
                Site::Off => true,
                Site::Water => false,
                Site::Fixed(height) | Site::Own(height) | Site::Bed(height, _) => {
                    self.holds(col + x, row + y) || height >= self.over_water()
                }
            })
    }

    /// The squares the water is laid with, `most` of them at most, as the middle and the side of each, and whether they are all.
    ///
    /// Row by row, each cell that has none yet gets the largest square around it that lies on no other and only on cells that
    /// are wet or buried. Every wet cell is in one, as a cell is a square itself.
    pub(super) fn tiles(&self, most: usize) -> (Vec<(Pt, f64)>, bool) {
        let cell = f64::from(self.around.base.cell_m);
        let largest = tile_max(cell);
        // how many cells before (col, row) in both directions may not lie under a square, for the count in a square
        let across = self.width + 1;
        let at = |x: i64, y: i64| usize::try_from(y * across + x).unwrap_or(usize::MAX);
        let mut barred = vec![0_u32; self.pool.len() + at(0, 1) + self.height_len()];
        for y in 0..self.height {
            for x in 0..self.width {
                let (col, row) = (self.from.0 + x, self.from.1 + y);
                let bar = u32::from(!(self.wet(col, row) || self.buried(col, row)));
                let read = |x, y| barred.get(at(x, y)).copied().unwrap_or(0);
                let sum = bar + read(x, y + 1) + read(x + 1, y) - read(x, y);
                if let Some(slot) = barred.get_mut(at(x + 1, y + 1)) {
                    *slot = sum;
                }
            }
        }
        let open = |(x, y, n): Tile| {
            let read = |x, y| barred.get(at(x, y)).copied().unwrap_or(u32::MAX);
            x >= 0
                && y >= 0
                && x + n <= self.width
                && y + n <= self.height
                && read(x + n, y + n) + read(x, y) == read(x + n, y) + read(x, y + n)
        };
        let mut covered = vec![false; self.pool.len()];
        let index = |x: i64, y: i64| usize::try_from(y * self.width + x).unwrap_or(usize::MAX);
        let mut out = Vec::new();
        for y in 0..self.height {
            for x in 0..self.width {
                if !self.wet(self.from.0 + x, self.from.1 + y)
                    || covered.get(index(x, y)).copied().unwrap_or(true)
                {
                    continue;
                }
                if out.len() >= most {
                    return (out, false);
                }
                let free = |(x, y, n): Tile| {
                    (y..y + n).all(|y| {
                        (x..x + n).all(|x| !covered.get(index(x, y)).copied().unwrap_or(true))
                    })
                };
                let (left, top, n) = (1..=largest)
                    .rev()
                    .find_map(|n| {
                        (0..n)
                            .flat_map(|up| (0..n).map(move |left| (x - left, y - up, n)))
                            .find(|&tile| open(tile) && free(tile))
                    })
                    .unwrap_or((x, y, 1));
                for row in top..top + n {
                    for col in left..left + n {
                        if let Some(flag) = covered.get_mut(index(col, row)) {
                            *flag = true;
                        }
                    }
                }
                let metres =
                    |cells: i64| f64::from(i32::try_from(cells).unwrap_or(i32::MAX)) * cell;
                let middle = |first: i64, n: i64| metres(first) + metres(n) / 2.0;
                out.push((
                    (middle(self.from.0 + left, n), middle(self.from.1 + top, n)),
                    metres(n) + LAKE_PLANE_OVERLAP_M,
                ));
            }
        }
        (out, true)
    }

    fn height_len(&self) -> usize {
        usize::try_from(self.height).unwrap_or(0).saturating_add(2)
    }

    /// How well the water one sees fills the outline of the lake: the ground both have over the ground either has, away from
    /// roads. `None` for a lake so large that the grid follows any outline.
    pub(super) fn agreement(&self) -> Option<f64> {
        if self.pool.iter().filter(|pool| **pool).count() > AGREEMENT_MAX {
            return None;
        }
        let cell = f64::from(self.around.base.cell_m);
        let lake = self.around.lake;
        let level = self.around.level;
        let place = |col: i64| f64::from(i32::try_from(col).unwrap_or(i32::MAX)) * cell;
        // the ground once the lake is dug, and `None` where something else has made it
        let ground = |col: i64, row: i64| -> Option<f64> {
            let own = match self.site(col, row) {
                Site::Own(height) => height,
                Site::Off | Site::Water | Site::Fixed(_) | Site::Bed(..) => return None,
            };
            Some(if !self.holds(col, row) {
                own.max(level)
            } else if self.mask_holds(col, row) {
                let shore = lake.shore_distance((place(col), place(row)));
                own.min(level - shore_depth(shore, f64::MAX))
            } else {
                own
            })
        };
        let (mut both, mut either) = (0_u32, 0_u32);
        for row in self.from.1..self.from.1 + self.height - 1 {
            for col in self.from.0..self.from.0 + self.width - 1 {
                let near = Self::beside((col, row))
                    .chain([(col, row)])
                    .any(|(col, row)| self.wet(col, row) || self.mask_holds(col, row));
                let corners =
                    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| ground(col + x, row + y));
                let [Some(first), Some(next), Some(below), Some(far)] = corners else {
                    continue;
                };
                if !near {
                    continue;
                }
                for step in 0..AGREEMENT_STEPS * AGREEMENT_STEPS {
                    let part = |k: i64| {
                        (f64::from(i32::try_from(k).unwrap_or(0)) + 0.5)
                            / f64::from(i32::try_from(AGREEMENT_STEPS).unwrap_or(1))
                    };
                    let (u, v) = (part(step % AGREEMENT_STEPS), part(step / AGREEMENT_STEPS));
                    let inside = lake.in_water((place(col) + u * cell, place(row) + v * cell));
                    // the cell's two triangles, as the game reads them
                    let height = if u + v <= 1.0 {
                        first + (next - first) * u + (below - first) * v
                    } else {
                        far + (below - far) * (1.0 - u) + (next - far) * (1.0 - v)
                    };
                    let seen = self.wet(col, row) && height < level;
                    both += u32::from(inside && seen);
                    either += u32::from(inside || seen);
                }
            }
        }
        (either > 0).then(|| f64::from(both) / f64::from(either))
    }

    /// The vertices of the lake on the map: how many no road stands on, and the middle one.
    pub(super) fn size(&self) -> usize {
        self.wanted
    }
}
