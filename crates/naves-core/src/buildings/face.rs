// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which way a building faces (design 6.7), and where its parts are on the map. Lengths are map metres.
//!
//! A building's place is the middle of its turned rectangle, not the zero of its model (some models lie up to 28 m
//! beside their zero): [`footprint`] is that rectangle, [`zero_at`] the zero for [`super::Placed`]. A yaw is
//! clockwise from north; with 0 the x axis of the model points east and its z axis north.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::space::Space;
use super::{Entrance, EntranceKind, Part, Shape};
use crate::flat::{Point, Rect, dot};

/// An entrance with a sill over this is on an upper floor.
const UPPER_SILL_M: f64 = 2.0;
/// An opening wider than this is an open side of the building.
const OPEN_SIDE_M: f64 = 6.0;
/// The ground kept free in front of an entrance, and the width of it in front of an open side.
const FRONT_M: f64 = 2.0;
const OPEN_FRONT_M: f64 = 3.0;
/// Doors whose widths differ by less than this are as wide as each other.
const SAME_WIDTH_M: f64 = 0.01;
/// A side longer than the other by more than this is the long one.
const LONG: f64 = 1.1;

fn turned((x, z): Point, yaw: f64) -> Point {
    let (sin, cos) = yaw.sin_cos();
    (x * cos + z * sin, z * cos - x * sin)
}

/// The rectangle of `shape` turned by `yaw` with its middle at `centre`.
#[must_use]
pub fn footprint(shape: &Shape, centre: Point, yaw: f64) -> Rect {
    Rect {
        centre,
        along: turned(shape.rect.along, yaw),
        half: shape.rect.half,
    }
}

/// Where the zero of the model of `shape` is when its rectangle has its middle at `centre`.
#[must_use]
pub fn zero_at(shape: &Shape, centre: Point, yaw: f64) -> Point {
    let off = turned(shape.rect.centre, yaw);
    (centre.0 - off.0, centre.1 - off.1)
}

/// Where the middle of the rectangle of `shape` is when the zero of its model stands at `zero`: [`zero_at`] the other
/// way round.
#[must_use]
pub fn centre_at(shape: &Shape, zero: Point, yaw: f64) -> Point {
    let off = turned(shape.rect.centre, yaw);
    (zero.0 + off.0, zero.1 + off.1)
}

/// Whether the entrance is on the ground floor and its values are numbers.
fn ground_floor(e: &Entrance) -> bool {
    e.sill <= UPPER_SILL_M && e.dir.0.hypot(e.dir.1) > 0.0
}

fn open_side(e: &Entrance) -> bool {
    e.kind == EntranceKind::Opening && e.width > OPEN_SIDE_M
}

/// The ground kept free in front of an entrance of a model standing with its zero at `zero`: `deep_m` metres over its
/// width, or over the middle 3 m of an open side.
fn front(e: &Entrance, zero: Point, yaw: f64, deep_m: f64) -> Rect {
    let at = turned(e.at, yaw);
    let dir = turned(e.dir, yaw);
    let length = dir.0.hypot(dir.1);
    let out = (dir.0 / length, dir.1 / length);
    let width = if open_side(e) {
        e.width.min(OPEN_FRONT_M)
    } else {
        e.width
    };
    Rect {
        centre: (
            zero.0 + at.0 + out.0 * deep_m / 2.0,
            zero.1 + at.1 + out.1 * deep_m / 2.0,
        ),
        along: out,
        half: (deep_m / 2.0, width.max(0.0) / 2.0),
    }
}

/// The ground in front of the entrances of `shape`, with its rectangle's middle at `centre`: what [`Space::take`] is
/// given. Upper floors (a sill over 2 m) have none.
#[must_use]
pub fn fronts(shape: &Shape, centre: Point, yaw: f64) -> Vec<Rect> {
    let zero = zero_at(shape, centre, yaw);
    shape
        .entrances
        .iter()
        .filter(|e| ground_floor(e))
        .map(|e| front(e, zero, yaw, FRONT_M))
        .collect()
}

/// The ground kept free in front of the main entrance of a landmark, in map metres (design 6.8: ten instead of two, over
/// the width as for every entrance).
pub const LANDMARK_FRONT_M: f64 = 10.0;

