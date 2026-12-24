// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bridson's Poisson-disc sampling in a square.
//!
//! Written here because no crate passed the review (Task 1: `fast_poisson` brings a second `rand` stack and
//! `kiddo` and fills whole boxes only; `poisson-diskus` is unmaintained and iterates a `HashSet`). The
//! sampler uses only basic IEEE arithmetic (no `sin`, `cos` or `exp`), so that the points are the same on every
//! platform.

use rand_core::Rng;

use super::rng::FillRng;

/// Candidates tried around an active point before it is retired (Bridson's `k`).
const ATTEMPTS: u32 = 30;
/// The smallest spacing that is sampled; a smaller one would need an absurd grid.
pub const MIN_SPACING_M: f64 = 0.5;

/// The next number of the stream in `0..1`.
#[must_use]
pub fn unit(rng: &mut FillRng) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "53 bits are kept, which a f64 holds exactly"
    )]
    let bits = (rng.next_u64() >> 11) as f64;
    bits * (1.0 / 9_007_199_254_740_992.0)
}

/// `v` as an index below `n` (negative and non-finite values give 0).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to 0..n, and the cast saturates"
)]
fn index_of(v: f64, n: usize) -> usize {
    if v.is_finite() && v > 0.0 {
        (v as usize).min(n.saturating_sub(1))
    } else {
        0
    }
}

/// The cells around a point's own (0 is two cells before it, 2 the point's), the nearest first: a stored point that is
/// too near is mostly found in the first few. The order does not change what [`Grid::is_free`] answers.
const NEAR_CELLS: [(usize, usize); 25] = [
    (2, 2),
    (1, 2),
    (2, 1),
    (2, 3),
    (3, 2),
    (1, 1),
    (1, 3),
    (3, 1),
    (3, 3),
    (0, 2),
    (2, 0),
    (2, 4),
    (4, 2),
    (0, 1),
    (0, 3),
    (1, 0),
    (1, 4),
    (3, 0),
    (3, 4),
    (4, 1),
    (4, 3),
    (0, 0),
    (0, 4),
    (4, 0),
    (4, 4),
];

struct Grid {
    n: usize,
    cell: f64,
    slots: Vec<u32>,
}

impl Grid {
    fn index(&self, v: f64) -> usize {
        index_of(v / self.cell, self.n)
    }

    /// No stored point is nearer than `r` to `p`.
    fn is_free(&self, points: &[(f64, f64)], p: (f64, f64), r: f64) -> bool {
        let (cx, cy) = (self.index(p.0), self.index(p.1));
        for (dx, dy) in NEAR_CELLS {
            // below 2 the cell lies before the grid, from n + 2 on behind it
            let (Some(x), Some(y)) = ((cx + dx).checked_sub(2), (cy + dy).checked_sub(2)) else {
                continue;
            };
            if x >= self.n || y >= self.n {
                continue;
            }
            let Some(&slot) = self.slots.get(y * self.n + x) else {
                continue;
            };
            if slot == u32::MAX {
                continue;
            }
            let near = usize::try_from(slot)
                .ok()
                .and_then(|i| points.get(i))
                .is_some_and(|q| {
                    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
                    dx * dx + dy * dy < r * r
                });
            if near {
                return false;
            }
        }
        true
    }
}

/// Points in `[0, size) x [0, size)`, none nearer than `spacing` to another, in the order they were drawn.
///
/// Empty for a `spacing` below [`MIN_SPACING_M`] or a `size` that is not positive.
#[must_use]
pub fn sample_square(rng: &mut FillRng, size: f64, spacing: f64) -> Vec<(f64, f64)> {
    if !(spacing >= MIN_SPACING_M && spacing.is_finite() && size > 0.0 && size.is_finite()) {
        return Vec::new();
    }
    let cell = spacing / std::f64::consts::SQRT_2;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "size / cell is positive and small (a tile of at most a few thousand cells)"
    )]
    let n = ((size / cell).ceil() as usize).clamp(1, 8192);
    let mut grid = Grid {
        n,
        cell,
        slots: vec![u32::MAX; n * n],
    };
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    let first = (unit(rng) * size, unit(rng) * size);
    place(&mut grid, &mut points, &mut active, first);
    while !active.is_empty() {
        let at = index_of(
            unit(rng) * f64::from(u32::try_from(active.len()).unwrap_or(u32::MAX)),
            active.len(),
        );
        let Some(&source) = active.get(at) else { break };
        let Some(&origin) = points.get(source) else {
            active.swap_remove(at);
            continue;
        };
        let mut found = None;
        for _ in 0..ATTEMPTS {
            // A point of the annulus between `spacing` and `2 * spacing`, by rejection from the square.
            let dx = (unit(rng) * 4.0 - 2.0) * spacing;
            let dy = (unit(rng) * 4.0 - 2.0) * spacing;
            let d2 = dx * dx + dy * dy;
            if d2 < spacing * spacing || d2 > 4.0 * spacing * spacing {
                continue;
            }
            let p = (origin.0 + dx, origin.1 + dy);
            if p.0 >= 0.0
                && p.0 < size
                && p.1 >= 0.0
                && p.1 < size
                && grid.is_free(&points, p, spacing)
            {
                found = Some(p);
                break;
            }
        }
        match found {
            Some(p) => place(&mut grid, &mut points, &mut active, p),
            None => {
                active.swap_remove(at);
            }
        }
    }
    points
}

fn place(grid: &mut Grid, points: &mut Vec<(f64, f64)>, active: &mut Vec<usize>, p: (f64, f64)) {
    let slot = grid.index(p.1) * grid.n + grid.index(p.0);
    if let (Some(entry), Ok(id)) = (grid.slots.get_mut(slot), u32::try_from(points.len())) {
        *entry = id;
        active.push(points.len());
        points.push(p);
    }
}
