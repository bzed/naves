// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Soft edges between ground classes: how much of each class one pixel of the terrain mask is made of.
//!
//! [`class_mix`] answers that for a pixel while the mask is written ([`crate::layers`]); [`border_distance`] is the
//! map-wide pre-pass that lets most pixels answer with their own class without reading the grid around them.
//!
//! The band is as wide as the cell under the pixel says ([`SurfaceGrid::edge_of`], in steps of
//! [`EDGE_STEP_M`]): a cell of width 0 keeps its class everywhere, which is how a
//! path or a road bed stays hard while the grass beside it fades in.
//!
//! Every position here comes from the pixel's integer global mask coordinate, never from a tile-local index, so two
//! tiles that overlap agree on the band they draw (design 5.3).

use naves_core::surface::{EDGE_STEP_M, SurfaceClass, SurfaceGrid};

/// Share of the edge width the disc's centre wanders from the pixel, each way, before it is sampled: the band follows
/// a hashed noise field instead of the staircase of the cells.
pub const NOISE_SHARE: f64 = 0.25;

/// Points of the golden-angle spiral the disc is sampled at.
pub const SAMPLES: usize = 24;

/// Classes [`SurfaceClass::ALL`] holds, and the length of the weights of [`ClassMix::Mixed`].
const CLASSES: usize = SurfaceClass::ALL.len();

/// Mask pixels between two points of the noise lattice.
const NOISE_LATTICE_PX: i64 = 8;

/// A share below this does not survive a mask of 255 steps, so it is dropped.
const SHARE_FLOOR: f64 = 1.0 / 255.0;

/// The odd constants the global column and row are multiplied by before they are hashed into a dither threshold.
const DITHER_K1: u64 = 0xD6E8_FEB8_6659_FD93;
const DITHER_K2: u64 = 0xA5A3_5625_8C4B_6F25;

/// The two to the power of 53 that an `f64` holds exactly, to divide a hash by.
const TWO_POW_53: f64 = 9_007_199_254_740_992.0;

/// How much of a mask pixel is which ground class.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClassMix {
    /// The whole pixel is one class: what a hard cell, and every pixel away from a class border, gives.
    One(SurfaceClass),
    /// Shares of the classes in [`SurfaceClass::ALL`] order, adding up to 1; a share below 1/255 is 0.
    Mixed([f64; CLASSES]),
}

/// The Chebyshev distance of every cell of a [`SurfaceGrid`] to the nearest cell of another class, in cells.
///
/// Two chamfer passes over the grid, so it costs O(cells); [`class_mix`] needs it to answer most pixels with their own
/// class alone.
#[derive(Debug, Clone)]
pub struct BorderDistance {
    /// The distance to the nearest cell of another class, less one, in [`SurfaceGrid`]'s own row-major order: 0 for a
    /// cell that touches another class. One more than this is the answer, which saturates at 255.
    cells: Vec<u8>,
}

impl BorderDistance {
    /// The distance of the cell at `index` to the nearest cell of another class, in cells, saturating at 255; 255 for
    /// an index off the grid, which counts as far away.
    #[must_use]
    pub fn cells(&self, index: usize) -> u8 {
        self.cells
            .get(index)
            .map_or(u8::MAX, |distance| distance.saturating_add(1))
    }
}

/// The distance of every cell of `grid` to the nearest cell of another class: the pre-pass of the soft edges, one per
/// mask.
#[must_use]
pub fn border_distance(grid: &SurfaceGrid) -> BorderDistance {
    let side = usize::try_from(grid.size).unwrap_or(0);
    let count = side.checked_mul(side).unwrap_or(0);
    let mut cells = vec![u8::MAX; count];
    for row in 0..side {
        for col in 0..side {
            if is_frontier(grid, side, col, row) {
                let Some(distance) = row
                    .checked_mul(side)
                    .and_then(|at| at.checked_add(col))
                    .and_then(|index| cells.get_mut(index))
                else {
                    continue;
                };
                *distance = 0;
            }
        }
    }
    // A cell that touches another class is 0, and every distance is one more than a neighbour's: with unit weights
    // this is exact for the Chebyshev distance, and two passes reach every cell.
    for row in 0..side {
        for col in 0..side {
            relax(&mut cells, side, col, row, FORWARD);
        }
    }
    for row in (0..side).rev() {
        for col in (0..side).rev() {
            relax(&mut cells, side, col, row, BACKWARD);
        }
    }
    BorderDistance { cells }
}