/// The ground in front of the entrances of a landmark, with its rectangle's middle at `centre`: as [`fronts`], but
/// [`LANDMARK_FRONT_M`] deep before the main entrance instead of the two metres of an ordinary building. `road` is the
/// unit direction to the road and `yard` to the yard, which say which of equally wide doors is the main one.
#[must_use]
pub fn landmark_fronts(
    shape: &Shape,
    centre: Point,
    yaw: f64,
    road: Option<Point>,
    yard: Option<Point>,
) -> Vec<Rect> {
    let zero = zero_at(shape, centre, yaw);
    let counted = counted(shape);
    let main = main_entrances(&counted);
    let chosen = best_main(&main, zero, centre, yaw, road, yard).map(|(e, ..)| e);
    shape
        .entrances
        .iter()
        .filter(|e| ground_floor(e))
        .map(|e| {
            let deep_m = if chosen.is_some_and(|chosen| std::ptr::eq(chosen, e)) {
                LANDMARK_FRONT_M
            } else {
                FRONT_M
            };
            front(e, zero, yaw, deep_m)
        })
        .collect()
}

/// The entrances that count for the facing: those on the ground floor, open sides only when there is nothing else.
fn counted(shape: &Shape) -> Vec<&Entrance> {
    let low: Vec<&Entrance> = shape.entrances.iter().filter(|e| ground_floor(e)).collect();
    let doors: Vec<&Entrance> = low.iter().copied().filter(|e| !open_side(e)).collect();
    if doors.is_empty() { low } else { doors }
}

/// The doors of the widest width, else the openings of it: any of them can be the main one.
fn main_entrances<'a>(of: &[&'a Entrance]) -> Vec<&'a Entrance> {
    let doors: Vec<&Entrance> = of
        .iter()
        .copied()
        .filter(|e| e.kind == EntranceKind::Door)
        .collect();
    let of = if doors.is_empty() { of.to_vec() } else { doors };
    let widest = of.iter().map(|e| e.width).fold(0.0, f64::max);
    of.into_iter()
        .filter(|e| e.width >= widest - SAME_WIDTH_M)
        .collect()
}

/// How well the main entrance `e` of a model whose zero stands at `zero` and whose rectangle's middle is `at`, turned by
/// `yaw`, is turned towards the yard or the road: 3 towards it, 2 to a side, 0 away; with how near its place comes to the
/// road, which tells equal ones apart.
fn facing_of(
    e: &Entrance,
    zero: Point,
    at: Point,
    yaw: f64,
    road: Option<Point>,
    yard: Option<Point>,
) -> (u32, f64) {
    let (road, yard) = (unit(road), unit(yard));
    let target = yard.or(road);
    let front_limit = (PI / 4.0).cos() - 1e-9;
    let out = turned(e.dir, yaw);
    let facing = target.map_or(0, |target| {
        let towards = dot(out, target) / out.0.hypot(out.1);
        if towards >= front_limit {
            3
        } else if towards <= -front_limit {
            0
        } else {
            2
        }
    });
    let near = road.or(yard).map_or(0.0, |road| {
        let place = turned(e.at, yaw);
        dot((zero.0 + place.0 - at.0, zero.1 + place.1 - at.1), road)
    });
    (facing, near)
}

/// Of the main entrances `of`, the one that faces the yard or the road best with the model standing at `zero` in `at`
/// turned by `yaw`, then the one nearest the road, with its score ([`facing_of`]).
fn best_main<'e>(
    of: &[&'e Entrance],
    zero: Point,
    at: Point,
    yaw: f64,
    road: Option<Point>,
    yard: Option<Point>,
) -> Option<(&'e Entrance, u32, f64)> {
    of.iter()
        .map(|&e| {
            let (facing, near) = facing_of(e, zero, at, yaw, road, yard);
            (e, facing, near)
        })
        .max_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)))
}

fn unit(v: Option<Point>) -> Option<Point> {
    let (x, y) = v?;
    let length = x.hypot(y);
    (length > 0.0 && length.is_finite()).then(|| (x / length, y / length))
}

/// The direction of a vector in radians, counter-clockwise from east; 0 for one without a direction.
pub(super) fn angle((x, y): Point) -> f64 {
    let a = y.atan2(x);
    if a.is_finite() { a } else { 0.0 }
}

/// The yaws the model can stand at: its long side along or across `wall`, two ways each. With the model and the real
/// building both longer one way, only the two that put the model's long side along the real one's. Sorted, from 0 up.
fn yaws(shape: &Shape, wall: &Rect) -> Vec<(f64, bool)> {
    let (first, second) = shape.rect.half;
    let long_dir = if first >= second {
        shape.rect.along
    } else {
        (-shape.rect.along.1, shape.rect.along.0)
    };
    let model_long = first.max(second) > LONG * first.min(second);
    let (along, across) = wall.half;
    let real_across = across > LONG * along;
    let real_long = real_across || along > LONG * across;
    // the direction of the real long side, or of the wall
    let base = angle(long_dir) - angle(wall.along) - if real_across { FRAC_PI_2 } else { 0.0 };
    let mut found: Vec<(f64, bool)> = (0..4_u8)
        .map(|k| {
            let yaw = (base - f64::from(k) * FRAC_PI_2).rem_euclid(TAU);
            let yaw = if yaw > TAU - 1e-9 { 0.0 } else { yaw };
            (yaw, k % 2 == 0)
        })
        .filter(|&(_, matches)| matches || !(model_long && real_long))
        .map(|(yaw, matches)| (yaw, matches && real_long))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found
}

