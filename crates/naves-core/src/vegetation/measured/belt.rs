// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The measured cover of the dwarf-pine belt (measured density design 5.5): the cover over all ground, and, where only
//! data without low growth exists, the tree line of the highest trees with an assumed belt above it.

use std::collections::BTreeMap;

use rayon::prelude::*;

use super::{MeasuredCover, NOT_FOREST, SMOOTH_REAL_M, Sums, add_row, disc, ratio, smooth};
use crate::heightmap::Heightmap;
use crate::project::Project;
use crate::surface::{GeoLattice, SurfaceError};
use crate::treecover::TreeCover;
use crate::vegetation::bands::{
    horizontal, project_bands, real_height_m, tree_line_m, value_noise,
};
use crate::vegetation::forest::Forest;

/// The assumed cover of the belt at the highest trees (measured density design 5.5).
pub const BELT_AT_LIMIT: f64 = 0.30;
/// The assumed belt is gone this many real metres above the highest trees.
pub const ASSUMED_BELT_REAL_M: f64 = 150.0;
/// A belt cover of this or more is a closed thicket.
pub const THICKET_FROM: f64 = 0.60;

/// The wavelength of the noise of the assumed belt (real metres).
const BELT_WAVE_REAL_M: f64 = 150.0;
/// The lattice of the noise of the assumed belt.
const BELT_LATTICE: u32 = 37;
/// How far a measurement of a file with low growth reaches (real metres).
const NEAR_REAL_M: f64 = 5000.0;
/// The side of a cell of the grid on which the reach of the measurements is found (real metres).
const COARSE_REAL_M: f64 = 100.0;
/// The height of a step of the search for the highest trees (real metres).
const STEP_REAL_M: f64 = 50.0;
/// A step counts with at least this much ground (real square metres: 5 ha).
const STEP_MIN_M2: f64 = 50_000.0;
/// The cover that makes a cell one with trees (percent).
const TREES_FROM: u8 = 30;
/// A step has trees with them on at least this share of its ground.
const TREE_GROUND: f64 = 0.10;
/// The highest trees lie at most this far below the tree line of the profile (real metres).
const LIMIT_UNDER_PROFILE_M: f64 = 400.0;

/// The ground of a height step: the cells that data without low growth measures, and those of them with trees.
type Steps = BTreeMap<i64, (u64, u64)>;

/// The highest trees of a map without EU data (measured density design 3, 5.5), in real metres: of the steps of 50 m
/// of real height that hold at least 5 ha real, the top of the highest with trees (a cover of 30 % or more) on at
/// least 10 % of its ground. The ground is the cells that a file without low growth measures and no file with low
/// growth does: ground without a measurement (no data, or a loss) is not treeless ground, so it counts neither for the
/// 10 %, nor for the 5 ha, nor for the steps above.
///
/// `None` where there is no real tree line: fewer than two such steps above it, a line more than 400 m below that of
/// the profile, `[[vegetation.band]]` in the project, or low growth measured on half of the map or more.
///
/// # Errors
///
/// [`SurfaceError`] if a map position cannot be converted to latitude and longitude.
pub fn tree_limit_m(
    project: &Project,
    cover: &TreeCover,
    hm: &Heightmap,
    forest: &Forest,
) -> Result<Option<f64>, SurfaceError> {
    let (top, low) = search(project, cover, hm, forest, Ground::WithoutLowGrowth)?;
    Ok(top.filter(|_| low < 0.5))
}

/// The highest trees of the data, for the size of the trees (measured density design 10): like [`tree_limit_m`], but
/// on all measured ground, also where the files with low growth measure. At a place a file without low growth counts
/// where it has a measurement (dwarf pine is no tall tree), else the file with low growth.
///
/// `None` where there is no real tree line (as for [`tree_limit_m`]) and with `[[vegetation.band]]` in the project.
///
/// # Errors
///
/// [`SurfaceError`] if a map position cannot be converted to latitude and longitude.
pub fn highest_trees_m(
    project: &Project,
    cover: &TreeCover,
    hm: &Heightmap,
    forest: &Forest,
) -> Result<Option<f64>, SurfaceError> {
    Ok(search(project, cover, hm, forest, Ground::All)?.0)
}

