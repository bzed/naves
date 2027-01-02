// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the tree line of a map lies (mountain forest design 1): the height of the highest wood, found in steps of
//! real height, from measured tree cover ([`super::measured::tree_limit_m`]) or from the drawn forest
//! ([`drawn_tree_line_m`]).

use std::collections::BTreeMap;

use rayon::prelude::*;
use serde::Serialize;

use super::bands::{horizontal, project_bands, real_height_m, tree_line_m};
use super::forest::Forest;
use super::measured::ratio;
use crate::heightmap::Heightmap;
use crate::project::Project;

/// The height of a step of the search for the highest wood (real metres).
const STEP_REAL_M: f64 = 50.0;
/// A step counts with at least this much ground (real square metres: 5 ha).
pub const STEP_MIN_M2: f64 = 50_000.0;
/// A step has wood with it on at least this share of its ground.
const WOOD_GROUND: f64 = 0.10;
/// The highest wood lies at most this far below the tree line of the profile (real metres).
const LINE_UNDER_PROFILE_M: f64 = 400.0;

/// What the tree line of a map was taken from: the first of these that gives one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeLineFrom {
    /// `[[vegetation.band]]` of the project.
    Bands,
    /// The highest trees of the tree cover files.
    TreeCover,
    /// The highest wood of OpenStreetMap and the land cover.
    DrawnWood,
    /// The height of the profile.
    Profile,
}

/// The drawn wood is looked at once in every square of this side (map metres).
const LOOK_EVERY_M: f64 = 4.0;

/// The cells of a height step: all that count, and those of them with wood.
type Steps = BTreeMap<i64, (u64, u64)>;

/// The height of the highest wood in real metres, on a grid of the map with `side` cells of `cell_m` map metres a
/// side: of the steps of 50 m of real height that hold at least 5 ha real, the top of the highest with wood on at
/// least 10 % of its ground. `wood(col, row)` says whether a cell has wood, `None` for one that does not count: it
/// adds nothing to the 10 %, to the 5 ha or to the steps above.
///
/// `None` where there is no real tree line: fewer than two such steps above it, a line more than 400 m below that of
/// the profile, or `[[vegetation.band]]` in the project.
pub(super) fn highest_wood_m(
    project: &Project,
    hm: &Heightmap,
    (side, cell_m): (u32, f64),
    wood: impl Fn(u32, u32) -> Option<bool> + Sync,
) -> Option<f64> {
    if !project.vegetation.bands.is_empty() {
        return None;
    }
    let profile_line = tree_line_m(&project_bands(project))?;
    let add = |mut all: Steps, more: Steps| {
        for (step, (ground, wood)) in more {
            let total = all.entry(step).or_default();
            total.0 += ground;
            total.1 += wood;
        }
        all
    };
    let steps = (0..side)
        .into_par_iter()
        .map(|row| {
            let mut steps = Steps::new();
            for col in 0..side {
                let Some(has_wood) = wood(col, row) else {
                    continue;
                };
                let at = (
                    (f64::from(col) + 0.5) * cell_m,
                    (f64::from(row) + 0.5) * cell_m,
                );
                let height = real_height_m(hm, project.scale.height, at);
                if !height.is_finite() {
                    continue;
                }
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "clamped to a range far beyond any height"
                )]
                let step = (height / STEP_REAL_M).floor().clamp(-1.0e6, 1.0e6) as i64;
                let (ground, wooded) = steps.entry(step).or_default();
                *ground += 1;
                *wooded += u64::from(has_wood);
            }
            steps
        })
        .reduce(Steps::new, add);
    let real_cell = cell_m / horizontal(&project.scale);
    #[expect(clippy::cast_precision_loss, reason = "cell counts are far below 2^53")]
    let large: Vec<(i64, u64, u64)> = steps
        .into_iter()
        .filter(|&(_, (ground, _))| ground as f64 * real_cell * real_cell >= STEP_MIN_M2)
        .map(|(step, (ground, wood))| (step, ground, wood))
        .collect();
    let found = large
        .iter()
        .rposition(|&(_, ground, wood)| ratio(wood, ground) >= WOOD_GROUND);
    found
        .filter(|&i| large.len() - i > 2)
        .and_then(|i| large.get(i))
        .map(|&(step, _, _)| {
            #[expect(clippy::cast_precision_loss, reason = "at most a million steps")]
            let top = (step + 1) as f64 * STEP_REAL_M;
            top
        })
        .filter(|&top| top >= profile_line - LINE_UNDER_PROFILE_M)
}

/// The tree line that the map itself draws (mountain forest design 1), in real metres: the highest wood of the
/// forest outline, by the same search as the highest measured trees. Ground that OpenStreetMap draws as scrub, rock or
/// any other open land is never part of the outline, whatever the land cover says there.
///
/// `None` where no tree line can be seen: fewer than two steps of 50 m with 5 ha real each above the wood, a line
/// more than 400 m below that of the profile, or `[[vegetation.band]]` in the project.
#[must_use]
pub fn drawn_tree_line_m(project: &Project, hm: &Heightmap, forest: &Forest) -> Option<f64> {
    let side = u32::try_from(forest.size()).unwrap_or(u32::MAX);
    // one cell of every square of about 4 m is enough for steps of 5 ha
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1 to 64"
    )]
    let every = (LOOK_EVERY_M / forest.cell_m()).floor().clamp(1.0, 64.0) as u32;
    let squares = (side / every, forest.cell_m() * f64::from(every));
    highest_wood_m(project, hm, squares, |col, row| {
        let middle = |square: u32| square * every + every / 2;
        Some(forest.is_forest_cell(middle(col), middle(row)))
    })
}
