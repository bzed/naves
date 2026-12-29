// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The houses of one side of a street (design 6.7, step 2): the places nearest to the wanted ones that keep the order
//! and the gaps, the side of the street as it was built and its free parts, and the houses themselves. Lengths are map
//! metres, and a model is never scaled: a house of 8 m is 8 m on a map of 1:2 as well.
//!
//! - [`places`] is the exact solution of "the places nearest to the wanted ones": subtract the half widths and the gaps
//!   before an item from its wish, take the isotonic regression of these values (neighbours out of order pool at their
//!   mean), hold the pools to the bounds of the part, add the sums again. No iteration is needed, and the least squares
//!   are the least.
//! - [`front`] is the side of the street as built: the planned line of the stretch carried over sample by sample, and
//!   the free parts of it where a row of houses has room.
//! - [`row`] is the houses: which way each faces, which part each belongs to, where it stands along the front and how
//!   far from the edge of the road, and what has no place.

use std::collections::VecDeque;

use super::Shape;
use super::face::{best_yaw, footprint, fronts};
use super::sides::SideId;
use super::space::{Obstacle, Space};
use super::spread::LEFT_M;
use crate::catalog::Family;
use crate::flat::{Point, Rect, dot, push};
use crate::roadnet::Stretch;
use crate::surround::Followers;

/// The step of the samples of the planned line, in map metres.
const SAMPLE_M: f64 = 2.0;
/// The step of the probes of the front, in map metres.
const PROBE_STEP_M: f64 = 0.5;
/// The width of a probe of the front, in map metres.
const PROBE_W_M: f64 = 0.5;
/// How deep a probe reaches from the least distance to the road outwards.
const PROBE_DEEP_M: f64 = 8.0;
/// How far from the planned line the built one is looked for, in map metres (design 6.7).
const CARRY_M: f64 = 40.0;
/// A course whose direction is within this angle of the planned line is the same road (the cosine).
const PARALLEL: f64 = 0.866_025_403_784_438_6;
/// The most a built sample may lie past the one before it, as a multiple of [`SAMPLE_M`]: more is another road or a
/// line that runs back.
const JUMP: f64 = 3.0;
/// The least free length of a part of a front, in map metres.
const PART_MIN_M: f64 = 6.0;
/// The least room between a house and the edge of its road, in map metres, and the most.
const AWAY_MIN_M: f64 = 2.0;
/// And at a main road, which keeps one metre more (design 6.7).
const AWAY_MIN_MAIN_M: f64 = 3.0;
const AWAY_MAX_M: f64 = 10.0;
/// Two neighbours in a row differ by at most this much in the distance to the road.
const NEIGHBOUR_M: f64 = 2.0;
/// Unless their real distances differ by more than this.
const REAL_SPREAD_M: f64 = 5.0;
/// How much nearer the road a house that has to move is tried first, in map metres.
const AWAY_STEP_M: f64 = 1.0;
/// The room between two buildings of a row (design 6.7: 4 m, and none between two row houses).
const GAP_M: f64 = Obstacle::Building.distance_m();

/// One house of a row, as [`places`] needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowItem {
    /// Where it wants to stand, in map metres along the part.
    pub wish_m: f64,
    /// Half of its rectangle along the road.
    pub half_m: f64,
    /// How important it is: of two that cannot both stand, the one with less worth goes ([`super::worth`]).
    pub worth: f64,
    /// Row houses keep nothing from each other.
    pub row_house: bool,
}

/// The places nearest to the wishes (least squares) that keep the order and the gaps and stay in `[from, to]`; `None`
/// when they do not fit.
///
/// `gaps[i]` is the least room between item `i` and item `i + 1`. Numbers that are no numbers are refused. The solution
/// is exact: the wishes are taken back to where the row may begin — the half widths and the gaps before an item are
/// subtracted from it — and the isotonic regression of these values is the nearest non-decreasing one. Neighbours that
/// are out of order pool at their mean, and the pools are held between `from` plus the first half and `to` less the
/// last half; a wish beyond either bound is that bound. Adding the sums back gives the places.
#[must_use]
pub fn places(items: &[RowItem], gaps: &[f64], from: f64, to: f64) -> Option<Vec<f64>> {
    if !(from.is_finite() && to.is_finite()) || from > to {
        return None;
    }
    if items.is_empty() {
        return Some(Vec::new());
    }
    let mut sums: Vec<f64> = Vec::with_capacity(items.len());
    let mut wants: Vec<f64> = Vec::with_capacity(items.len());
    let mut run = 0.0;
    let mut before: Option<&RowItem> = None;
    for (i, item) in items.iter().enumerate() {
        if !(item.wish_m.is_finite() && item.half_m.is_finite() && item.half_m >= 0.0) {
            return None;
        }
        if let Some(earlier) = before {
            let gap = gaps.get(i.wrapping_sub(1)).copied().unwrap_or(0.0);
            if !gap.is_finite() {
                return None;
            }
            run += earlier.half_m + item.half_m + gap;
        }
        sums.push(run);
        wants.push(item.wish_m - run);
        before = Some(item);
    }
    let first = items.first()?;
    let last = items.last()?;
    let low = from + first.half_m;
    let high = to - last.half_m - sums.last().copied()?;
    if !(low.is_finite() && high.is_finite()) || low > high {
        return None;
    }
    // the isotonic regression of the wishes, each pool held to the bounds: neighbours out of order pool at their mean
    // of the wishes, and a pool is compared held, so that two pools the bounds keep apart are not pooled needlessly
    let held = |sum: f64, count: usize| (sum / number(count)).clamp(low, high);
    let mut pools: Vec<(f64, usize)> = Vec::new();
    for &want in &wants {
        pools.push((want, 1));
        while let Some(&(sum_b, count_b)) = pools.last() {
            let Some(&(sum_a, count_a)) = pools.get(pools.len().saturating_sub(2)) else {
                break;
            };
            if held(sum_a, count_a) <= held(sum_b, count_b) {
                break;
            }
            pools.truncate(pools.len().saturating_sub(2));
            pools.push((sum_a + sum_b, count_a.saturating_add(count_b)));
        }
    }
    let mut out: Vec<f64> = Vec::with_capacity(items.len());
    let mut at = 0_usize;
    for (sum, count) in pools {
        let value = held(sum, count);
        for _ in 0..count {
            out.push(value + sums.get(at).copied().unwrap_or(0.0));
            at += 1;
        }
    }
    (out.len() == items.len()).then_some(out)
}

