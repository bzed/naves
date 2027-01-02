// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The measured tree cover of the forest (measured density design 5.3, 5.4): one smoothed value per forest cell, and
//! the closeness and the thinning that give that cover. That of the dwarf-pine belt (design 5.5) is in the `belt`
//! module.

use rayon::prelude::*;

use crate::project::{Project, Scale};
use crate::surface::{GeoLattice, SurfaceError};
use crate::treecover::TreeCover;
use crate::vegetation::bands::{horizontal, value_noise};
use crate::vegetation::forest::Forest;
use crate::vegetation::stands::{CLOSEST, LOOSEST};

mod belt;

use belt::Belt;
pub use belt::{ASSUMED_BELT_REAL_M, BELT_AT_LIMIT, THICKET_FROM, highest_trees_m, tree_limit_m};
pub(super) use belt::{assumed_cover, cell_of};

/// The byte of a cell without a measurement.
const NONE: u8 = u8::MAX;
/// The byte of a cell that is no forest, in the unsmoothed cells.
const NOT_FOREST: u8 = u8::MAX - 1;
/// The radius of the disc whose measurements make the value of a cell (real metres).
const SMOOTH_REAL_M: f64 = 25.0;
/// The crown cover of a stand times the square of its closeness: a stand of closeness `k` covers about `C / k^2`,
/// so `k = sqrt(C / cover)`, and the loosest stand (`k` 0.85) covers `C / 0.85^2 = 0.58`, below which trees are
/// thinned out.
///
/// `C` is the mean of cover times `k^2` over all rows of the table. The loosest stand really covers more than the
/// `0.58` that `C` gives for it (`0.62` to `0.68` at `k` 0.85), so a measured cover of 50 % is planted about 4 points
/// high, and one towards 60 % more than that. The table is what the ignored test `calibration` of
/// `tests/vegetation_measured.rs` prints: planted cover (and cover times `k^2`) on 9 ha real, five seeds, the made-up
/// crowns of the tests (spruce 4 m, beech 7 m, oak 10 m).
///
/// | `k`  | spruce        | beech         | oak           | mixed         |
/// |------|---------------|---------------|---------------|---------------|
/// | 0.65 | 0.818 (0.346) | 0.887 (0.375) | 0.897 (0.379) | 0.837 (0.354) |
/// | 0.70 | 0.780 (0.382) | 0.840 (0.411) | 0.848 (0.415) | 0.801 (0.392) |
/// | 0.75 | 0.750 (0.422) | 0.781 (0.440) | 0.778 (0.438) | 0.735 (0.414) |
/// | 0.80 | 0.677 (0.433) | 0.708 (0.453) | 0.738 (0.473) | 0.681 (0.436) |
/// | 0.85 | 0.622 (0.449) | 0.657 (0.475) | 0.682 (0.493) | 0.621 (0.449) |
const C: f64 = 0.42;
/// Near the edge of the forest outline the cover is at least this much (design 5.3, 10).
const FLOOR: f64 = 0.10;
/// How far inside the outline the [`FLOOR`] counts (real metres): there a 10 m pixel misses narrow woods and tree
/// rows. Further inside the data counts as it is.
const FLOOR_EDGE_REAL_M: f64 = 25.0;
/// The wavelength of the clumps of open woods (real metres).
const CLUMP_WAVE_REAL_M: f64 = 30.0;
/// The lattice of the clumps.
const CLUMP_LATTICE: u32 = 36;

/// How closely the trees stand and which share of them stays at a place of a measured cover.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverSpacing {
    /// The closeness `k` of the crowns, [`CLOSEST`] to [`LOOSEST`].
    pub closeness: f64,
    /// The share of the trees of the loosest stand that stays, 0 to 1; 1 for a cover that the closeness alone gives.
    pub share: f64,
}

/// The closeness and the share of trees for a measured cover of 0 to 1 (design 5.4); a cover that is no positive
/// number counts as 0.
#[must_use]
pub fn spacing_for_cover(cover: f64) -> CoverSpacing {
    let cover = if cover > 0.0 { cover } else { 0.0 };
    CoverSpacing {
        closeness: (C / cover).sqrt().clamp(CLOSEST, LOOSEST),
        share: (cover / (C / (LOOSEST * LOOSEST))).min(1.0),
    }
}