/// The mix of the mask pixel (`gx`, `gy`) of a map `map_size_m` metres a side, where `px_m` is the side of a mask
/// pixel in metres: the column counts from the west and the row from the north, and both are negative in the
/// overlapping margin west and north of the map.
///
/// The pixel is sampled on a golden-angle spiral in a disc of half the edge width of the cell under it, whose centre
/// wanders with a hashed noise field, and the shares are the falloff-weighted class of every sample. A pixel whose
/// cell is hard, or whose disc cannot reach another class, is one class.
///
/// A pixel off the map is clamped to the grid; a grid without cells is grass.
#[must_use]
pub fn class_mix(
    grid: &SurfaceGrid,
    border: &BorderDistance,
    gx: i64,
    gy: i64,
    px_m: f64,
    map_size_m: f64,
) -> ClassMix {
    let x = pixel_centre(gx, px_m);
    let y = map_size_m - pixel_centre(gy, px_m);
    let (col, row) = grid.cell_at(x, y);
    let Some(index) = grid.cell_index(col, row) else {
        return ClassMix::One(SurfaceClass::Grass);
    };
    let own = grid.class_of(index).unwrap_or(SurfaceClass::Grass);
    let units = grid.edge_of(index);
    if units == 0 {
        return ClassMix::One(own);
    }
    let edge_m = f64::from(units) * EDGE_STEP_M;
    let reach = edge_m / 2.0 * (1.0 + 2.0 * NOISE_SHARE);
    // The disc can only leave the pixel's cell by `reach`, and the nearest cell of another class is at least
    // `(cells - 1) * cell_m` away: past this margin the pixel is its own class, without a single read.
    if f64::from(border.cells(index)) * grid.cell_m > reach + grid.cell_m {
        return ClassMix::One(own);
    }
    let [noise_x, noise_y] = noise(gx, gy);
    let centre = (
        x + noise_x * NOISE_SHARE * edge_m,
        y + noise_y * NOISE_SHARE * edge_m,
    );
    let radius = edge_m / 2.0;
    let mut weights = [0.0_f64; CLASSES];
    for &(dx, dy, weight) in &SPIRAL {
        let (sample_x, sample_y) = (centre.0 + radius * dx, centre.1 + radius * dy);
        if let Some(slot) = slot_of(grid.at(sample_x, sample_y))
            && let Some(total) = weights.get_mut(slot)
        {
            *total += weight;
        }
    }
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return ClassMix::One(own);
    }
    for weight in &mut weights {
        *weight /= total;
        if *weight < SHARE_FLOOR {
            *weight = 0.0;
        }
    }
    let kept: f64 = weights.iter().sum();
    if kept <= 0.0 {
        return ClassMix::One(own);
    }
    let (mut only, mut mixed) = (None, false);
    for (slot, weight) in weights.iter_mut().enumerate() {
        *weight /= kept;
        if *weight > 0.0 {
            if only.is_none() {
                only = SurfaceClass::ALL.get(slot).copied();
            } else {
                mixed = true;
            }
        }
    }
    match (only, mixed) {
        (Some(class), false) => ClassMix::One(class),
        (Some(_), true) => ClassMix::Mixed(weights),
        (None, _) => ClassMix::One(own),
    }
}

/// The neighbours a chamfer pass relaxes a cell from before it has seen the rest of the grid.
const FORWARD: [(isize, isize); 4] = [(0, -1), (-1, -1), (1, -1), (-1, 0)];

/// [`FORWARD`] for the pass that runs the other way.
const BACKWARD: [(isize, isize); 4] = [(0, 1), (-1, 1), (1, 1), (1, 0)];

/// The eight cells around a cell, for the frontier test.
const AROUND: [(isize, isize); 8] = [
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
];