/// A whole number as a number of the map.
fn number(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// The side of a street as it was built.
#[derive(Debug, Clone, PartialEq)]
pub struct Front {
    /// The points of the centre line as built, in the direction of the stretch.
    line: Vec<Point>,
    /// How far along that line each of them lies, ascending, the first at 0.
    run: Vec<f64>,
    /// Where on the planned stretch each of them lies, ascending.
    planned: Vec<f64>,
    /// Half the width of the road as built, in map metres.
    half_m: f64,
    /// Whether the road is a main one, which a house keeps further from.
    main: bool,
    /// Whether the houses stand on its left side in the direction of the stretch.
    left: bool,
    /// The free parts of the front, as running lengths, ascending and apart.
    parts: Vec<(f64, f64)>,
}

impl Front {
    /// Half the width of the road as built, in map metres: the wall of a house keeps its distance from this edge.
    #[must_use]
    pub fn half_m(&self) -> f64 {
        self.half_m
    }

    /// Whether the road is a main one (a motorway, trunk, primary or secondary road).
    #[must_use]
    pub fn main(&self) -> bool {
        self.main
    }

    /// Whether the houses stand on the left of the direction of the stretch.
    #[must_use]
    pub fn left(&self) -> bool {
        self.left
    }

    /// The free parts of the front, as places along it, ascending and apart.
    #[must_use]
    pub fn parts(&self) -> &[(f64, f64)] {
        &self.parts
    }

    /// How long the front is, in map metres.
    #[must_use]
    pub fn length_m(&self) -> f64 {
        self.run.last().copied().unwrap_or(0.0)
    }

    /// The least room a wall keeps from the edge of the road: 3 m at a main road, 2 m otherwise.
    #[must_use]
    pub fn away_min_m(&self) -> f64 {
        if self.main {
            AWAY_MIN_MAIN_M
        } else {
            AWAY_MIN_M
        }
    }

    /// The place on the front of a foot point of the planned stretch, in map metres along the front; `None` when the
    /// front has no line or the place is no number. Before and after the samples it is the first and the last of them.
    #[must_use]
    pub fn foot(&self, along_m: f64) -> Option<f64> {
        if !along_m.is_finite() {
            return None;
        }
        let first = *self.planned.first()?;
        let last = *self.planned.last()?;
        if along_m <= first {
            return self.run.first().copied();
        }
        if along_m >= last {
            return self.run.last().copied();
        }
        let at = self.planned.partition_point(|&p| p < along_m);
        let (Some(&p0), Some(&p1), Some(&r0), Some(&r1)) = (
            self.planned.get(at.checked_sub(1)?),
            self.planned.get(at),
            self.run.get(at.checked_sub(1)?),
            self.run.get(at),
        ) else {
            return None;
        };
        let share = if p1 > p0 {
            (along_m - p0) / (p1 - p0)
        } else {
            0.0
        };
        Some(r0 + share * (r1 - r0))
    }

    /// The point of the front at `at_m` along it, and the unit direction of the road there.
    fn at(&self, at_m: f64) -> Option<(Point, Point)> {
        if !at_m.is_finite() {
            return None;
        }
        along(&self.line, &self.run, at_m)
    }

    /// The unit direction from the middle of the road to the side the houses stand on.
    fn normal(&self, dir: Point) -> Point {
        if self.left {
            (-dir.1, dir.0)
        } else {
            (dir.1, -dir.0)
        }
    }

    /// The probe of the ground a house could stand on at `at_m`: half a metre wide, from the least distance to the road
    /// eight metres outwards.
    fn probe(&self, at_m: f64) -> Option<Rect> {
        let (point, dir) = self.at(at_m)?;
        let n = self.normal(dir);
        let near = self.half_m + self.away_min_m() + PROBE_DEEP_M / 2.0;
        Some(Rect {
            centre: (point.0 + n.0 * near, point.1 + n.1 * near),
            along: dir,
            half: (PROBE_W_M / 2.0, PROBE_DEEP_M / 2.0),
        })
    }
}

/// The point of `line` at `s` along it, and the unit direction there.
fn along(line: &[Point], run: &[f64], s: f64) -> Option<(Point, Point)> {
    let total = run.last().copied()?;
    let s = s.clamp(0.0, total);
    let at = run.partition_point(|&r| r < s);
    let i = at.max(1).min(run.len().saturating_sub(1));
    let (Some(&r0), Some(&r1)) = (run.get(i.checked_sub(1)?), run.get(i)) else {
        return None;
    };
    let (Some(&a), Some(&b)) = (line.get(i.checked_sub(1)?), line.get(i)) else {
        return None;
    };
    let length = r1 - r0;
    let share = if length > 0.0 {
        ((s - r0) / length).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let span = dx.hypot(dy);
    let dir = if span > 0.0 {
        (dx / span, dy / span)
    } else {
        (1.0, 0.0)
    };
    Some(((a.0 + share * dx, a.1 + share * dy), dir))
}

/// The running length of every point of `line`.
fn lengths(line: &[Point]) -> Vec<f64> {
    let mut run = Vec::with_capacity(line.len());
    let mut sum = 0.0;
    let mut before: Option<Point> = None;
    for &point in line {
        if let Some(a) = before {
            sum += (point.0 - a.0).hypot(point.1 - a.1);
        }
        run.push(sum);
        before = Some(point);
    }
    run
}

/// The side of `stretch` as it was built (design 6.7, step 2), with the free parts of it; `None` when nothing of it was
/// built near the planned line.
///
/// Every 2 m of the planned line is carried over to the line as built: the course of OpenStreetMap within 40 m that runs
/// along it (`Followers::course_near`) and the point of its built run beside the sample (`Followers::built_beside`).
/// A sample without a built line is a hole, a sample whose course is another road than the one before it, or whose built
/// point does not lie further on, is none either. The longest run of samples that stands together is the front; a
/// stretch that was built in two pieces apart is followed at its longer piece only.
///
/// The free parts are the ground where a row of houses has room: along the front in steps of half a metre a probe half a
/// metre wide and eight metres deep, from the least distance to the road outwards, asked of `space` with every
/// obstacle's distance. So a crossing road, a landmark, water, a rail bed and a lot cut the front, and the junctions as
/// built are where it ends. Parts under 6 m are left out.
#[must_use]
pub fn front(
    side: &SideId,
    stretch: &Stretch,
    followers: &Followers,
    space: &Space,
) -> Option<Front> {
    let carried = carry(stretch, followers)?;
    let mut front = Front {
        line: carried.points,
        run: Vec::new(),
        planned: carried.planned,
        half_m: carried.half_m,
        main: matches!(stretch.family, Family::Asf1 | Family::Asf2),
        left: side.left,
        parts: Vec::new(),
    };
    front.run = lengths(&front.line);
    if front.line.len() < 2 || front.length_m() <= 0.0 {
        return None;
    }
    front.parts = free_parts(&front, space);
    (!front.parts.is_empty() || front.length_m() > 0.0).then_some(front)
}

/// The longest run of the samples of `stretch` that has a built line, with the places of its samples on the planned
/// stretch.
struct Carried {
    points: Vec<Point>,
    planned: Vec<f64>,
    half_m: f64,
}

/// The longest run of samples of `stretch` that the built line follows.
fn carry(stretch: &Stretch, followers: &Followers) -> Option<Carried> {
    let run = lengths(&stretch.points);
    let total = run.last().copied()?;
    if stretch.points.len() < 2 || total <= 0.0 || !total.is_finite() {
        return None;
    }
    let mut best: Option<Carried> = None;
    let mut points: Vec<Point> = Vec::new();
    let mut planned: Vec<f64> = Vec::new();
    let mut half_m = 0.0;
    let mut last: Option<(u32, Point)> = None;
    let mut walked = 0.0;
    while walked <= total + 1e-9 {
        let s = walked.min(total);
        let sample = along(&stretch.points, &run, s);
        let carried = sample
            .and_then(|(at, dir)| {
                followers
                    .course_near(at, CARRY_M, dir, PARALLEL)
                    .map(|course| (at, dir, course))
            })
            .and_then(|(at, dir, course)| {
                let line = course.line();
                let beside = followers.built_beside(line, at, CARRY_M)?;
                if let Some((before_line, before)) = last {
                    if before_line != line {
                        return None;
                    }
                    let step = (beside.0 - before.0, beside.1 - before.1);
                    if dot(step, dir) <= 0.0 || step.0.hypot(step.1) > JUMP * SAMPLE_M {
                        return None;
                    }
                }
                Some((line, beside, course.half_m))
            });
        if let Some((line, point, half)) = carried {
            if points.is_empty() {
                half_m = half;
            }
            points.push(point);
            planned.push(s);
            last = Some((line, point));
        } else {
            keep_longest(&mut best, &mut points, &mut planned, half_m);
            last = None;
        }
        walked += SAMPLE_M;
    }
    keep_longest(&mut best, &mut points, &mut planned, half_m);
    best
}

/// Keeps the run just walked when it is longer than the one kept, and clears it.
fn keep_longest(
    best: &mut Option<Carried>,
    points: &mut Vec<Point>,
    planned: &mut Vec<f64>,
    half_m: f64,
) {
    let run = lengths(points);
    let length = run.last().copied().unwrap_or(0.0);
    let before = best
        .as_ref()
        .map(|kept| lengths(&kept.points))
        .and_then(|run| run.last().copied())
        .unwrap_or(0.0);
    if points.len() >= 2 && length > before {
        *best = Some(Carried {
            points: points.clone(),
            planned: planned.clone(),
            half_m,
        });
    }
    points.clear();
    planned.clear();
}

/// The free parts of the front: where the probe of a house finds nothing within its distance.
fn free_parts(front: &Front, space: &Space) -> Vec<(f64, f64)> {
    let total = front.length_m();
    let half = PROBE_W_M / 2.0;
    let mut parts: Vec<(f64, f64)> = Vec::new();
    let mut open: Option<f64> = None;
    let mut s = 0.0;
    while s <= total + 1e-9 {
        let free = front
            .probe(s)
            .is_some_and(|probe| space.conflicts(&probe, false).is_empty());
        match (free, open) {
            (true, None) => open = Some((s - half).max(0.0)),
            (false, Some(from)) => {
                parts.push((from, (s - PROBE_STEP_M + half).min(total)));
                open = None;
            }
            (true, Some(_)) | (false, None) => {}
        }
        s += PROBE_STEP_M;
    }
    if let Some(from) = open {
        parts.push((from, total));
    }
    parts
        .into_iter()
        .filter(|&(from, to)| to - from >= PART_MIN_M)
        .collect()
}

/// A house that waits for its place in a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowHouse<'a> {
    /// The model, as the house is built.
    pub shape: &'a Shape,
    /// The foot point of the planned stretch: how far along it the house wants to stand.
    pub along_m: f64,
    /// In reality from its wall to the edge of the road.
    pub away_m: f64,
    /// The real building as it stands, for the turn of the model ([`best_yaw`]).
    pub wall: Rect,
    /// How important it is: of two that cannot both stand, the one with less worth goes.
    pub worth: f64,
    /// A house made to stand wall to wall: it keeps nothing from the row houses beside it.
    pub row_house: bool,
}

/// Where a house of a row stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    /// The middle of its rectangle.
    pub centre: Point,
    /// Its turn, in radians clockwise from north.
    pub yaw: f64,
    /// Its rectangle, square to the road at its own foot.
    pub rect: Rect,
    /// Where it stands along the front, in map metres.
    pub at_m: f64,
    /// From its wall to the edge of the road, in map metres.
    pub away_m: f64,
}