/// The cover of a forest place `inside_real_m` inside the outline: with the floor of 10 % within 25 m real of it,
/// unless the place is near or above the tree line (asked only for a cover below the floor).
pub(super) fn floored(
    cover: f64,
    inside_real_m: f64,
    near_tree_line: impl FnOnce() -> bool,
) -> f64 {
    if cover >= FLOOR || inside_real_m > FLOOR_EDGE_REAL_M || near_tree_line() {
        cover
    } else {
        FLOOR
    }
}

/// The noise of the clumps of open woods at `at`, 0 to 1.
pub(super) fn clump(seed: u64, scale: &Scale, at: (f64, f64)) -> f64 {
    value_noise(
        seed,
        CLUMP_LATTICE,
        at,
        CLUMP_WAVE_REAL_M * horizontal(scale),
    )
}

/// The smoothed tree cover of every forest cell.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasuredCover {
    size: usize,
    cell_m: f64,
    /// Percent per cell of the forest grid, south row first; [`NONE`] where nothing is measured or no forest.
    cover: Vec<u8>,
    measured_share: f64,
    by_file: Vec<f64>,
    belt: Option<Belt>,
    highest_m: Option<f64>,
}

/// The sums of the forest cells of a disc.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    forest: u32,
    measured: u32,
    percent: u32,
}

impl Sums {
    fn add(&mut self, v: u8) {
        if v != NOT_FOREST {
            self.forest += 1;
            if v != NONE {
                self.measured += 1;
                self.percent += u32::from(v);
            }
        }
    }

    fn remove(&mut self, v: u8) {
        if v != NOT_FOREST {
            self.forest -= 1;
            if v != NONE {
                self.measured -= 1;
                self.percent -= u32::from(v);
            }
        }
    }

    fn plus(&mut self, other: Sums) {
        self.forest += other.forest;
        self.measured += other.measured;
        self.percent += other.percent;
    }
}

/// Adds to `sums` of every column the cells of `row` within `half` columns of it: one pass, with a window that moves.
fn add_row(sums: &mut [Sums], row: &[u8], half: usize) {
    let mut window = Sums::default();
    for &v in row.iter().take(half) {
        window.add(v);
    }
    for (col, sum) in sums.iter_mut().enumerate() {
        if let Some(&v) = row.get(col + half) {
            window.add(v);
        }
        sum.plus(window);
        if let Some(&v) = col.checked_sub(half).and_then(|i| row.get(i)) {
            window.remove(v);
        }
    }
}

pub(super) fn ratio(part: u64, whole: u64) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "cell counts are far below 2^53")]
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

impl MeasuredCover {
    /// Reads `cover` at the centres of the forest cells and smooths it over a disc of 50 m real across, over the
    /// forest cells only, so that a meadow beside a wood does not thin its edge. A cell has a value if at least half
    /// of the forest cells of its disc have a measurement.
    ///
    /// # Errors
    ///
    /// [`SurfaceError`] if a map position cannot be converted to latitude and longitude.
    pub fn new(
        project: &Project,
        cover: &TreeCover,
        forest: &Forest,
    ) -> Result<MeasuredCover, SurfaceError> {
        let (size, cell_m) = (forest.size(), forest.cell_m());
        let files = project.sources.tree_cover.len();
        let lattice = GeoLattice::new(project, u32::try_from(size).unwrap_or(u32::MAX), cell_m)?;
        let rows: Vec<(Vec<u8>, Vec<u64>)> = (0..size)
            .into_par_iter()
            .map(|row| {
                let mut counts = vec![0_u64; files];
                let row_u32 = u32::try_from(row).unwrap_or(u32::MAX);
                let cells = (0..u32::try_from(size).unwrap_or(u32::MAX))
                    .map(|col| {
                        if !forest.is_forest_cell(col, row_u32) {
                            return NOT_FOREST;
                        }
                        let found = lattice
                            .at(col, row_u32)
                            .and_then(|(lat, lon)| cover.at(lat, lon));
                        found.map_or(NONE, |m| {
                            if let Some(count) = counts.get_mut(m.file) {
                                *count += 1;
                            }
                            m.percent
                        })
                    })
                    .collect();
                (cells, counts)
            })
            .collect();
        let mut counts = vec![0_u64; files];
        for (_, row) in &rows {
            for (total, n) in counts.iter_mut().zip(row) {
                *total += n;
            }
        }
        let raw: Vec<&[u8]> = rows.iter().map(|(cells, _)| cells.as_slice()).collect();
        let (smoothed, forest_cells, measured_cells) =
            smooth(&raw, SMOOTH_REAL_M * horizontal(&project.scale) / cell_m);
        Ok(MeasuredCover {
            size,
            cell_m,
            cover: smoothed,
            measured_share: ratio(measured_cells, forest_cells),
            by_file: counts.iter().map(|&n| ratio(n, forest_cells)).collect(),
            belt: None,
            highest_m: None,
        })
    }