/// Whether the cell (`col`, `row`) of a grid `side` cells a side touches a cell of another class.
fn is_frontier(grid: &SurfaceGrid, side: usize, col: usize, row: usize) -> bool {
    let Some(index) = row.checked_mul(side).and_then(|at| at.checked_add(col)) else {
        return false;
    };
    let Some(class) = grid.class_of(index) else {
        return false;
    };
    AROUND.iter().any(|&(dc, dr)| {
        neighbour_of(side, col, row, dc, dr)
            .and_then(|(col, row)| row.checked_mul(side).and_then(|at| at.checked_add(col)))
            .and_then(|index| grid.class_of(index))
            .is_some_and(|other| other != class)
    })
}

/// The cell `(dc, dr)` away from (`col`, `row`) on a grid `side` cells a side, or `None` off the grid.
fn neighbour_of(
    side: usize,
    col: usize,
    row: usize,
    dc: isize,
    dr: isize,
) -> Option<(usize, usize)> {
    let (col, row) = (col.checked_add_signed(dc)?, row.checked_add_signed(dr)?);
    (col < side && row < side).then_some((col, row))
}

/// Lowers the distance of the cell (`col`, `row`) to one more than the lowest of its `seen` neighbours.
fn relax(cells: &mut [u8], side: usize, col: usize, row: usize, seen: [(isize, isize); 4]) {
    let Some(index) = row.checked_mul(side).and_then(|at| at.checked_add(col)) else {
        return;
    };
    let Some(&current) = cells.get(index) else {
        return;
    };
    if current == 0 {
        return;
    }
    let mut best = current;
    for (dc, dr) in seen {
        if let Some((col, row)) = neighbour_of(side, col, row, dc, dr)
            && let Some(distance) = row
                .checked_mul(side)
                .and_then(|at| at.checked_add(col))
                .and_then(|index| cells.get(index))
        {
            best = best.min(distance.saturating_add(1));
        }
    }
    if let Some(distance) = cells.get_mut(index) {
        *distance = best;
    }
}

/// The position of `class` in [`SurfaceClass::ALL`], the index of its share.
fn slot_of(class: SurfaceClass) -> Option<usize> {
    SurfaceClass::ALL.iter().position(|known| *known == class)
}

/// The map position of the centre of the mask pixel `px` along its axis, in metres.
#[expect(
    clippy::cast_precision_loss,
    reason = "mask coordinates are far below 2^53, exact in f64"
)]
pub(crate) fn pixel_centre(px: i64, px_m: f64) -> f64 {
    (px as f64 + 0.5) * px_m
}

/// The sample points of the disc as offsets in a unit disc, and their weights: a golden-angle spiral (sample `k` at
/// radius `sqrt((k + 0.5) / SAMPLES)`, angle `k * 2.39996323`), weighted `(1 - radius)^2`. Written out, so the build
/// does not depend on the platform's `sin` and `cos`.
#[expect(
    clippy::unreadable_literal,
    reason = "computed values, copied as printed"
)]
const SPIRAL: [(f64, f64, f64); SAMPLES] = [
    (0.14433756729740643, 0.0, 0.7321581987385205),
    (-0.18434221956540298, 0.16887257351536025, 0.5625),
    (
        0.028216531496058017,
        -0.32151282092165256,
        0.45866944229876394,
    ),
    (0.23235142776899156, 0.3030612930531454, 0.38207071750736),
    (
        -0.42639344678427477,
        -0.07542299741740444,
        0.3214745962155614,
    ),
    (0.4039170961317631, -0.2569389929908474, 0.2717395589103286),
    (-0.13510236452534902, 0.5025740586550335, 0.230000333600267),
    (
        -0.2576548586992642,
        -0.4960987540688469,
        0.19446601125010513,
    ),
    (0.5590079836489037, 0.2041488204312083, 0.16392859524285833),
    (-0.5815546597378074, 0.2400573078882965, 0.13752759412154172),
    (0.280347775897476, -0.5990869090118216, 0.11462434446770468),
    (0.20716987221056832, 0.6604902048591814, 0.09472935618032083),
    (
        -0.6244124048928613,
        -0.3618597545310157,
        0.07745766035926889,
    ),
    (0.7325068307892009, -0.16103956919701767, 0.0625),
    (
        -0.44703751826330135,
        0.6358648629478241,
        0.04960349115186419,
    ),
    (
        -0.10327601437913218,
        -0.7969739005684531,
        0.038558206501174155,
    ),
    (0.6340134512425708, 0.5343472126281602, 0.029187604822300078),
    (
        -0.853183368780704,
        0.03528180696443799,
        0.021341539006733613,
    ),
    (
        0.6223317762696802,
        -0.6193032323332069,
        0.014891041191210175,
    ),
    (
        -0.0416364113486777,
        0.9004256822470157,
        0.009724362268005361,
    ),
    (
        -0.5921506763332565,
        -0.709594421613314,
        0.005743915598430484,
    ),
    (0.9380320591537684, 0.1262108922917292, 0.00286388473324213),
    (
        -0.7947926704672809,
        0.5529960316055518,
        0.0010083268962915552,
    ),
    (
        0.2171830777052983,
        -0.9654005269447086,
        0.00010965216034712749,
    ),
];