/// What a house wants of the front.
#[derive(Debug, Clone, Copy)]
struct Want {
    /// The foot point on the front.
    at_m: f64,
    /// Half its rectangle along the road.
    half_m: f64,
    /// Its turn against the road.
    turn: f64,
    /// The distance from its wall to the edge of the road it asks for, held to the bounds.
    away_m: f64,
}

/// The houses of one side of a street, placed beside the front (design 6.7, step 2), in the order of `houses`.
///
/// Each faces the way [`best_yaw`] decides at its wished place, with its walls along the road; a house that moves along
/// a curve turns with the road. It goes to the part of the front nearest to its wish, and a part that is too short for
/// all of its houses gives its least worth to the nearest part with room, else it is dropped. Two houses nearer to each
/// other than their gap (a curve pulls them together) are held apart by widening that gap before one of them goes. The
/// distance to the road is the real one, held between 2 and 10 m (3 and 10 at a main road) and evened out, unless the
/// real ones differ by more than 5 m; a house that finds no room at its distance is tried one metre nearer and one
/// further in turn, and dropped when nothing is free. The ground before its doors stays free of the row, and no house
/// has its middle across a road. Ties go by the index, and the result does not depend on the order of `houses`.
#[must_use]
pub fn row(houses: &[RowHouse], front: &Front, space: &Space) -> Vec<Option<Stand>> {
    let wants: Vec<Option<Want>> = houses
        .iter()
        .map(|house| want_of(house, front, space))
        .collect();
    let parts = front.parts();
    if parts.is_empty() || front.length_m() <= 0.0 {
        return vec![None; houses.len()];
    }
    let (at, standing) = along_of(&wants, houses, front, parts);
    seat(houses, &wants, front, space, &standing, &at)
}

