// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a model sits on the ground: where its author's zero lies above the terrain and how it leans (forest
//! objects design 3.6 and 5.4). The ground is [`Heightmap::sample_game`].

use crate::heightmap::Heightmap;
use crate::objects::{Tilt, leaned_axes};

/// The share of the outline of a leaning model that may not hang.
const LEANING_OUTLINE: f64 = 0.7;
/// Half the distance over which the slope at a place is taken, in metres.
const SLOPE_HALF_M: f64 = 1.0;

/// The bounding box of a model around its author's zero, in metres, x, y, z with y up. The ground of the
/// author is at y = 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelBox {
    /// The smallest x, y and z.
    pub min: [f64; 3],
    /// The largest x, y and z.
    pub max: [f64; 3],
}

impl ModelBox {
    /// The corners of the ground plan as (x, z) in model axes, going round.
    fn plan(&self) -> [(f64, f64); 4] {
        let ([x0, _, z0], [x1, _, z1]) = (self.min, self.max);
        [(x0, z0), (x1, z0), (x1, z1), (x0, z1)]
    }

    /// The corners of the outline on the map, (east, north), of the model with its zero at `at`, turned by
    /// `yaw` radians clockwise from north and scaled by `scale`.
    #[must_use]
    pub fn outline(&self, at: (f64, f64), yaw: f64, scale: f64) -> [(f64, f64); 4] {
        let (sin, cos) = yaw.sin_cos();
        self.plan().map(|(x, z)| {
            (
                at.0 + scale * (x * cos + z * sin),
                at.1 + scale * (z * cos - x * sin),
            )
        })
    }
}

/// Where a model sits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    /// The height of the author's zero, in metres.
    pub zero_m: f64,
    /// How far the ground at the highest corner stands above the zero (above the leaned ground plane of the
    /// author for a leaning model), in metres.
    pub buried_m: f64,
    /// The lean.
    pub tilt: Tilt,
}

/// Upright: the zero at the ground of `at`, lowered until no corner of the outline is under the lowest point of
/// the model.
#[must_use]
pub fn seat_upright(b: &ModelBox, at: (f64, f64), yaw: f64, hm: &Heightmap) -> Seat {
    let ground = b.outline(at, yaw, 1.0).map(|(x, y)| hm.sample_game(x, y));
    let lowest = ground.into_iter().fold(f64::INFINITY, f64::min);
    let highest = ground.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let [_, bottom, _] = b.min;
    let zero_m = hm.sample_game(at.0, at.1).min(lowest - bottom);
    Seat {
        zero_m,
        buried_m: highest - zero_m,
        tilt: Tilt::default(),
    }
}

/// The lean of a model that lies on the ground at `at`: downhill by the slope there, at most `max_lean`, so
/// that its underside is parallel to the ground.
fn lean_at(at: (f64, f64), max_lean: f64, hm: &Heightmap) -> Tilt {
    let rise = |dx: f64, dy: f64| {
        (hm.sample_game(at.0 + dx, at.1 + dy) - hm.sample_game(at.0 - dx, at.1 - dy))
            / (2.0 * SLOPE_HALF_M)
    };
    let (east, north) = (rise(SLOPE_HALF_M, 0.0), rise(0.0, SLOPE_HALF_M));
    let angle = east.hypot(north).atan().min(max_lean);
    if angle > 0.0 {
        Tilt {
            angle,
            azimuth: (-east).atan2(-north).rem_euclid(std::f64::consts::TAU),
        }
    } else {
        Tilt::default()
    }
}

/// [`seat_leaning`] for a rock: no corner of the whole bottom of the box hangs, and [`Seat::buried_m`] is taken at
/// the same corners.
#[must_use]
pub fn seat_lying(
    b: &ModelBox,
    at: (f64, f64),
    yaw: f64,
    scale: f64,
    max_lean: f64,
    sink_m: f64,
    hm: &Heightmap,
) -> Seat {
    seat_on_outline(b, at, yaw, scale, max_lean, sink_m, 1.0, hm)
}

/// Leaning with the ground by at most `max_lean` (radians), the zero `sink_m` under the ground, lowered further
/// until no corner of the outline shrunk to 70 % (about its middle) hangs. [`Seat::buried_m`] is taken at the
/// same corners.
#[must_use]
pub fn seat_leaning(
    b: &ModelBox,
    at: (f64, f64),
    yaw: f64,
    scale: f64,
    max_lean: f64,
    sink_m: f64,
    hm: &Heightmap,
) -> Seat {
    seat_on_outline(b, at, yaw, scale, max_lean, sink_m, LEANING_OUTLINE, hm)
}

/// [`seat_leaning`] with the outline shrunk to the share `share`.
#[expect(
    clippy::too_many_arguments,
    reason = "the arguments of seat_leaning and the share"
)]
fn seat_on_outline(
    b: &ModelBox,
    at: (f64, f64),
    yaw: f64,
    scale: f64,
    max_lean: f64,
    sink_m: f64,
    share: f64,
    hm: &Heightmap,
) -> Seat {
    let tilt = lean_at(at, max_lean, hm);
    let [ax, ay, az] = leaned_axes(yaw, scale, tilt);
    let ([x0, bottom, z0], [x1, _, z1]) = (b.min, b.max);
    let (mid_x, mid_z) = (f64::midpoint(x0, x1), f64::midpoint(z0, z1));
    let corners = b
        .plan()
        .map(|(x, z)| (mid_x + (x - mid_x) * share, mid_z + (z - mid_z) * share));
    // the model point (x, y, z), seen from the zero, as (east, up, north)
    let offset = |x: f64, y: f64, z: f64| {
        let part = |i: usize| {
            let of = |axis: [f64; 3]| axis.get(i).copied().unwrap_or(0.0);
            of(ax) * x + of(ay) * y + of(az) * z
        };
        (part(0), part(1), part(2))
    };
    // how far the ground stands above that point for a zero at height 0
    let above = |(east, up, north): (f64, f64, f64)| hm.sample_game(at.0 + east, at.1 + north) - up;
    let zero_m = corners
        .iter()
        .map(|&(x, z)| above(offset(x, bottom, z)))
        .fold(hm.sample_game(at.0, at.1) - sink_m, f64::min);
    let buried_m = corners
        .iter()
        .map(|&(x, z)| above(offset(x, 0.0, z)) - zero_m)
        .fold(f64::NEG_INFINITY, f64::max);
    Seat {
        zero_m,
        buried_m,
        tilt,
    }
}
