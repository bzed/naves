// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Earthwork: how far the build moved the terrain from the DEM heightmap (design 9.2 rule 6, 9.4), and the ground
//! that turns to rock or grass where it moved enough.

use crate::heightmap::Heightmap;
use crate::surface::{ROCK_SLOPE_DEG, SurfaceClass, SurfaceGrid};

/// From this height difference (map metres) only young growth may stand; the choice of models is the fill's.
pub const YOUNG_ONLY_FROM_M: f64 = 1.0;
/// From this height difference (map metres) the ground is rock or grass.
pub const GROUND_FROM_M: f64 = 0.5;

/// A tolerance that keeps a cell edge that lies exactly on a vertex from reaching the next cell.
const EDGE_EPS_M: f64 = 1e-6;

/// `|shaped - base|` at every vertex of the terrain grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Earthwork {
    size: u32,
    cell_m: f64,
    moved: Vec<f32>,
}

impl Earthwork {
    /// The difference between the heightmap as built (`shaped`) and the one of the DEM (`base`). A difference that
    /// is not finite (bad input) counts as 0. Maps that differ in size or are not `size * size` long give an
    /// earthwork that moved nothing anywhere.
    #[must_use]
    pub fn new(base: &Heightmap, shaped: &Heightmap) -> Earthwork {
        let count = usize::try_from(base.size)
            .ok()
            .and_then(|n| n.checked_mul(n));
        let same = base.size == shaped.size
            && base.cell_m.total_cmp(&shaped.cell_m).is_eq()
            && count == Some(base.h.len())
            && count == Some(shaped.h.len())
            && base.cell_m.is_finite()
            && base.cell_m > 0.0;
        if !same {
            return Earthwork {
                size: 0,
                cell_m: 1.0,
                moved: Vec::new(),
            };
        }
        let moved = base
            .h
            .iter()
            .zip(&shaped.h)
            .map(|(b, s)| {
                let d = (s - b).abs();
                if d.is_finite() { d } else { 0.0 }
            })
            .collect();
        Earthwork {
            size: base.size,
            cell_m: f64::from(base.cell_m),
            moved,
        }
    }

    /// How far the terrain moved at `at` (map metres): the largest difference at the four vertices of the terrain
    /// cell that `at` lies in (outside the map: the nearest cell). 0 for a position that is not finite.
    #[must_use]
    pub fn moved_m(&self, at: (f64, f64)) -> f64 {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return 0.0;
        }
        self.max_over(at.0, at.1, at.0, at.1)
    }

    /// The largest difference at the vertices of every terrain cell that the box `x0..x1`, `y0..y1` covers.
    fn max_over(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
        let n = self.size;
        if n == 0 {
            return 0.0;
        }
        let last = n - 1;
        // vertices (floor, ceil) of the cells; a point on a vertex takes the cell above it, so it reads two columns
        let range = |lo: f64, hi: f64| {
            let (lo, hi) = (lo / self.cell_m, hi / self.cell_m);
            let first = vertex_of(lo.floor(), last);
            let end = if hi > lo {
                vertex_of(hi.ceil(), last)
            } else {
                vertex_of(lo.floor() + 1.0, last)
            };
            (first, end.max(first))
        };
        let (c0, c1) = range(x0, x1);
        let (r0, r1) = range(y0, y1);
        let mut best = 0.0_f32;
        for row in r0..=r1 {
            for col in c0..=c1 {
                let value = usize::try_from(u64::from(row) * u64::from(n) + u64::from(col))
                    .ok()
                    .and_then(|i| self.moved.get(i))
                    .copied()
                    .unwrap_or(0.0);
                best = best.max(value);
            }
        }
        f64::from(best)
    }
}

/// A grid coordinate in `0..=last` from a whole `v` (NaN and below 0 give 0).
fn vertex_of(v: f64, last: u32) -> u32 {
    if !(v.is_finite() && v > 0.0) {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "v is finite and positive and clamped to a u32 grid size"
    )]
    let i = v.min(f64::from(last)) as u32;
    i
}

/// Road and rail beds and channels keep their own ground (they are painted later).
fn keeps_its_ground(class: SurfaceClass) -> bool {
    matches!(class, SurfaceClass::Tarmac | SurfaceClass::WaterBed)
}

/// The classes that a flat cut or fill turns to grass: the open ground. Forests and the like stay as they are.
fn is_open_ground(class: SurfaceClass) -> bool {
    matches!(
        class,
        SurfaceClass::Grass
            | SurfaceClass::Meadow
            | SurfaceClass::Farmland
            | SurfaceClass::Orchard
            | SurfaceClass::Settlement
    )
}

/// Turns the ground that the build moved by [`GROUND_FROM_M`] or more to rock where the finished slope (of
/// `shaped`, at the cell's centre) is above 35 degrees, whatever the class (the forest floor too, but not tarmac
/// and water beds); where it is flatter, open ground (grass, meadow, farmland, orchard, settlement) turns to grass
/// and every other class stays. Cells that were edited by the user are not touched. A surface cell counts as
/// moved by the largest difference of the terrain cells it covers. Returns the number of cells whose class changed.
pub fn earthwork_ground(
    surfaces: &mut SurfaceGrid,
    earth: &Earthwork,
    shaped: &Heightmap,
) -> usize {
    let (size, cell) = (surfaces.size, surfaces.cell_m);
    let mut changed = 0;
    for row in 0..size {
        for col in 0..size {
            let Some(index) = surfaces.cell_index(col, row) else {
                continue;
            };
            let Some(class) = surfaces.class_of(index) else {
                continue;
            };
            if keeps_its_ground(class) || surfaces.is_edited(index) {
                continue;
            }
            let (x0, y0) = (f64::from(col) * cell, f64::from(row) * cell);
            let moved = earth.max_over(
                x0 + EDGE_EPS_M,
                y0 + EDGE_EPS_M,
                x0 + cell - EDGE_EPS_M,
                y0 + cell - EDGE_EPS_M,
            );
            if moved < GROUND_FROM_M {
                continue;
            }
            let slope = shaped.sample(x0 + cell / 2.0, y0 + cell / 2.0).slope_deg();
            let target = if slope > ROCK_SLOPE_DEG {
                SurfaceClass::Rock
            } else if is_open_ground(class) {
                SurfaceClass::Grass
            } else {
                continue;
            };
            if class != target {
                surfaces.set_class(index, target);
                changed += 1;
            }
        }
    }
    changed
}