/// What became of one part of the front when its houses were given their places.
#[derive(Debug, Clone, PartialEq)]
enum Solved {
    /// The places along it, one for each of its houses.
    Places(Vec<f64>),
    /// It is too short for its houses even with the usual gaps.
    Full,
    /// Two houses cannot be kept apart in it: these are the two.
    Pair(usize, usize),
}

/// Steps 2 and 3 of the row: the part each house belongs to and where it stands along it. Gives the places along the
/// front and the houses of each part in the order of reality.
///
/// A house goes to the part nearest to its wish. A part that cannot hold all of them gives its least worth to the
/// nearest part with room — which is then solved again — and when no part has room it goes. Every round either drops a
/// house or hands one to another part, and a part that takes one is solved again, so the work ends: the rounds are
/// bounded by the houses times the parts.
fn along_of(
    wants: &[Option<Want>],
    houses: &[RowHouse],
    front: &Front,
    parts: &[(f64, f64)],
) -> (Vec<Option<f64>>, Vec<Vec<usize>>) {
    let mut standing: Vec<Vec<usize>> = vec![Vec::new(); parts.len()];
    for (i, want) in wants.iter().enumerate() {
        let Some(want) = want else { continue };
        if let Some(part) = standing.get_mut(nearest_part(parts, want.at_m)) {
            part.push(i);
        }
    }
    for list in &mut standing {
        list.sort_by(|&a, &b| order_of(a, b, wants, houses));
    }
    let mut at: Vec<Option<f64>> = vec![None; houses.len()];
    let bound = houses
        .len()
        .saturating_mul(parts.len())
        .saturating_add(parts.len())
        .saturating_add(16);
    let mut todo: VecDeque<usize> = (0..parts.len()).collect();
    let mut rounds = 0_usize;
    while let Some(p) = todo.pop_front() {
        rounds += 1;
        if rounds > bound {
            break;
        }
        let Some(&(from, to)) = parts.get(p) else {
            continue;
        };
        let list = standing.get(p).cloned().unwrap_or_default();
        if list.is_empty() {
            continue;
        }
        let outcome = solve_part(&list, wants, houses, front, from, to);
        if let Solved::Places(found) = &outcome {
            for (k, &i) in list.iter().enumerate() {
                if let (Some(slot), Some(place)) = (at.get_mut(i), found.get(k)) {
                    *slot = Some(*place);
                }
            }
            continue;
        }
        // the least worth goes: of the pair that cannot be kept apart, if there is one, else of the whole part
        let pair = match &outcome {
            Solved::Pair(a, b) => [*a, *b]
                .into_iter()
                .filter(|i| list.contains(i))
                .min_by(|&a, &b| worth_order(a, b, wants, houses)),
            Solved::Places(_) | Solved::Full => None,
        };
        let least = pair.or_else(|| {
            list.iter()
                .copied()
                .min_by(|&a, &b| worth_order(a, b, wants, houses))
        });
        let Some(least) = least else {
            continue;
        };
        if let Some(slot) = standing.get_mut(p) {
            slot.retain(|&i| i != least);
        }
        for other in nearest_parts(parts, wish_of(least, wants)) {
            if other == p {
                continue;
            }
            let mut moved = standing.get(other).cloned().unwrap_or_default();
            moved.push(least);
            moved.sort_by(|&a, &b| order_of(a, b, wants, houses));
            let (from, to) = parts.get(other).copied().unwrap_or((0.0, 0.0));
            let room = pair_gaps(&moved, houses);
            if places(&items_of(&moved, wants, houses), &room, from, to).is_some() {
                if let Some(slot) = standing.get_mut(other) {
                    *slot = moved;
                }
                todo.push_back(other);
                break;
            }
        }
        todo.push_back(p);
    }
    (at, standing)
}

