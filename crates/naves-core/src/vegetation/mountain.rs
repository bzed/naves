// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the mountain pine of an alpine map follows (mountain forest design 2): where scrub and rock are drawn, and
//! which places are crests or hollows.

use rayon::prelude::*;

use super::bands::{
    Band, TreeLineProfile, Wander, horizontal, is_belt, place_roll, real_height_m, tree_line_m,
};
use super::tree_line::{STEP_MIN_M2, TreeLineFrom};
use crate::heightmap::Heightmap;
use crate::project::Project;
use crate::surface::{
    SurfaceClass, SurfaceError, SurfaceGrid, SurfaceSources, osm_decided_classes,
};

/// Drawn scrub is mountain pine from this far below the tree line up (real metres) ...
pub const PINE_SCRUB_UNDER_LINE_M: f64 = 500.0;
/// ... and mixes with ordinary scrub over the lowest part of that (real metres).
pub const PINE_SCRUB_MIX_M: f64 = 100.0;
/// Mountain pine stands between the last trees from this far below the tree line up (real metres) ...
pub const PINE_GAPS_UNDER_LINE_M: f64 = 300.0;
/// ... on a share of the ground of the forest that rises evenly from 0 to this at the line.
pub const PINE_GAPS_AT_LINE: f64 = 0.30;
/// Drawn scrub this near to the height of the tree line says where the belt is (real metres).
const BELT_SCRUB_NEAR_M: f64 = 300.0;
/// No tree stands on drawn rock and scree from this far below the tree line up (real metres).
const TREELESS_ROCK_UNDER_LINE_M: f64 = 300.0;
/// A crest lies more than this above the mean of its surroundings (real metres).
const CREST_REAL_M: f64 = 10.0;
/// The surroundings of a place reach this far to every side (real metres).
const AROUND_REAL_M: f64 = 120.0;

const SCRUB: u8 = 1;
const ROCK: u8 = 2;

/// The drawn ground and the shape of the ground of a map with a tree line in the mountains.
#[derive(Debug, Clone, PartialEq)]
pub struct MountainGround {
    line_m: f64,
    from: TreeLineFrom,
    belt_top_m: f64,
    /// The side of the grid of the ground in cells and of a cell in map metres.
    side: usize,
    cell_m: f64,
    /// Per cell [`SCRUB`] and [`ROCK`], south row first.
    drawn: Vec<u8>,
    scrub_at_line: bool,
    /// Per vertex of the heightmap how far it lies above the mean of its surroundings (real metres).
    above_mean: Heightmap,
}

