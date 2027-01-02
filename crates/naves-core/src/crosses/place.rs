// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a cross stands (issue #140): the highest free place near a summit, and beside the road for a wayside cross.
//!
//! The ground is the built terrain. A summit's cross keeps [`KEEP_M`] metres off the roads, the rail beds, the
//! buildings, the water and the lots; a wayside cross steps beside the road or path it stands on, [`BESIDE_M`]
//! metres beside its edge.

use std::cmp::Ordering;
use std::f64::consts::TAU;

use crate::fill::poisson::unit;
use crate::fill::rng::rng_for;
use crate::keep::{KeepGrid, foot_of};
use crate::objects::PlacedObject;
use crate::rocks::STONE_MODELS;
use crate::seat::{ModelBox, Seat, seat_upright};
use crate::surround::KeepKind;

use super::{AWAY_M, BESIDE_M, CrossInput, KEEP_M, SEARCH_REAL_M};

/// How many places a stone at the foot is tried at before one is left out.
const STONE_TRIES: u32 = 8;
/// The least and the greatest scale of a stone at the foot of a cross.
const STONE_SCALES: (f64, f64) = (0.4, 0.8);
/// The least and the greatest distance of a stone from its cross, in metres.
const STONE_AWAY_M: (f64, f64) = (0.8, 2.5);
/// A cross and a stone at its foot keep this far off what they must not reach into, in metres: the edge of an area has no
/// width, and an outline across it would have a distance of 0.
const TOUCH_M: f64 = 0.05;
/// How often a way is looked for around a wayside cross that its road does not fit, in metres beside it.
const WAY_HALF_M: f64 = 30.0;

type Point = (f64, f64);

/// What a summit's cross keeps off, and how far: `None` for what it does not mind (a fence, a forest object). The path
/// to the top may lead right to its foot, but not through it.
fn keep(kind: KeepKind) -> Option<f64> {
    match kind {
        KeepKind::Road
        | KeepKind::RailBed
        | KeepKind::Building
        | KeepKind::WaterBank
        | KeepKind::Lot => Some(KEEP_M),
        KeepKind::Path => Some(0.0),
        _ => None,
    }
}

/// What a summit's cross keeps off: what [`keep`] says, and the crosses that stand already.
fn keep_cross(kind: KeepKind) -> Option<f64> {
    if kind == KeepKind::Cross {
        Some(KEEP_M)
    } else {
        keep(kind)
    }
}

/// What the stones at the foot of a cross keep off: what [`keep`] says, and the crosses themselves.
fn keep_stone(kind: KeepKind) -> Option<f64> {
    if kind == KeepKind::Cross {
        Some(TOUCH_M)
    } else {
        keep(kind)
    }
}

/// What a wayside cross does not reach into.
fn keep_wayside(kind: KeepKind) -> Option<f64> {
    matches!(
        kind,
        KeepKind::Road
            | KeepKind::Path
            | KeepKind::RailBed
            | KeepKind::Building
            | KeepKind::WaterBank
            | KeepKind::Cross
    )
    .then_some(TOUCH_M)
}

/// The highest free place of the built terrain within [`SEARCH_REAL_M`] real metres of `from`, and none where every
/// place is taken. Of places of the same height the nearest to `from` wins, then the one further west and south: the
/// map is built the same way twice. With `nearest` the height does not count: the free place nearest to `from`.
#[must_use]
pub(super) fn free_place(
    input: &CrossInput<'_>,
    grid: &KeepGrid,
    (from, nearest): (Point, bool),
    model: ModelBox,
    scale: f64,
) -> Option<Point> {
    let hm = input.heightmap;
    let radius = SEARCH_REAL_M * input.project.scale.horizontal;
    let cell = f64::from(hm.cell_m);
    let last = hm.size.saturating_sub(1);
    let clamp = |v: f64| v.clamp(0.0, f64::from(last));
    let (c0, c1) = (
        clamp((from.0 - radius) / cell),
        clamp((from.0 + radius) / cell),
    );
    let (r0, r1) = (
        clamp((from.1 - radius) / cell),
        clamp((from.1 + radius) / cell),
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the indices are clamped to the grid, which has fewer than 2^32 vertices along a side"
    )]
    let (c0, c1, r0, r1) = (c0 as u32, c1 as u32, r0 as u32, r1 as u32);
    // height, distance from `from`, east, north
    let mut places: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mapped = hm.sample_game(from.0, from.1);
    places.push((mapped, 0.0, from.0, from.1));
    for col in c0..=c1 {
        for row in r0..=r1 {
            let at = (f64::from(col) * cell, f64::from(row) * cell);
            let away = (at.0 - from.0).hypot(at.1 - from.1);
            if away > radius {
                continue;
            }
            places.push((f64::from(hm.at(col, row)), away, at.0, at.1));
        }
    }
    places.sort_by(|a, b| {
        let higher = if nearest {
            Ordering::Equal
        } else {
            b.0.total_cmp(&a.0)
        };
        higher
            .then(a.1.total_cmp(&b.1))
            .then(a.2.total_cmp(&b.2))
            .then(a.3.total_cmp(&b.3))
    });
    // the square around the model: its wider side, so that the place is free however it is turned
    let half = model.min[0]
        .abs()
        .max(model.max[0].abs())
        .max(model.min[2].abs())
        .max(model.max[2].abs())
        * scale;
    places.into_iter().find_map(|(_, _, x, y)| {
        let at = (x, y);
        let outline = [
            (at.0 - half, at.1 - half),
            (at.0 + half, at.1 - half),
            (at.0 + half, at.1 + half),
            (at.0 - half, at.1 + half),
        ];
        (grid.on_map(at) && !grid.blocked_by(&outline, keep_cross)).then_some(at)
    })
}