/// Which cells the search for the highest trees looks at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ground {
    /// Only those that no file with low growth measures.
    WithoutLowGrowth,
    /// All measured ones.
    All,
}

/// The highest trees on `ground`, and the share of the map's cells that the files with low growth measure (only
/// counted for [`Ground::WithoutLowGrowth`], else 0).
fn search(
    project: &Project,
    cover: &TreeCover,
    hm: &Heightmap,
    forest: &Forest,
    ground: Ground,
) -> Result<(Option<f64>, f64), SurfaceError> {
    let Some(profile_line) = tree_line_m(&project_bands(project)) else {
        return Ok((None, 0.0));
    };
    if !project.vegetation.bands.is_empty() {
        return Ok((None, 0.0));
    }
    let (size, cell_m) = (forest.size(), forest.cell_m());
    let cells_a_side = u32::try_from(size).unwrap_or(u32::MAX);
    let lattice = GeoLattice::new(project, cells_a_side, cell_m)?;
    let rows: Vec<(Steps, u64)> = (0..cells_a_side)
        .into_par_iter()
        .map(|row| {
            let (mut steps, mut low) = (Steps::new(), 0_u64);
            for col in 0..cells_a_side {
                let Some((lat, lon)) = lattice.at(col, row) else {
                    continue;
                };
                if ground == Ground::WithoutLowGrowth && cover.low_growth_at(lat, lon).is_some() {
                    low += 1;
                    continue;
                }
                let at = (
                    (f64::from(col) + 0.5) * cell_m,
                    (f64::from(row) + 0.5) * cell_m,
                );
                let value = cover.tall_only_at(lat, lon);
                let value = match ground {
                    Ground::WithoutLowGrowth => value,
                    Ground::All => value.or_else(|| cover.low_growth_at(lat, lon)),
                };
                let Some(tall) = value else {
                    continue;
                };
                let height = real_height_m(hm, project.scale.height, at);
                if !height.is_finite() {
                    continue;
                }
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "clamped to a range far beyond any height"
                )]
                let step = (height / STEP_REAL_M).floor().clamp(-1.0e6, 1.0e6) as i64;
                let (ground, trees) = steps.entry(step).or_default();
                *ground += 1;
                if tall >= TREES_FROM {
                    *trees += 1;
                }
            }
            (steps, low)
        })
        .collect();
    let (mut steps, mut low) = (Steps::new(), 0_u64);
    for (row, l) in rows {
        low += l;
        for (step, (ground, trees)) in row {
            let total = steps.entry(step).or_default();
            total.0 += ground;
            total.1 += trees;
        }
    }
    let cells = u64::from(cells_a_side) * u64::from(cells_a_side);
    let real_cell = cell_m / horizontal(&project.scale);
    #[expect(clippy::cast_precision_loss, reason = "cell counts are far below 2^53")]
    let large: Vec<(i64, u64, u64)> = steps
        .into_iter()
        .filter(|&(_, (ground, _))| ground as f64 * real_cell * real_cell >= STEP_MIN_M2)
        .map(|(step, (ground, trees))| (step, ground, trees))
        .collect();
    let found = large
        .iter()
        .rposition(|&(_, ground, trees)| ratio(trees, ground) >= TREE_GROUND);
    let top = found
        .filter(|&i| large.len() - i > 2)
        .and_then(|i| large.get(i))
        .map(|&(step, _, _)| {
            #[expect(clippy::cast_precision_loss, reason = "at most a million steps")]
            let top = (step + 1) as f64 * STEP_REAL_M;
            top
        })
        .filter(|&top| top >= profile_line - LIMIT_UNDER_PROFILE_M);
    Ok((top, ratio(low, cells)))
}

/// What the dwarf-pine belt knows of the data (design 5.5).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Belt {
    /// Percent per cell of the forest grid, south row first: the mean of the largest value of all files over the disc,
    /// a cell without a measurement counting 0.
    mean: Vec<u8>,
    /// The side of the coarse grid in cells and the side of its cell in map metres.
    near_side: usize,
    near_m: f64,
    /// Per coarse cell, whether a measurement of a file with low growth lies within reach.
    near: Vec<bool>,
    limit_m: Option<f64>,
}