impl MountainGround {
    /// The drawn ground of a map whose `bands` have the tree line `line`. `surfaces` is the ground as decided, with the
    /// user's ground edits and before the forest floor is painted: its scrub is the drawn scrub (of OpenStreetMap, of the
    /// land cover and of the user). Rock is what `sources` has from OpenStreetMap.
    ///
    /// `None` for a map that has no such ground: another profile than the alpine one, `[[vegetation.band]]` in the
    /// project, no belt above the trees, or no ground above a line that is only the profile's.
    ///
    /// # Errors
    ///
    /// [`SurfaceError`] if a map position cannot be converted to latitude and longitude.
    pub fn new(
        project: &Project,
        hm: &Heightmap,
        sources: &SurfaceSources<'_>,
        surfaces: &SurfaceGrid,
        bands: &[Band],
        line: Option<(f64, TreeLineFrom)>,
    ) -> Result<Option<MountainGround>, SurfaceError> {
        let Some((line_m, from)) = line else {
            return Ok(None);
        };
        let belt_top_m = bands
            .iter()
            .rev()
            .find(|b| is_belt(b))
            .map(|b| b.below_m)
            .filter(|&top| tree_line_m(bands).is_some_and(|line| top > line));
        let Some(belt_top_m) = belt_top_m else {
            return Ok(None);
        };
        let scale_v = height_scale(project);
        let rises_above = || hm.h.iter().any(|&h| f64::from(h) / scale_v >= line_m);
        if Wander::of(project).profile != TreeLineProfile::Alpine
            || from == TreeLineFrom::Bands
            || (from == TreeLineFrom::Profile && !rises_above())
        {
            return Ok(None);
        }
        let cell_m = surfaces.cell_m;
        let decided = osm_decided_classes(
            project,
            sources.osm,
            sources.osm_ground,
            surfaces.size,
            cell_m,
        )?;
        let drawn: Vec<u8> = decided
            .par_iter()
            .enumerate()
            .map(|(i, class)| {
                let rock = if *class == Some(SurfaceClass::Rock) {
                    ROCK
                } else {
                    0
                };
                let scrub = if surfaces.class_of(i) == Some(SurfaceClass::Scrub) {
                    SCRUB
                } else {
                    0
                };
                rock | scrub
            })
            .collect();
        drop(decided);
        let side = usize::try_from(surfaces.size).unwrap_or(0);
        let h = horizontal(&project.scale);
        let near_line: usize = drawn
            .par_chunks(side.max(1))
            .enumerate()
            .map(|(row, cells)| {
                cells
                    .iter()
                    .enumerate()
                    .filter(|&(col, &flags)| {
                        flags & SCRUB != 0 && {
                            let at = ((as_f64(col) + 0.5) * cell_m, (as_f64(row) + 0.5) * cell_m);
                            let height = real_height_m(hm, project.scale.height, at);
                            (height - line_m).abs() <= BELT_SCRUB_NEAR_M
                        }
                    })
                    .count()
            })
            .sum();
        let real_cell = cell_m / h;
        Ok(Some(MountainGround {
            line_m,
            from,
            belt_top_m,
            side,
            cell_m,
            scrub_at_line: as_f64(near_line) * real_cell * real_cell >= STEP_MIN_M2,
            drawn,
            above_mean: above_mean(hm, AROUND_REAL_M * h, scale_v),
        }))
    }

    /// The tree line (real metres).
    pub(super) fn line_m(&self) -> f64 {
        self.line_m
    }

    /// Where the tree line comes from.
    pub(super) fn line_from(&self) -> TreeLineFrom {
        self.from
    }

    /// Whether the map draws the belt: at least 5 ha real of scrub within 300 m of the height of the tree line.
    #[must_use]
    pub fn has_drawn_belt(&self) -> bool {
        self.scrub_at_line
    }

    /// The part of the belt's height at an effective height: 0 at the tree line and below, 1 at the top and above.
    pub(super) fn belt_part(&self, effective_m: f64) -> f64 {
        let part = (effective_m - self.line_m) / (self.belt_top_m - self.line_m);
        if part.is_nan() {
            0.0
        } else {
            part.clamp(0.0, 1.0)
        }
    }