/// The places of one part of the front, or why it has none.
///
/// The part is solved with the usual gaps. Two houses that stand nearer to each other than their gap — a curve pulls the
/// rectangles of a row together — are told apart by widening that pair's gap by what is missing, at the least a quarter
/// of a metre, and solving the part again. When the part is full even then, the one with the less worth of the two goes
/// and the part is solved again with the usual gaps. Each round widens a gap within a part of finite length, so the work
/// ends.
fn solve_part(
    list: &[usize],
    wants: &[Option<Want>],
    houses: &[RowHouse],
    front: &Front,
    from: f64,
    to: f64,
) -> Solved {
    let mut room = pair_gaps(list, houses);
    let mut tries = 0_usize;
    loop {
        tries += 1;
        if tries > list.len().saturating_mul(8).saturating_add(8) {
            return Solved::Full;
        }
        let items = items_of(list, wants, houses);
        let Some(found) = places(&items, &room, from, to) else {
            return Solved::Full;
        };
        let Some((k, more)) = too_near(list, &found, houses, wants, front) else {
            return Solved::Places(found);
        };
        let mut wider = room.clone();
        if let Some(gap) = wider.get_mut(k) {
            *gap += more;
        }
        if places(&items, &wider, from, to).is_some() {
            room = wider;
        } else {
            return match (list.get(k), list.get(k.saturating_add(1))) {
                (Some(&a), Some(&b)) => Solved::Pair(a, b),
                _ => Solved::Full,
            };
        }
    }
}

/// The wish of a house along the front, for the parts nearest to it.
fn wish_of(i: usize, wants: &[Option<Want>]) -> f64 {
    wants
        .get(i)
        .and_then(|want| want.as_ref())
        .map_or(0.0, |want| want.at_m)
}