/// The index of the cell of side `cell_m` that holds `v`, of `side` cells; outside them the nearest.
pub(super) fn cell_of(v: f64, cell_m: f64, side: usize) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0 and the last cell"
    )]
    let i = (v / cell_m).max(0.0).min(f64::from(u32::MAX)) as usize;
    i.min(side.saturating_sub(1))
}

/// A cell of the coarse grid of [`within`] with a measurement of a file with low growth.
const MARKED: u8 = 0;
/// A cell without one: the byte that the windows of the disc leave out of their sums, as they do with ground that is
/// no forest.
const UNMARKED: u8 = NOT_FOREST;

/// Per cell of the square grid `raw` of [`MARKED`] and [`UNMARKED`] cells, whether a marked one lies within `radius`
/// cells.
fn within(raw: &[&[u8]], radius: f64) -> Vec<bool> {
    let size = raw.len();
    let halves = disc(radius, size);
    let reach = halves.len().saturating_sub(1);
    let marked: Vec<bool> = raw.iter().map(|row| row.contains(&MARKED)).collect();
    let rows: Vec<Vec<bool>> = (0..size)
        .into_par_iter()
        .map(|row| {
            let mut sums = vec![Sums::default(); size];
            for other in row.saturating_sub(reach)..=(row + reach).min(size.saturating_sub(1)) {
                if let (Some(cells), Some(&half), Some(true)) = (
                    raw.get(other),
                    halves.get(other.abs_diff(row)),
                    marked.get(other),
                ) {
                    add_row(&mut sums, cells, half);
                }
            }
            // (`forest` counts the cells that the window does not leave out: here the marked ones)
            sums.iter().map(|sum| sum.forest > 0).collect()
        })
        .collect();
    rows.concat()
}

impl MeasuredCover {
    /// Adds the highest trees of the data ([`highest_trees_m`]), which the size of the trees follows.
    ///
    /// # Errors
    ///
    /// [`SurfaceError`] if a map position cannot be converted to latitude and longitude.
    pub fn with_highest_trees(
        mut self,
        project: &Project,
        cover: &TreeCover,
        hm: &Heightmap,
        forest: &Forest,
    ) -> Result<MeasuredCover, SurfaceError> {
        self.highest_m = highest_trees_m(project, cover, hm, forest)?;
        Ok(self)
    }

    /// The highest trees of the data, real metres; `None` before [`MeasuredCover::with_highest_trees`] and where the
    /// data shows no tree line.
    #[must_use]
    pub fn highest_trees_m(&self) -> Option<f64> {
        self.highest_m
    }