/// The offset of the disc's centre at the mask pixel (`gx`, `gy`), one per axis, in -1..=1: a hashed lattice of
/// [`NOISE_LATTICE_PX`] pixels that is interpolated, so the band wanders smoothly and neighbouring pixels agree.
fn noise(gx: i64, gy: i64) -> [f64; 2] {
    let (lattice_x, frac_x) = lattice(gx);
    let (lattice_y, frac_y) = lattice(gy);
    let corner = |dx: i64, dy: i64, channel: u64| -> f64 {
        let hash = splitmix64(
            lattice_x.wrapping_add(dx).cast_unsigned()
                ^ (lattice_y.wrapping_add(dy).cast_unsigned() << 32)
                ^ (channel << 63),
        );
        unit(hash) * 2.0 - 1.0
    };
    let mix = |p: f64, q: f64, t: f64| p + (q - p) * t;
    let channel = |channel: u64| {
        mix(
            mix(corner(0, 0, channel), corner(1, 0, channel), frac_x),
            mix(corner(0, 1, channel), corner(1, 1, channel), frac_x),
            frac_y,
        )
    };
    [channel(0), channel(1)]
}

/// The lattice point at or before the mask pixel `px`, and how far past it the pixel is, as 0..1.
#[expect(
    clippy::cast_precision_loss,
    reason = "a remainder below 8, exact in f64"
)]
fn lattice(px: i64) -> (i64, f64) {
    (
        px.div_euclid(NOISE_LATTICE_PX),
        px.rem_euclid(NOISE_LATTICE_PX) as f64 / NOISE_LATTICE_PX as f64,
    )
}

/// A hash as a number in 0..1: its top bits, which an `f64` holds exactly.
#[expect(
    clippy::cast_precision_loss,
    reason = "the value is shifted into the 53 bits an f64 holds"
)]
fn unit(hash: u64) -> f64 {
    (hash >> 11) as f64 / TWO_POW_53
}

/// The class a mask pixel is drawn as: the mix dithered with white noise, so that both classes of a band, and their
/// clutter, are interleaved (the game draws one layer per point). The threshold is a hash of the integer global mask
/// coordinate (`gx`, `gy`), so a build is reproducible and the overlap of two tiles agrees. The first class in
/// [`SurfaceClass::ALL`] order whose cumulative share exceeds the threshold wins.
#[must_use]
pub fn dithered(mix: &ClassMix, gx: i64, gy: i64) -> SurfaceClass {
    let weights = match mix {
        ClassMix::One(class) => return *class,
        ClassMix::Mixed(weights) => weights,
    };
    let seed =
        gx.cast_unsigned().wrapping_mul(DITHER_K1) ^ gy.cast_unsigned().wrapping_mul(DITHER_K2);
    let threshold = unit(splitmix64(seed));
    let mut sum = 0.0;
    let mut last = SurfaceClass::Grass;
    for (class, weight) in SurfaceClass::ALL.iter().zip(weights) {
        if *weight > 0.0 {
            last = *class;
            sum += weight;
            if sum > threshold {
                return *class;
            }
        }
    }
    last
}

/// The `SplitMix64` finaliser: a small, well-mixing, stateless 64-bit hash.
fn splitmix64(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