/// Steps 4 to 6 of the row: the distance to the road, the ground before the doors and the obstacles.
///
/// The distance is the real one, held between 2 and 10 m — 3 and 10 at a main road — and evened out in two passes that
/// raise the smaller of two neighbours, unless the two are more than 5 m apart in reality. A rectangle that finds no room
/// is tried at the other distances in steps of a metre, the nearest to its own first, and dropped when nothing is free;
/// what stands is taken into the room, so that the next house keeps its distance from it and no ground before a door lies
/// under a house of the row.
fn seat(
    houses: &[RowHouse],
    wants: &[Option<Want>],
    front: &Front,
    space: &Space,
    standing: &[Vec<usize>],
    at: &[Option<f64>],
) -> Vec<Option<Stand>> {
    let mut out: Vec<Option<Stand>> = vec![None; houses.len()];
    let mut away: Vec<f64> = wants
        .iter()
        .map(|want| want.map_or(f64::NAN, |want| want.away_m))
        .collect();
    for list in standing {
        let kept: Vec<usize> = list
            .iter()
            .copied()
            .filter(|&i| at.get(i).is_some_and(Option::is_some))
            .collect();
        for _ in 0..2 {
            for pair in kept.windows(2) {
                let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                    continue;
                };
                let (Some(one), Some(other)) = (away.get(a).copied(), away.get(b).copied()) else {
                    continue;
                };
                let (Some(want_a), Some(want_b)) = (
                    wants.get(a).and_then(|want| want.as_ref()),
                    wants.get(b).and_then(|want| want.as_ref()),
                ) else {
                    continue;
                };
                // two neighbours whose real distances are far apart keep their own
                if (want_a.away_m - want_b.away_m).abs() > REAL_SPREAD_M {
                    continue;
                }
                if other < one - NEIGHBOUR_M
                    && let Some(slot) = away.get_mut(b)
                {
                    *slot = one - NEIGHBOUR_M;
                }
                if one < other - NEIGHBOUR_M
                    && let Some(slot) = away.get_mut(a)
                {
                    *slot = other - NEIGHBOUR_M;
                }
            }
        }
    }
    for value in &mut away {
        *value = value.clamp(front.away_min_m(), AWAY_MAX_M);
    }
    let mut order: Vec<usize> = (0..houses.len())
        .filter(|&i| at.get(i).is_some_and(Option::is_some))
        .collect();
    order.sort_by(|&a, &b| {
        place_at(a, at)
            .total_cmp(&place_at(b, at))
            .then_with(|| a.cmp(&b))
    });
    let steps = steps_between(front.away_min_m(), AWAY_MAX_M, AWAY_STEP_M);
    // the row's own houses stand in nothing of the space: the room is worth keeping, so only they are booked here
    let mut placed: Vec<(Rect, bool)> = Vec::new();
    let mut doors: Vec<Rect> = Vec::new();
    for &i in &order {
        let (Some(house), Some(want), Some(place)) = (
            houses.get(i),
            wants.get(i).and_then(|want| want.as_ref()),
            at.get(i).copied().flatten(),
        ) else {
            continue;
        };
        let own = away.get(i).copied().unwrap_or(want.away_m);
        let mut found: Option<Stand> = None;
        for k in 0..=steps {
            let distance = try_away(own, k);
            if distance < front.away_min_m() - 1e-9 || distance > AWAY_MAX_M + 1e-9 {
                continue;
            }
            let Some(stand) = stand_of(house, front, want, place, distance) else {
                continue;
            };
            if !free(&stand, house, front, space, &placed, &doors) {
                continue;
            }
            found = Some(stand);
            break;
        }
        if let Some(stand) = found {
            doors.extend(fronts(house.shape, stand.centre, stand.yaw));
            placed.push((stand.rect, house.row_house));
            if let Some(slot) = out.get_mut(i) {
                *slot = Some(stand);
            }
        }
    }
    out
}

/// The place of a house along the front, for the order of the row.
fn place_at(i: usize, at: &[Option<f64>]) -> f64 {
    at.get(i).copied().flatten().unwrap_or(f64::NAN)
}

/// How many steps of [`AWAY_STEP_M`] the distances from `from` to `to` are.
fn steps_between(from: f64, to: f64, step: f64) -> u32 {
    let count = ((to.max(from) - from.min(to)) / step).ceil();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a distance in metres on a map, far inside u32"
    )]
    let steps = if count.is_finite() && count > 0.0 {
        count as u32
    } else {
        0
    };
    steps
}

/// The `k`th distance to try, nearest to `own` first: the own one, then one step nearer the road, one further, and so
/// on.
fn try_away(own: f64, k: u32) -> f64 {
    if k == 0 {
        return own;
    }
    let step = AWAY_STEP_M * f64::from(k.div_ceil(2));
    if k.is_multiple_of(2) {
        own + step
    } else {
        own - step
    }
}