    /// Adds the belt (design 5.5): the cover over all ground, and, when `limit_m` is set, the assumed belt above
    /// that height.
    ///
    /// # Errors
    ///
    /// [`SurfaceError`] if a map position cannot be converted to latitude and longitude.
    pub fn with_belt(
        mut self,
        project: &Project,
        cover: &TreeCover,
        limit_m: Option<f64>,
    ) -> Result<MeasuredCover, SurfaceError> {
        let (size, cell_m) = (self.size, self.cell_m);
        let h = horizontal(&project.scale);
        let cells_a_side = u32::try_from(size).unwrap_or(u32::MAX);
        let lattice = GeoLattice::new(project, cells_a_side, cell_m)?;
        // the coarse grid is never finer than the fine one
        let near_m = (COARSE_REAL_M * h).max(cell_m);
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "not negative, and at most the side of the fine grid"
        )]
        let near_side = (size as f64 * cell_m / near_m).ceil().max(1.0) as usize;
        let coarse = |cell: u32| cell_of((f64::from(cell) + 0.5) * cell_m, near_m, near_side);
        // per row the largest value of every cell, and the coarse columns with a low-growth measurement
        let rows: Vec<(Vec<u8>, Vec<usize>)> = (0..cells_a_side)
            .into_par_iter()
            .map(|row| {
                let mut measured = Vec::new();
                let values = (0..cells_a_side)
                    .map(|col| {
                        let Some((lat, lon)) = lattice.at(col, row) else {
                            return 0;
                        };
                        let column = coarse(col);
                        if measured.last() != Some(&column)
                            && cover.low_growth_at(lat, lon).is_some()
                        {
                            measured.push(column);
                        }
                        cover.highest_at(lat, lon).unwrap_or(0)
                    })
                    .collect();
                (values, measured)
            })
            .collect();
        let mut seeds = vec![vec![UNMARKED; near_side]; near_side];
        for (row, (_, columns)) in (0..cells_a_side).zip(&rows) {
            if let Some(seed_row) = seeds.get_mut(coarse(row)) {
                for &column in columns {
                    if let Some(seed) = seed_row.get_mut(column) {
                        *seed = MARKED;
                    }
                }
            }
        }
        let seeds: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        let values: Vec<&[u8]> = rows.iter().map(|(values, _)| values.as_slice()).collect();
        self.belt = Some(Belt {
            mean: smooth(&values, SMOOTH_REAL_M * h / cell_m).0,
            near_side,
            near_m,
            near: within(&seeds, NEAR_REAL_M * h / near_m),
            limit_m,
        });
        Ok(self)
    }

    /// The cover of the belt at a place of this effective height, 0 to 1 (design 5.5): within 5000 m real of a
    /// measurement of a file with low growth, the mean of the largest value of all files around the place; else, with
    /// a limit, the larger of that mean and the assumed belt above the highest trees, with its noise. `None` where
    /// the belt keeps the noise of design 9.6 and 9.7: without either, and before [`MeasuredCover::with_belt`].
    #[must_use]
    pub fn belt_cover(&self, project: &Project, at: (f64, f64), effective_m: f64) -> Option<f64> {
        let belt = self.belt.as_ref()?;
        if !(at.0.is_finite() && at.1.is_finite()) {
            return None;
        }
        let cell = cell_of(at.1, self.cell_m, self.size) * self.size
            + cell_of(at.0, self.cell_m, self.size);
        let mean = f64::from(*belt.mean.get(cell)?) / 100.0;
        let coarse = cell_of(at.1, belt.near_m, belt.near_side) * belt.near_side
            + cell_of(at.0, belt.near_m, belt.near_side);
        if belt.near.get(coarse).copied().unwrap_or(false) {
            return Some(mean);
        }
        let limit = belt.limit_m?;
        let fade = (BELT_AT_LIMIT * (1.0 - (effective_m - limit) / ASSUMED_BELT_REAL_M))
            .clamp(0.0, BELT_AT_LIMIT);
        let noise = value_noise(
            project.vegetation.seed,
            BELT_LATTICE,
            at,
            BELT_WAVE_REAL_M * horizontal(&project.scale),
        );
        // stretched like the density noise, so that the whole range is used
        let noise = ((noise - 0.5) * 2.6 + 0.5).clamp(0.0, 1.0);
        // (a height that is no number leaves the data)
        Some(mean.max(fade * (0.5 + noise)))
    }

    /// The most that [`MeasuredCover::belt_cover`] gives in the box from `low` to `high`, whatever the heights there;
    /// `None` where it may have no answer at a place of the box.
    pub(in crate::vegetation) fn most_belt_cover(
        &self,
        low: (f64, f64),
        high: (f64, f64),
    ) -> Option<f64> {
        let belt = self.belt.as_ref()?;
        let near = |v: f64| cell_of(v, belt.near_m, belt.near_side);
        let all_near = (near(low.1)..=near(high.1)).all(|row| {
            let first = row * belt.near_side;
            belt.near
                .get(first + near(low.0)..=first + near(high.0))
                .is_some_and(|cells| cells.iter().all(|&n| n))
        });
        let cell = |v: f64| cell_of(v, self.cell_m, self.size);
        let mut most = 0;
        for row in cell(low.1)..=cell(high.1) {
            let first = row * self.size;
            let cells = belt
                .mean
                .get(first + cell(low.0)..=first + cell(high.0))?
                .iter();
            most = cells.copied().fold(most, u8::max);
        }
        let most = f64::from(most) / 100.0;
        if all_near {
            return Some(most);
        }
        // the assumed belt: its largest cover with the largest noise
        belt.limit_m.map(|_| most.max(BELT_AT_LIMIT * 1.5))
    }
}
