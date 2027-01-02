// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rock on cliffs (mountain forest design 4): ground too steep for soil to stay is rock, whatever grows beside it.

use rayon::prelude::*;

use super::bands::value_noise;
use super::measured::cell_of;
use crate::heightmap::Heightmap;
use crate::surface::{SurfaceClass, SurfaceGrid};

/// The gentlest slope that can be a cliff (degrees) ...
pub const CLIFF_FROM_DEG: f64 = 40.0;
/// ... and the one from which all ground is: between the two a seeded noise sets the limit of a place.
pub const CLIFF_ALWAYS_DEG: f64 = 50.0;
/// The wavelength of that noise (map metres).
const LIMIT_WAVE_M: f64 = 30.0;
/// The lattice of that noise.
const LIMIT_LATTICE: u32 = 42;
/// The slope of a place is that between the points this far to either side (map metres).
const REACH_M: f64 = 6.0;

/// Whether ground of `class` turns to rock on a cliff.
fn is_soil(class: SurfaceClass) -> bool {
    matches!(
        class,
        SurfaceClass::Grass
            | SurfaceClass::Meadow
            | SurfaceClass::Scrub
            | SurfaceClass::ForestConifer
            | SurfaceClass::ForestDeciduous
    )
}

/// The slope at `at` over 12 m of the map, in degrees.
fn slope_deg(hm: &Heightmap, at: (f64, f64)) -> f64 {
    let height = |dx: f64, dy: f64| f64::from(hm.sample(at.0 + dx, at.1 + dy).height);
    let x = height(REACH_M, 0.0) - height(-REACH_M, 0.0);
    let y = height(0.0, REACH_M) - height(0.0, -REACH_M);
    (x.hypot(y) / (2.0 * REACH_M)).atan().to_degrees()
}

/// Per cell of the heightmap (row by row, south first) whether a place in it can have a slope of more than
/// [`CLIFF_FROM_DEG`] over 12 m: the heights between two points rise no faster than the steepest edge between two
/// vertices beside them.
fn may_be_steep(hm: &Heightmap) -> Vec<bool> {
    let side = usize::try_from(hm.size).unwrap_or(0);
    let cell = f64::from(hm.cell_m);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1 and the side of the map"
    )]
    let reach = (REACH_M / cell)
        .ceil()
        .clamp(1.0, f64::from(hm.size.max(1))) as usize;
    // (a little less than the limit, for the rounding)
    let steep = CLIFF_FROM_DEG.to_radians().tan() * cell * 0.999;
    let height = |col: usize, row: usize| {
        hm.h.get(row.min(side - 1) * side + col.min(side - 1))
            .copied()
            .map_or(f64::NAN, f64::from)
    };
    (0..side * side)
        .into_par_iter()
        .map(|i| {
            let (col, row) = (i % side, i / side);
            let (mut east, mut north) = (0.0_f64, 0.0_f64);
            for r in row.saturating_sub(reach)..=row + reach + 1 {
                for c in col.saturating_sub(reach)..=col + reach + 1 {
                    let here = height(c, r);
                    east = east.max((height(c + 1, r) - here).abs());
                    north = north.max((height(c, r + 1) - here).abs());
                }
            }
            east.hypot(north) >= steep
        })
        .collect()
}

/// Turns every cell of grass, meadow, scrub and forest floor to rock where the slope over 12 m of the map is above a
/// limit that wanders between 40 and 50 degrees with a noise of 30 m. Cells that the user painted stay. Gives back how
/// many cells changed.
pub fn paint_cliffs(surfaces: &mut SurfaceGrid, hm: &Heightmap, seed: u64) -> usize {
    let (size, cell) = (surfaces.size, surfaces.cell_m);
    let ground = &*surfaces;
    let steep = may_be_steep(hm);
    let across = usize::try_from(hm.size).unwrap_or(0);
    let may_be_steep = |at: (f64, f64)| {
        let index = |v: f64| cell_of(v, f64::from(hm.cell_m), across);
        let cell = index(at.1) * across + index(at.0);
        steep.get(cell).copied().unwrap_or(false)
    };
    let may_be_steep = &may_be_steep;
    let cliffs: Vec<usize> = (0..size)
        .into_par_iter()
        .flat_map_iter(|row| {
            (0..size).filter_map(move |col| {
                let index = ground.cell_index(col, row)?;
                if !is_soil(ground.class_of(index)?) || ground.is_edited(index) {
                    return None;
                }
                let at = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
                if !may_be_steep(at) {
                    return None;
                }
                let slope = slope_deg(hm, at);
                let limit = || {
                    CLIFF_FROM_DEG
                        + (CLIFF_ALWAYS_DEG - CLIFF_FROM_DEG)
                            * value_noise(seed, LIMIT_LATTICE, at, LIMIT_WAVE_M)
                };
                (slope > CLIFF_FROM_DEG && slope > limit()).then_some(index)
            })
        })
        .collect();
    for &index in &cliffs {
        surfaces.set_class(index, SurfaceClass::Rock);
    }
    cliffs.len()
}