    /// The smoothed cover of the forest at the place, 0 to 1; `None` where nothing is measured (the density is random
    /// there, design 9.9) and outside the forest.
    #[must_use]
    pub fn forest_cover(&self, at: (f64, f64)) -> Option<f64> {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return None;
        }
        let cell = |v: f64| cell_of(v, self.cell_m, self.size);
        let v = *self.cover.get(cell(at.1) * self.size + cell(at.0))?;
        (v != NONE).then(|| f64::from(v) / 100.0)
    }

    /// The share of the forest cells that have a value, 0 to 1.
    #[must_use]
    pub fn measured_share(&self) -> f64 {
        self.measured_share
    }

    /// Per file of `sources.tree_cover` the share of the forest cells whose own place that file measures (the first
    /// file of the list that measures there).
    #[must_use]
    pub fn share_by_file(&self) -> &[f64] {
        &self.by_file
    }
}

/// The half width of a disc of radius `radius` cells at every row offset, on a grid of `size` cells a side.
fn disc(radius: f64, size: usize) -> Vec<usize> {
    let radius = if radius > 0.0 { radius } else { 0.0 };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "not negative, and clamped to the map"
    )]
    let reach = (radius.floor().min(f64::from(u32::MAX)) as usize).min(size);
    (0..=reach)
        .map(|dy| {
            #[expect(clippy::cast_precision_loss, reason = "a few hundred cells at most")]
            let dy = dy as f64;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "not negative, and at most the radius"
            )]
            let half = (radius * radius - dy * dy).max(0.0).sqrt().floor() as usize;
            half.min(size)
        })
        .collect()
}

/// The smoothed percent of every cell of the rows of `raw`, with the disc of radius `radius` cells, and the number of
/// forest cells and of those that got a value. The cost is linear in the radius: every row of the disc is a window
/// that moves along the row.
fn smooth(raw: &[&[u8]], radius: f64) -> (Vec<u8>, u64, u64) {
    let size = raw.len();
    let halves = disc(radius, size);
    let reach = halves.len().saturating_sub(1);
    let has_forest: Vec<bool> = raw
        .iter()
        .map(|row| row.iter().any(|&v| v != NOT_FOREST))
        .collect();
    let rows: Vec<(Vec<u8>, u64, u64)> = (0..size)
        .into_par_iter()
        .map(|row| {
            let mut out = vec![NONE; size];
            if !has_forest.get(row).copied().unwrap_or(false) {
                return (out, 0, 0);
            }
            let mut sums = vec![Sums::default(); size];
            for other in row.saturating_sub(reach)..=(row + reach).min(size.saturating_sub(1)) {
                if let (Some(cells), Some(&half), Some(true)) = (
                    raw.get(other),
                    halves.get(other.abs_diff(row)),
                    has_forest.get(other),
                ) {
                    add_row(&mut sums, cells, half);
                }
            }
            let (mut forest, mut measured) = (0, 0);
            let cells = raw.get(row).copied().unwrap_or_default();
            for ((value, sum), &cell) in out.iter_mut().zip(&sums).zip(cells) {
                if cell == NOT_FOREST {
                    continue;
                }
                forest += 1;
                if sum.measured > 0 && sum.measured * 2 >= sum.forest {
                    // (the mean of values up to 100 fits in a byte)
                    let mean = (sum.percent + sum.measured / 2) / sum.measured;
                    *value = u8::try_from(mean).unwrap_or(NONE);
                    measured += 1;
                }
            }
            (out, forest, measured)
        })
        .collect();
    let (mut all, mut forest, mut measured) = (Vec::with_capacity(size * size), 0, 0);
    for (row, f, m) in rows {
        all.extend(row);
        forest += f;
        measured += m;
    }
    (all, forest, measured)
}

