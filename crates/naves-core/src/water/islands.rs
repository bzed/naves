// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Thin land in a river. Where two lines of a river run side by side, or its bed has another height than the one beside it,
//! a ridge of one terrain vertex is left between two waters: a row of small islands with the plants of the bank. The ground is dug
//! there until it lies under the lower of the waters beside it; the water stays as it is. Nothing is dug where that
//! would bare the edge of a sheet.

use std::collections::BTreeSet;

use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::water::wet::{SEEN_M, Sheets, WaterSheet};

/// How far land stands over the water beside it at most to be taken for an island, in metres: more is a bank.
const ISLAND_OVER_M: f64 = 1.5;

/// How far under the water it is dug, in metres.
const ISLAND_UNDER_M: f64 = 0.3;

/// How often the ground is looked through: what is dug can leave its neighbour as thin land.
const PASSES: usize = 2;

/// How high the edge of a sheet may stand over the ground beside it, and over the water beside it, in metres. The sheets are
/// fitted to the ground as it is before: digging must not bare what is hidden.
const EDGE_OVER_M: f64 = 0.05;
const STEP_OVER_M: f64 = 0.1;

/// How much more of the edges may show for the ground that is dug, in metres summed over the places read.
const EDGES_MORE_M: f64 = 0.1;

/// How far apart the places are that are read around a vertex, in metres.
const READ_M: f64 = 1.0;

/// The four ways through a vertex, in columns and rows.
const WAYS: [(i64, i64); 4] = [(0, 1), (1, 0), (1, 1), (1, -1)];

/// Digs the thin land between the `rivers` on `ground`, but not where `held` (asked with the index of a vertex in
/// [`Heightmap::h`] and its place), and gives the places that were dug.
pub fn dig_islands(
    ground: &mut Heightmap,
    rivers: &[WaterSheet],
    held: &dyn Fn(usize, Pt) -> bool,
) -> Vec<Pt> {
    let water = Sheets::of(rivers);
    let cell = f64::from(ground.cell_m);
    let mut dug = Vec::new();
    for _ in 0..PASSES {
        let before = dug.len();
        for (col, row) in vertices(ground, rivers) {
            let p = place(col, row, cell);
            let Some(index) = index_of(ground, col, row) else {
                continue;
            };
            let Some(under) = thin_land(ground, &water, (col, row)).filter(|_| !held(index, p))
            else {
                continue;
            };
            let had = edges_shown(ground, &water, p);
            let Some(height) = ground.h.get_mut(index) else {
                continue;
            };
            #[expect(clippy::cast_possible_truncation, reason = "a height in metres")]
            let deeper = under as f32;
            let old = std::mem::replace(height, deeper);
            if edges_shown(ground, &water, p) > had + EDGES_MORE_M {
                if let Some(height) = ground.h.get_mut(index) {
                    *height = old;
                }
                continue;
            }
            dug.push(p);
        }
        if dug.len() == before {
            break;
        }
    }
    dug
}

#[expect(clippy::cast_precision_loss, reason = "a column of the map")]
fn place(col: i64, row: i64, cell: f64) -> Pt {
    (col as f64 * cell, row as f64 * cell)
}

fn index_of(ground: &Heightmap, col: i64, row: i64) -> Option<usize> {
    let size = i64::from(ground.size);
    let inside = (0..size).contains(&col) && (0..size).contains(&row);
    inside
        .then(|| usize::try_from(row * size + col).ok())
        .flatten()
}

/// The vertices in the boxes around `sheets`, row by row.
fn vertices(ground: &Heightmap, sheets: &[WaterSheet]) -> BTreeSet<(i64, i64)> {
    let cell = f64::from(ground.cell_m);
    let mut out = BTreeSet::new();
    for sheet in sheets {
        let reach = sheet.half_length_m.hypot(sheet.half_width_m) + cell;
        if !(reach.is_finite() && sheet.centre.0.is_finite() && sheet.centre.1.is_finite()) {
            continue;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a cast of a float saturates, and the columns are clamped to the map"
        )]
        let span = |middle: f64| {
            let to = |v: f64| (v / cell).clamp(0.0, f64::from(ground.size)) as i64;
            to(middle - reach)..=to(middle + reach)
        };
        for row in span(sheet.centre.1) {
            out.extend(span(sheet.centre.0).map(|col| (col, row)));
        }
    }
    out
}

/// The height to dig the vertex to, if it is dry, stands little over the water and has water on two opposite sides.
fn thin_land(ground: &Heightmap, water: &Sheets<'_>, (col, row): (i64, i64)) -> Option<f64> {
    let cell = f64::from(ground.cell_m);
    // the water that is seen at a vertex
    let seen = |col: i64, row: i64| {
        let (surface, _) = water.at(place(col, row, cell))?;
        let height = f64::from(*ground.h.get(index_of(ground, col, row)?)?);
        (surface > height + SEEN_M).then_some(surface)
    };
    let own = f64::from(*ground.h.get(index_of(ground, col, row)?)?);
    if seen(col, row).is_some() {
        return None;
    }
    // the lower water of each two opposite sides
    let sides: Vec<f64> = WAYS
        .iter()
        .filter_map(|(dc, dr)| Some(seen(col + dc, row + dr)?.min(seen(col - dc, row - dr)?)))
        .collect();
    let lower = sides.iter().copied().min_by(f64::total_cmp)?;
    let upper = sides.iter().copied().fold(lower, f64::max);
    let own_water = water.at(place(col, row, cell)).map(|(surface, _)| surface);
    let under = lower.min(own_water.unwrap_or(lower)) - ISLAND_UNDER_M;
    (own > under && own - upper <= ISLAND_OVER_M).then_some(under)
}

/// How much of the edges of the sheets around the vertex at `p` stands over the ground or the water beside them: the metres
/// over [`EDGE_OVER_M`] or [`STEP_OVER_M`] of all the places read, summed up.
fn edges_shown(ground: &Heightmap, water: &Sheets<'_>, p: Pt) -> f64 {
    let cell = f64::from(ground.cell_m);
    // what is seen at a place: the water, or the ground over it
    let look = |q: Pt| {
        let height = ground.sample_game(q.0, q.1);
        match water.at(q) {
            Some((surface, _)) if surface > height => (surface, true),
            _ => (height, false),
        }
    };
    let steps = (cell / READ_M).ceil().max(1.0);
    let step = cell / steps;
    #[expect(clippy::cast_possible_truncation, reason = "the few steps of a cell")]
    let count = steps as i32;
    let mut shown = 0.0_f64;
    for i in -count..=count {
        for k in -count..=count {
            let q = (p.0 + f64::from(i) * step, p.1 + f64::from(k) * step);
            let (here, wet) = look(q);
            if !wet {
                continue;
            }
            for (dx, dy) in [(step, 0.0), (-step, 0.0), (0.0, step), (0.0, -step)] {
                let (there, water_too) = look((q.0 + dx, q.1 + dy));
                let free = if water_too { STEP_OVER_M } else { EDGE_OVER_M };
                shown += (here - there - free).max(0.0);
            }
        }
    }
    shown
}