/// What `house` wants of the front, or `None` when its wish is no number or the front no line.
fn want_of(house: &RowHouse, front: &Front, space: &Space) -> Option<Want> {
    if !(house.along_m.is_finite() && house.away_m.is_finite()) {
        return None;
    }
    let at_m = front.foot(house.along_m)?;
    let (point, dir) = front.at(at_m)?;
    let n = front.normal(dir);
    let edge = (
        point.0 + n.0 * front.half_m(),
        point.1 + n.1 * front.half_m(),
    );
    // the real building, its side nearest to the road counting as the one along it
    let span = house.wall.along.0.hypot(house.wall.along.1);
    let unit = if span > 0.0 && span.is_finite() {
        (house.wall.along.0 / span, house.wall.along.1 / span)
    } else {
        dir
    };
    let along_nearer = dot(unit, dir).abs() >= dot(unit, n).abs();
    let (a, b) = (house.wall.half.0.abs(), house.wall.half.1.abs());
    let wall = Rect {
        centre: edge,
        along: dir,
        half: if along_nearer { (a, b) } else { (b, a) },
    };
    let turn = best_yaw(house.shape, edge, &wall, Some((-n.0, -n.1)), None, space);
    let across = footprint(house.shape, edge, turn);
    Some(Want {
        at_m,
        half_m: extent(&across, dir),
        turn: turn - angle(dir),
        away_m: house.away_m.clamp(front.away_min_m(), AWAY_MAX_M),
    })
}

/// How far a rectangle reaches along the unit `axis`.
fn extent(rect: &Rect, axis: Point) -> f64 {
    let span = rect.along.0.hypot(rect.along.1);
    let (ux, uy) = if span > 0.0 && span.is_finite() {
        (rect.along.0 / span, rect.along.1 / span)
    } else {
        (1.0, 0.0)
    };
    rect.half.0.max(0.0) * dot((ux, uy), axis).abs()
        + rect.half.1.max(0.0) * dot((-uy, ux), axis).abs()
}

/// The direction of a unit vector as an angle in radians, clockwise from north.
fn angle(dir: Point) -> f64 {
    dir.1.atan2(dir.0)
}

/// The part of the front nearest to `at_m`: 0 for a place inside it.
fn nearest_part(parts: &[(f64, f64)], at_m: f64) -> usize {
    let mut best = (f64::INFINITY, 0_usize);
    for (i, &(from, to)) in parts.iter().enumerate() {
        let distance = if at_m < from {
            from - at_m
        } else if at_m > to {
            at_m - to
        } else {
            0.0
        };
        if distance < best.0 {
            best = (distance, i);
        }
    }
    best.1
}

