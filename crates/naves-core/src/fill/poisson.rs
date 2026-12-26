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

/// `v` as a whole number, 0 for a negative one and for NaN. (By way of an `u32`: the processor has no conversion to an
/// `u64`, and this is in the innermost loop.)
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the cast saturates, and the caller bounds the result"
)]
fn whole(v: f64) -> usize {
    usize::try_from(v as u32).unwrap_or(usize::MAX)
}

/// How many empty cells lie around the grid, so that a look at the cells around a point needs no test for its border.
const MARGIN: usize = 2;
/// The side of the square of cells around a point's own that can hold a point that is too near.
const NEAR_SIDE: usize = 2 * MARGIN + 1;
/// What an empty cell holds: a point that is near to none.
const EMPTY: (f64, f64) = (f64::INFINITY, f64::INFINITY);

/// The stored points by cell. A cell is `spacing / sqrt(2)` wide, so that it holds one point at most.
struct Grid {
    n: usize,
    cell: f64,
    /// The cells of a row with those of the margin.
    width: usize,
    slots: Vec<(f64, f64)>,
}

impl Grid {
    fn new(n: usize, cell: f64) -> Self {
        let width = n + 2 * MARGIN;
        Grid {
            n,
            cell,
            width,
            slots: vec![EMPTY; width * width],
        }
    }

    fn index(&self, v: f64) -> usize {
        whole(v / self.cell).min(self.n - 1)
    }

    /// No stored point is nearer than `r` to `p`.
    fn is_free(&self, p: (f64, f64), r: f64) -> bool {
        let (cx, cy) = (self.index(p.0), self.index(p.1));
        // (with the margin, the first near cell of a row has the column that the point's own has without it)
        let row = |dy: usize| -> &[(f64, f64); NEAR_SIDE] {
            self.slots
                .get((cy + dy).wrapping_mul(self.width).wrapping_add(cx)..)
                .and_then(<[(f64, f64)]>::first_chunk)
                .unwrap_or(&[EMPTY; NEAR_SIDE])
        };
        let near = |q: &(f64, f64)| {
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            dx * dx + dy * dy < r * r
        };
        // A point that is too near is mostly found in the 3 x 3 cells in the middle, but in any of them: they are
        // looked at together, without a branch for each.
        let inner = |[_, a, b, c, _]: &[(f64, f64); NEAR_SIDE]| near(a) | near(b) | near(c);
        if inner(row(2)) | inner(row(1)) | inner(row(3)) {
            return false;
        }
        let sides = |[a, _, _, _, b]: &[(f64, f64); NEAR_SIDE]| near(a) | near(b);
        !(sides(row(1)) | sides(row(2)) | sides(row(3))) && !row(0).iter().chain(row(4)).any(near)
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
    let mut grid = Grid::new(n, cell);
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
            if p.0 >= 0.0 && p.0 < size && p.1 >= 0.0 && p.1 < size && grid.is_free(p, spacing) {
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
    let slot = (grid.index(p.1) + MARGIN) * grid.width + grid.index(p.0) + MARGIN;
    if let Some(entry) = grid.slots.get_mut(slot) {
        *entry = p;
        active.push(points.len());
        points.push(p);
    }
}

#[cfg(test)]
mod tests {
    use rand_core::Rng;

    use super::super::rng::rng_for;
    use super::{ATTEMPTS, index_of, sample_square, unit};

    /// Bridson's sampler without a grid: a candidate is compared with every point.
    fn plain_sampler(rng: &mut super::FillRng, size: f64, spacing: f64) -> Vec<(f64, f64)> {
        let mut points = vec![(unit(rng) * size, unit(rng) * size)];
        let mut active = vec![0];
        while !active.is_empty() {
            let count = f64::from(u32::try_from(active.len()).unwrap());
            let at = index_of(unit(rng) * count, active.len());
            let origin = points[active[at]];
            let found = (0..ATTEMPTS).find_map(|_| {
                let dx = (unit(rng) * 4.0 - 2.0) * spacing;
                let dy = (unit(rng) * 4.0 - 2.0) * spacing;
                let d2 = dx * dx + dy * dy;
                let p = (origin.0 + dx, origin.1 + dy);
                let fits = d2 >= spacing * spacing
                    && d2 <= 4.0 * spacing * spacing
                    && (0.0..size).contains(&p.0)
                    && (0.0..size).contains(&p.1)
                    && points.iter().all(|q| {
                        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
                        dx * dx + dy * dy >= spacing * spacing
                    });
                fits.then_some(p)
            });
            if let Some(p) = found {
                active.push(points.len());
                points.push(p);
            } else {
                active.swap_remove(at);
            }
        }
        points
    }

    #[test]
    fn the_grid_finds_what_a_look_at_every_point_finds() {
        for spacing in [0.5, 0.77, 1.2, 2.5, 3.0, 11.0, 39.9, 41.0, 100.0] {
            // (few points for the narrow spacings: the plain sampler compares all with all)
            let size = f64::min(40.0, spacing * 25.0);
            for tile in 0..6 {
                let (mut a, mut b) = (
                    rng_for(7, &["test"], (tile, 3)),
                    rng_for(7, &["test"], (tile, 3)),
                );
                let points = sample_square(&mut a, size, spacing);
                assert_eq!(points, plain_sampler(&mut b, size, spacing), "{spacing} m");
                // and the stream of the numbers is at the same place
                assert_eq!(a.next_u64(), b.next_u64(), "{spacing} m");
            }
        }
    }
}