/// The yaw of the model `m` whose rectangle's middle is at `at` (design 6.7).
///
/// `wall` is the real building as it stands: `wall.along` the direction of one of its walls (the road's for a row,
/// its own on a farm), `wall.half` half its real length along it and across it; its place does not count. The model
/// stands with its walls along and across it: two ways when both are over 10 % longer one way, else four.
///
/// `road` is the unit direction to the road and `yard` to the yard (the middle of the farm), which counts before the
/// road. The score is: main entrance (the widest door on the ground floor) towards the yard or road 3, to a side 2,
/// away 0; the real long side along the model's 2; 1 for each entrance with free ground in front of it. Of equal
/// scores the one whose main entrance is nearest the road, then the smaller yaw. Entrances with a sill over 2 m do
/// not count; an opening over 6 m wide is an open side and counts only when there is no other entrance.
#[must_use]
pub fn best_yaw(
    m: &Shape,
    at: Point,
    wall: &Rect,
    road: Option<Point>,
    yard: Option<Point>,
    space: &Space,
) -> f64 {
    let entrances = counted(m);
    let main = main_entrances(&entrances);
    let mut best: Option<(u32, f64, f64)> = None;
    for (yaw, long_matches) in yaws(m, wall) {
        let zero = zero_at(m, at, yaw);
        // of the main entrances the one that faces best, then the one nearest the road
        let (facing, near) = best_main(&main, zero, at, yaw, road, yard)
            .map_or((0, 0.0), |(_, facing, near)| (facing, near));
        let mut score = facing + if long_matches { 2 } else { 0 };
        let free = entrances
            .iter()
            .filter(|e| space.clear(&front(e, zero, yaw, FRONT_M)))
            .count();
        score += u32::try_from(free).unwrap_or(0);
        let better = best.is_none_or(|(s, n, _)| score > s || (score == s && near > n + 1e-9));
        if better {
            best = Some((score, near, yaw));
        }
    }
    best.map_or(0.0, |(_, _, yaw)| yaw)
}

/// Where the middle of the model of each part is, in the frame of the whole, and the yaw of the part when the whole
/// is turned by `yaw`.
fn in_whole(part: &Part) -> (Point, f64) {
    ((part.along, part.across), part.yaw)
}

/// The zero and yaw of each part of a palace whose whole rectangle ([`super::whole`]) has its middle at `centre` and
/// is turned by `yaw` as one.
#[must_use]
pub fn palace_places(parts: &[Part], centre: Point, yaw: f64) -> Vec<(Point, f64)> {
    parts
        .iter()
        .map(|part| {
            let (middle, own) = in_whole(part);
            let at = turned(middle, yaw);
            let total = own + yaw;
            (
                zero_at(&part.model.shape, (centre.0 + at.0, centre.1 + at.1), total),
                total,
            )
        })
        .collect()
}

/// A palace as one shape, so that it is placed and turned as one thing: the rectangle of [`super::whole`] with the
/// entrances of all parts, but those that open into another part. None without parts.
#[must_use]
pub fn palace_shape(parts: &[Part]) -> Option<Shape> {
    let rect = super::whole(parts)?;
    let rooms: Vec<Rect> = parts
        .iter()
        .map(|part| {
            let (middle, own) = in_whole(part);
            footprint(&part.model.shape, middle, own)
        })
        .collect();
    let mut entrances = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let (middle, own) = in_whole(part);
        let zero = zero_at(&part.model.shape, middle, own);
        for e in &part.model.shape.entrances {
            let place = turned(e.at, own);
            let at = (zero.0 + place.0, zero.1 + place.1);
            let dir = turned(e.dir, own);
            // half a metre in front of it
            let out = (at.0 + dir.0 * 0.5, at.1 + dir.1 * 0.5);
            let inside = rooms
                .iter()
                .enumerate()
                .any(|(j, room)| j != i && room.contains(out));
            if !inside {
                entrances.push(Entrance {
                    at,
                    dir,
                    ..e.clone()
                });
            }
        }
    }
    let largest =
        |of: fn(&Shape) -> f64| parts.iter().map(|p| of(&p.model.shape)).fold(0.0, f64::max);
    Some(Shape {
        rect,
        outline: rect.corners().to_vec(),
        height: largest(|s| s.height),
        depth: largest(|s| s.depth),
        floor: None,
        enterable: parts.iter().any(|p| p.model.shape.enterable),
        entrances,
    })
}