#[cfg(test)]
mod tests {
    use super::{NONE, NOT_FOREST, smooth};

    /// Seeded numbers (splitmix64).
    fn next(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A grid with holes: cells without forest and forest cells without a measurement.
    fn grid(size: usize, seed: u64, unmeasured_of_10: u64) -> Vec<Vec<u8>> {
        let mut state = seed;
        (0..size)
            .map(|_| {
                (0..size)
                    .map(|_| {
                        if next(&mut state) % 10 < 3 {
                            NOT_FOREST
                        } else if next(&mut state) % 10 < unmeasured_of_10 {
                            NONE
                        } else {
                            u8::try_from(next(&mut state) % 101).unwrap()
                        }
                    })
                    .collect()
            })
            .collect()
    }

    /// The same as [`smooth`], by looking at every cell for every cell.
    fn brute(raw: &[Vec<u8>], radius: f64) -> (Vec<u8>, u64, u64) {
        let (mut out, mut forest, mut measured) = (Vec::new(), 0, 0);
        for (row, cells) in raw.iter().enumerate() {
            for (col, &cell) in cells.iter().enumerate() {
                let (mut all, mut with, mut sum) = (0_u32, 0_u32, 0_u32);
                for (r, others) in raw.iter().enumerate() {
                    for (c, &v) in others.iter().enumerate() {
                        let (dx, dy) = (col.abs_diff(c), row.abs_diff(r));
                        let d2 = u32::try_from(dx * dx + dy * dy).unwrap();
                        if f64::from(d2) <= radius * radius && v != NOT_FOREST {
                            all += 1;
                            if v != NONE {
                                with += 1;
                                sum += u32::from(v);
                            }
                        }
                    }
                }
                let mut value = NONE;
                if cell != NOT_FOREST {
                    forest += 1;
                    if with > 0 && 2 * with >= all {
                        value = u8::try_from((sum + with / 2) / with).unwrap();
                        measured += 1;
                    }
                }
                out.push(value);
            }
        }
        (out, forest, measured)
    }

    fn check(raw: &[Vec<u8>], radius: f64) {
        let rows: Vec<&[u8]> = raw.iter().map(Vec::as_slice).collect();
        assert_eq!(
            smooth(&rows, radius),
            brute(raw, radius),
            "size {} radius {radius}",
            raw.len()
        );
    }

    #[test]
    fn the_moving_window_is_the_disc() {
        // a radius below one cell, between cells, and larger than the map; the borders are part of every map
        for size in [1, 2, 7, 23] {
            for radius in [0.0, 0.6, 1.0, 1.5, 2.9, 5.0, 12.8, 100.0] {
                // few, about half and most of the forest cells without a measurement
                for (seed, unmeasured) in [(1, 1), (2, 5), (3, 8)] {
                    check(&grid(size, seed, unmeasured), radius);
                }
            }
        }
    }

    #[test]
    fn half_of_the_disc_measured_is_enough_and_less_is_not() {
        // a disc of radius 1 at the middle cell holds the five cells of a cross
        let row = |a, b, c| vec![a, b, c];
        let with = |measured: [bool; 4]| {
            let v = |m| if m { 40 } else { NONE };
            vec![
                row(NOT_FOREST, v(measured[0]), NOT_FOREST),
                row(v(measured[1]), NONE, v(measured[2])),
                row(NOT_FOREST, v(measured[3]), NOT_FOREST),
            ]
        };
        let middle = |raw: &[Vec<u8>]| {
            let rows: Vec<&[u8]> = raw.iter().map(Vec::as_slice).collect();
            smooth(&rows, 1.0).0[4]
        };
        // 3 of 5 measured, then 2 of 5
        assert_eq!(middle(&with([true, true, true, false])), 40);
        assert_eq!(middle(&with([true, true, false, false])), NONE);
        // of four forest cells, two are half
        let mut four = with([true, true, false, false]);
        four[2][1] = NOT_FOREST;
        assert_eq!(middle(&four), 40);
    }
}