/// The parts of the front, nearest to `at_m` first.
fn nearest_parts(parts: &[(f64, f64)], at_m: f64) -> Vec<usize> {
    let mut order: Vec<(f64, usize)> = parts
        .iter()
        .enumerate()
        .map(|(i, &(from, to))| {
            let distance = if at_m < from {
                from - at_m
            } else if at_m > to {
                at_m - to
            } else {
                0.0
            };
            (distance, i)
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    order.into_iter().map(|(_, i)| i).collect()
}

/// The order of reality inside a part: by the wish, then by what is more worth keeping, then by the sizes, then by the
/// index. Two houses that agree in all of it are the same house for the row, so their order changes nothing.
fn order_of(a: usize, b: usize, wants: &[Option<Want>], houses: &[RowHouse]) -> std::cmp::Ordering {
    let key = |i: usize| {
        let want = wants.get(i).and_then(|want| want.as_ref());
        let house = houses.get(i);
        (
            want.map_or(f64::NAN, |want| want.at_m),
            house.map_or(0.0, |house| house.worth),
            want.map_or(0.0, |want| want.half_m),
            house.map_or(0.0, |house| house.away_m),
            house.map_or(0.0, |house| house.shape.rect.half.0),
            house.map_or(0.0, |house| house.shape.rect.half.1),
        )
    };
    let (one, other) = (key(a), key(b));
    one.0
        .total_cmp(&other.0)
        .then_with(|| other.1.total_cmp(&one.1))
        .then_with(|| one.2.total_cmp(&other.2))
        .then_with(|| one.3.total_cmp(&other.3))
        .then_with(|| one.4.total_cmp(&other.4))
        .then_with(|| one.5.total_cmp(&other.5))
        .then_with(|| a.cmp(&b))
}

/// The order in which two houses go when only one of them can stay: the least worth first, then the smaller, then the
/// one that stands nearer the road, then the index.
fn worth_order(
    a: usize,
    b: usize,
    wants: &[Option<Want>],
    houses: &[RowHouse],
) -> std::cmp::Ordering {
    let key = |i: usize| {
        let want = wants.get(i).and_then(|want| want.as_ref());
        let house = houses.get(i);
        (
            house.map_or(0.0, |house| house.worth),
            want.map_or(0.0, |want| want.half_m),
            house.map_or(0.0, |house| house.away_m),
            house.map_or(0.0, |house| house.shape.rect.half.0),
            house.map_or(0.0, |house| house.shape.rect.half.1),
        )
    };
    let (one, other) = (key(a), key(b));
    one.0
        .total_cmp(&other.0)
        .then_with(|| one.1.total_cmp(&other.1))
        .then_with(|| one.2.total_cmp(&other.2))
        .then_with(|| one.3.total_cmp(&other.3))
        .then_with(|| one.4.total_cmp(&other.4))
        .then_with(|| a.cmp(&b))
}

/// The least room between the neighbours of a part.
fn pair_gaps(list: &[usize], houses: &[RowHouse]) -> Vec<f64> {
    list.windows(2)
        .map(|pair| match (pair.first(), pair.get(1)) {
            (Some(&a), Some(&b)) => {
                let both = houses.get(a).is_some_and(|one| one.row_house)
                    && houses.get(b).is_some_and(|one| one.row_house);
                if both { 0.0 } else { GAP_M }
            }
            _ => GAP_M,
        })
        .collect()
}

/// The items of `places` for the houses of a part.
fn items_of(list: &[usize], wants: &[Option<Want>], houses: &[RowHouse]) -> Vec<RowItem> {
    list.iter()
        .filter_map(|&i| {
            let want = wants.get(i).and_then(|want| want.as_ref())?;
            let house = houses.get(i)?;
            Some(RowItem {
                wish_m: want.at_m,
                half_m: want.half_m,
                worth: house.worth,
                row_house: house.row_house,
            })
        })
        .collect()
}

/// The first pair of a part that stands nearer to each other than its gap asks, with how much is missing.
fn too_near(
    list: &[usize],
    found: &[f64],
    houses: &[RowHouse],
    wants: &[Option<Want>],
    front: &Front,
) -> Option<(usize, f64)> {
    for (k, pair) in list.windows(2).enumerate() {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let (Some(one), Some(other)) = (houses.get(a), houses.get(b)) else {
            continue;
        };
        let (Some(want_a), Some(want_b)) = (
            wants.get(a).and_then(|w| w.as_ref()),
            wants.get(b).and_then(|w| w.as_ref()),
        ) else {
            continue;
        };
        let (Some(&place_a), Some(&place_b)) = (found.get(k), found.get(k + 1)) else {
            continue;
        };
        let (Some(first), Some(second)) = (
            stand_of(one, front, want_a, place_a, want_a.away_m),
            stand_of(other, front, want_b, place_b, want_b.away_m),
        ) else {
            continue;
        };
        let asked = if one.row_house && other.row_house {
            0.0
        } else {
            GAP_M
        };
        let real = gap_m(&first.rect, &second.rect);
        if real < asked - LEFT_M {
            return Some((k, (asked - real).max(0.25)));
        }
    }
    None
}

/// The gap between two rectangles in map metres: 0 when they touch or one holds the other.
fn gap_m(a: &Rect, b: &Rect) -> f64 {
    if push(a, b, 0.0).is_some() {
        return 0.0;
    }
    let mut least = f64::INFINITY;
    for corner in a.corners() {
        least = least.min(b.distance(corner));
    }
    for corner in b.corners() {
        least = least.min(a.distance(corner));
    }
    least
}

/// Where `house` stands at `at_m` on the front with its wall `away_m` from the edge of the road.
fn stand_of(house: &RowHouse, front: &Front, want: &Want, at_m: f64, away_m: f64) -> Option<Stand> {
    let (point, dir) = front.at(at_m)?;
    let n = front.normal(dir);
    let yaw = angle(dir) + want.turn;
    let across = extent(&footprint(house.shape, point, yaw), n);
    let edge = (
        point.0 + n.0 * front.half_m(),
        point.1 + n.1 * front.half_m(),
    );
    let centre = (
        edge.0 + n.0 * (away_m + across),
        edge.1 + n.1 * (away_m + across),
    );
    Some(Stand {
        centre,
        yaw,
        rect: footprint(house.shape, centre, yaw),
        at_m,
        away_m,
    })
}

/// Whether the house may stand there: nothing of the map within its distance, nothing of its own row either, the ground
/// before its doors free of that row both ways, and its middle on this side of every road.
fn free(
    stand: &Stand,
    house: &RowHouse,
    front: &Front,
    space: &Space,
    placed: &[(Rect, bool)],
    doors: &[Rect],
) -> bool {
    if space
        .conflicts(&stand.rect, house.row_house)
        .iter()
        .any(|&(amount, _)| amount > LEFT_M)
    {
        return false;
    }
    let own = fronts(house.shape, stand.centre, stand.yaw);
    for &(other, other_row) in placed {
        // two row houses keep nothing from each other, any other pair keeps its distance
        let gap = if house.row_house && other_row {
            0.0
        } else {
            GAP_M
        };
        if push(&stand.rect, &other, gap).is_some_and(|(amount, _)| amount > LEFT_M) {
            return false;
        }
        if own.iter().any(|door| push(door, &other, 0.0).is_some())
            || doors
                .iter()
                .any(|door| push(door, &stand.rect, 0.0).is_some())
        {
            return false;
        }
    }
    let Some((point, dir)) = front.at(stand.at_m) else {
        return false;
    };
    let n = front.normal(dir);
    let edge = (
        point.0 + n.0 * front.half_m(),
        point.1 + n.1 * front.half_m(),
    );
    !space.crosses_road(edge, stand.centre)
}
