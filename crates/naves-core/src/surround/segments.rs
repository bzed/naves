// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Segments in a grid of cells, to find those near a point or a segment.

use std::collections::{BTreeMap, BTreeSet};

use crate::power::lines::clip;

/// The side of a cell, in map metres.
const CELL_M: f64 = 64.0;
/// A segment is entered into every cell that reaches this near to it at least.
pub(super) const REACH_M: f64 = 16.0;
/// The step of the walk along a segment, and half the side of the box entered around each step.
const STEP_M: f64 = 2.0 * REACH_M;
/// The most steps of one walk: far more than any map has.
const MAX_STEPS: f64 = 1.0e6;

type Point = (f64, f64);

/// Segments by the cells they pass.
#[derive(Debug)]
pub(super) struct Segments {
    items: Vec<(Point, Point)>,
    cells: BTreeMap<(i64, i64), Vec<usize>>,
    /// The square that holds every entered cell's segments.
    low: f64,
    high: f64,
}

fn cell(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the cast saturates, and places on a map are small"
    )]
    let c = (v / CELL_M).floor() as i64;
    c
}

/// Calls `enter` for every cell within [`STEP_M`] of the steps along the segment: these cells hold every place within
/// [`REACH_M`] of the segment.
fn walk((from, to): (Point, Point), mut enter: impl FnMut((i64, i64))) {
    let steps = ((to.0 - from.0).hypot(to.1 - from.1) / STEP_M).ceil();
    if !(steps.is_finite() && from.0.is_finite() && from.1.is_finite()) {
        return;
    }
    let steps = steps.clamp(1.0, MAX_STEPS);
    let mut step = 0.0;
    while step <= steps {
        let share = step / steps;
        let at = (
            from.0 + share * (to.0 - from.0),
            from.1 + share * (to.1 - from.1),
        );
        for column in cell(at.0 - STEP_M)..=cell(at.0 + STEP_M) {
            for row in cell(at.1 - STEP_M)..=cell(at.1 + STEP_M) {
                enter((column, row));
            }
        }
        step += 1.0;
    }
}

impl Segments {
    pub(super) fn new(items: Vec<(Point, Point)>) -> Segments {
        let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
        let (mut low, mut high) = (0.0_f64, 0.0_f64);
        for (i, &(a, b)) in items.iter().enumerate() {
            walk((a, b), |c| {
                let list = cells.entry(c).or_default();
                if list.last() != Some(&i) {
                    list.push(i);
                }
            });
            low = low.min(a.0).min(a.1).min(b.0).min(b.1);
            high = high.max(a.0).max(a.1).max(b.0).max(b.1);
        }
        Segments {
            items,
            cells,
            low: low - STEP_M,
            high: high + STEP_M,
        }
    }

    pub(super) fn get(&self, i: usize) -> Option<(Point, Point)> {
        self.items.get(i).copied()
    }

    /// The segments that may come within [`REACH_M`] of `a`-`b` (all that do, among others), in their order.
    pub(super) fn near(&self, a: Point, b: Point) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        // only what lies among the segments is walked, however long the query is
        let Some((from, to)) = clip(a, b, self.low, self.high) else {
            return out;
        };
        let on = |t: f64| (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
        walk((on(from), on(to)), |c| {
            out.extend(self.cells.get(&c).into_iter().flatten().copied());
        });
        out
    }
}