/// The turn of a cross at `at`: its face (the model's z axis) towards the nearest road or path within
/// [`FACING_REAL_M`] real metres, else downhill.
#[must_use]
pub(super) fn facing(input: &CrossInput<'_>, grid: &KeepGrid, at: Point, reach_real_m: f64) -> f64 {
    let reach = reach_real_m * input.project.scale.horizontal;
    let mut best: Option<(f64, Point)> = None;
    for (kind, a, b, _) in grid.sides_near(at, reach) {
        if !matches!(kind, KeepKind::Road | KeepKind::Path) {
            continue;
        }
        let foot = foot_of(at, a, b);
        let away = (foot.0 - at.0).hypot(foot.1 - at.1);
        if away <= reach && best.is_none_or(|(b, _)| away < b) {
            best = Some((away, foot));
        }
    }
    match best {
        Some((_, foot)) => azimuth(at, foot),
        None => downhill(input, at),
    }
}

/// Where a wayside cross or shrine stands and which way it looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct WaysidePlace {
    /// Its place, in map metres.
    pub at: Point,
    /// The turn that makes its face look at the road or path.
    pub yaw: f64,
}

/// The place of a wayside cross of the box `model`: where it is mapped; [`BESIDE_M`] metres beside the edge of the road
/// or path it stands on; or the nearest free place, where the model would reach onto another way, a rail bed, a
/// building, water or another cross. At most [`AWAY_M`] metres from the mapped place. `None` where there is no such
/// place, and where it is mapped in a building or in water.
#[must_use]
pub(super) fn wayside(
    input: &CrossInput<'_>,
    grid: &KeepGrid,
    from: Point,
    model: &ModelBox,
) -> Option<WaysidePlace> {
    let horizontal = input.project.scale.horizontal;
    let reach = AWAY_M * horizontal + WAY_HALF_M;
    let mut best: Option<(f64, f64, Point, f64, Point, Point)> = None;
    for (kind, a, b, half) in grid.sides_near(from, reach) {
        if !matches!(kind, KeepKind::Road | KeepKind::Path) {
            continue;
        }
        let foot = foot_of(from, a, b);
        let away = (foot.0 - from.0).hypot(foot.1 - from.1);
        let edge = (away - half).max(0.0);
        // the nearest edge; of pieces whose edge is as near, the one the place is nearest to (a piece that ends
        // before the place has the edge of the whole way just the same)
        let better = best.as_ref().is_none_or(|(near, closest, ..)| {
            edge.total_cmp(near).then(away.total_cmp(closest)).is_lt()
        });
        if edge <= reach && better {
            best = Some((edge, away, foot, half, a, b));
        }
    }
    let limit = AWAY_M * horizontal;
    let free = |at: Point, yaw: f64| {
        grid.on_map(at) && !grid.blocked_by(&model.outline(at, yaw, 1.0), keep_wayside)
    };
    let facing = |at: Point, foot: Option<Point>| foot.map_or(0.0, |foot| azimuth(at, foot));
    let foot = best.map(|(_, _, foot, ..)| foot);
    // with room around it, else wherever its outline is free
    let nearest_free = || {
        let roomy = |at: Point| {
            grid.on_map(at)
                && !grid.blocked_at(at, |kind| keep_wayside(kind).map(|off| off + BESIDE_M))
        };
        nearest(from, limit, &roomy)
            .or_else(|| nearest(from, limit, &|at| free(at, facing(at, foot))))
    };
    let on_its_way = best.filter(|&(_, away, _, half, ..)| away <= half);
    let at = if let Some((_, away, foot, half, a, b)) = on_its_way {
        // it stands on the way: beside its edge, and on the side it stands on
        let side = if away > 1e-9 {
            ((from.0 - foot.0) / away, (from.1 - foot.1) / away)
        } else {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length = dx.hypot(dy);
            if length > 0.0 {
                (-dy / length, dx / length)
            } else {
                (0.0, 1.0)
            }
        };
        // on its own side if that is free: another way or a railway may run there. At a fork neither side is
        let beside_it = [1.0, -1.0].into_iter().find_map(|way| {
            let beside = way * (half + BESIDE_M);
            let put = (foot.0 + side.0 * beside, foot.1 + side.1 * beside);
            let near = (put.0 - from.0).hypot(put.1 - from.1) <= limit;
            (near && free(put, azimuth(put, foot))).then_some(put)
        });
        beside_it.or_else(nearest_free)?
    } else if free(from, facing(from, foot)) {
        from
    } else {
        let closed = |kind: KeepKind| {
            matches!(kind, KeepKind::Building | KeepKind::WaterBank).then_some(0.0)
        };
        if grid.blocked_at(from, closed) {
            return None;
        }
        nearest_free()?
    };
    Some(WaysidePlace {
        at,
        yaw: facing(at, foot),
    })
}