    fn flags(&self, at: (f64, f64)) -> u8 {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return 0;
        }
        let cell = |v: f64| super::measured::cell_of(v, self.cell_m, self.side);
        self.drawn
            .get(cell(at.1) * self.side + cell(at.0))
            .copied()
            .unwrap_or(0)
    }

    /// Whether scrub is drawn at `at`.
    #[must_use]
    pub fn is_scrub(&self, at: (f64, f64)) -> bool {
        self.flags(at) & SCRUB != 0
    }

    /// Whether OpenStreetMap draws bare rock or scree at `at`.
    #[must_use]
    pub fn is_rock(&self, at: (f64, f64)) -> bool {
        self.flags(at) & ROCK != 0
    }

    /// Whether the scrub drawn at `at` is mountain pine at this effective height: from 400 m below the tree line up, and
    /// with a chance that falls to nothing 100 m lower, by the roll of the place.
    pub(super) fn scrub_is_pine(&self, seed: u64, at: (f64, f64), effective_m: f64) -> bool {
        let part = (effective_m - (self.line_m - PINE_SCRUB_UNDER_LINE_M)) / PINE_SCRUB_MIX_M;
        self.is_scrub(at) && place_roll(seed, "pine_scrub", at) < part
    }

    /// Whether all drawn scrub is mountain pine from this effective height up ([`Self::scrub_is_pine`]).
    pub(super) fn all_scrub_is_pine_from(&self, effective_m: f64) -> bool {
        effective_m >= self.line_m - PINE_SCRUB_UNDER_LINE_M + PINE_SCRUB_MIX_M
    }

    /// Whether some scrub in the box from `low` to `high` is drawn.
    pub(super) fn scrub_within(&self, low: (f64, f64), high: (f64, f64)) -> bool {
        let cell = |v: f64| super::measured::cell_of(v, self.cell_m, self.side);
        (cell(low.1)..=cell(high.1)).any(|row| {
            let first = row * self.side;
            self.drawn
                .get(first + cell(low.0)..=first + cell(high.0))
                .is_some_and(|cells| cells.iter().any(|flags| flags & SCRUB != 0))
        })
    }

    /// The share of the forest's ground that mountain pine has at an effective height.
    pub(super) fn gap_share(&self, effective_m: f64) -> f64 {
        let part = (effective_m - (self.line_m - PINE_GAPS_UNDER_LINE_M)) / PINE_GAPS_UNDER_LINE_M;
        if part.is_nan() {
            0.0
        } else {
            PINE_GAPS_AT_LINE * part.clamp(0.0, 1.0)
        }
    }

    /// Whether `at` lies on a crest: more than 10 m real above the mean of its surroundings.
    #[must_use]
    pub fn is_crest(&self, at: (f64, f64)) -> bool {
        f64::from(self.above_mean.sample(at.0, at.1).height) > CREST_REAL_M
    }

    /// Whether `at` lies in a hollow: below the mean of its surroundings.
    #[must_use]
    pub fn is_hollow(&self, at: (f64, f64)) -> bool {
        self.above_mean.sample(at.0, at.1).height < 0.0
    }

    /// Whether `at` is drawn rock or scree so high that no tree stands on it: from 300 m real below the tree line up.
    pub(super) fn is_treeless(&self, project: &Project, hm: &Heightmap, at: (f64, f64)) -> bool {
        self.is_rock(at)
            && real_height_m(hm, project.scale.height, at)
                >= self.line_m - TREELESS_ROCK_UNDER_LINE_M
    }
}

fn height_scale(project: &Project) -> f64 {
    if project.scale.height > 0.0 {
        project.scale.height
    } else {
        1.0
    }
}

fn as_f64(v: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "cell counts are far below 2^53")]
    let f = v as f64;
    f
}

/// How far every vertex of `hm` lies above the mean of the vertices within `reach_m` map metres to every side, in real
/// metres, from the sums over the rectangles that begin at the south-west corner. A height that is no number counts as 0.
fn above_mean(hm: &Heightmap, reach_m: f64, height_scale: f64) -> Heightmap {
    let side = usize::try_from(hm.size).unwrap_or(0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1 and the side of the map"
    )]
    let reach = (reach_m / f64::from(hm.cell_m))
        .round()
        .clamp(1.0, as_f64(side.max(1))) as usize;
    let mut sums: Vec<Vec<f64>> = Vec::with_capacity(side + 1);
    sums.push(vec![0.0; side + 1]);
    for row in hm.h.chunks(side.max(1)) {
        let mut line = 0.0;
        let under = sums.last().map_or(&[][..], Vec::as_slice);
        let sum = std::iter::once(0.0)
            .chain(row.iter().zip(under.iter().skip(1)).map(|(&h, below)| {
                line += if h.is_finite() { f64::from(h) } else { 0.0 };
                line + below
            }))
            .collect();
        sums.push(sum);
    }
    let around = |i: usize| (i.saturating_sub(reach), (i + reach + 1).min(side));
    let h =
        hm.h.par_chunks(side.max(1))
            .enumerate()
            .flat_map_iter(|(row, heights)| {
                let (south, north) = around(row);
                let sums = &sums;
                heights.iter().enumerate().map(move |(col, &height)| {
                    let (west, east) = around(col);
                    let sum = |r: usize, c: usize| {
                        sums.get(r)
                            .and_then(|line| line.get(c))
                            .copied()
                            .unwrap_or(0.0)
                    };
                    let total =
                        sum(north, east) - sum(south, east) - sum(north, west) + sum(south, west);
                    let mean = total / as_f64((north - south) * (east - west));
                    #[expect(clippy::cast_possible_truncation, reason = "a difference of heights")]
                    let above = ((f64::from(height) - mean) / height_scale) as f32;
                    above
                })
            })
            .collect();
    Heightmap {
        size: hm.size,
        cell_m: hm.cell_m,
        h,
    }
}