/// The `free` place nearest to `from`, in steps of a metre and at most `reach` metres away. Of two as near the one
/// further south, then west.
fn nearest(from: Point, reach: f64, free: &dyn Fn(Point) -> bool) -> Option<Point> {
    let steps = || (-20_i32..=20).map(f64::from);
    steps()
        .flat_map(|north| steps().map(move |east| (east, north)))
        .map(|(east, north)| (east.hypot(north), (from.0 + east, from.1 + north)))
        .filter(|&(away, at)| away <= reach && free(at))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, at)| at)
}

/// The stones at the foot of the cross of `feature` at `at`: two to four of the rock stage's stones, none of them on
/// a road, a rail bed, a building, a water bank or a lot. Returns how many stand.
pub(super) fn stones(
    input: &CrossInput<'_>,
    grid: &KeepGrid,
    objects: &mut Vec<(PlacedObject, Seat)>,
    feature: &str,
    at: Point,
) -> usize {
    let seed = input.project.vegetation.seed;
    let mut rng = rng_for(seed, &["cross-stones", feature], (0, 0));
    // two to four stones
    let count = 2 + count_of(&mut rng, 3);
    let mut standing = 0;
    for number in 0..count {
        let mut rng = rng_for(seed, &["cross-stone", feature, &number.to_string()], (0, 0));
        let model = pick(&mut rng);
        let scale = STONE_SCALES.0 + unit(&mut rng) * (STONE_SCALES.1 - STONE_SCALES.0);
        let yaw = unit(&mut rng) * TAU;
        let found = (0..STONE_TRIES).find_map(|try_| {
            let turn =
                (unit(&mut rng) * TAU + f64::from(try_) * TAU / f64::from(STONE_TRIES)) % TAU;
            let away = STONE_AWAY_M.0 + unit(&mut rng) * (STONE_AWAY_M.1 - STONE_AWAY_M.0);
            let put = (at.0 + away * turn.sin(), at.1 + away * turn.cos());
            let outline = model.shape.outline(put, yaw, scale);
            (grid.on_map(put) && !grid.blocked_by(&outline, keep_stone)).then(|| {
                let seat = seat_upright(&model.shape, put, yaw, input.heightmap);
                (put, seat)
            })
        });
        let Some((put, seat)) = found else {
            continue;
        };
        #[expect(clippy::cast_possible_truncation, reason = "a stone count is tiny")]
        let slot = number as u32 + 1;
        objects.push((
            PlacedObject {
                id: Some(crate::objects::ObjectId {
                    preset: super::CROSS_PRESET.to_owned(),
                    feature: feature.to_owned(),
                    slot,
                }),
                model: model.path.to_owned(),
                x: put.0,
                y: put.1,
                yaw,
                scale,
            },
            seat,
        ));
        standing += 1;
    }
    standing
}

/// A whole number below `n` by `rng`.
fn count_of(rng: &mut crate::fill::rng::FillRng, n: u32) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the cast saturates and is bounded by n"
    )]
    let index = (unit(rng) * f64::from(n)) as usize;
    index.min(usize::try_from(n).unwrap_or(0).saturating_sub(1))
}

/// One of the stones of the rock stage, by `rng`.
fn pick(rng: &mut crate::fill::rng::FillRng) -> &'static crate::rocks::RockModel {
    let len = u32::try_from(STONE_MODELS.len()).unwrap_or(u32::MAX);
    let index = count_of(rng, len);
    STONE_MODELS
        .get(index)
        .or_else(|| STONE_MODELS.first())
        .unwrap_or(&STONE_MODELS[0])
}

/// The bearing from `from` to `to`, clockwise from north, radians.
#[must_use]
pub(super) fn azimuth(from: Point, to: Point) -> f64 {
    (to.0 - from.0).atan2(to.1 - from.1)
}

/// The direction the ground at `at` falls away to, clockwise from north; north on ground that does not fall away.
fn downhill(input: &CrossInput<'_>, at: Point) -> f64 {
    let sample = input.heightmap.sample(at.0, at.1);
    let (east, north) = (f64::from(-sample.dz_dx), f64::from(-sample.dz_dy));
    if east.hypot(north) < 1e-9 {
        0.0
    } else {
        east.atan2(north)
    }
}
