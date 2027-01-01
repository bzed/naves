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

use std::collections::{BTreeSet, VecDeque};
use std::f64::consts::PI;

use super::Shape;
use super::face::{angle, best_yaw, footprint, fronts};
use super::sides::SideId;
use super::space::{Obstacle, Space, radius};
use super::spread::{LEFT_M, OVERLAP_M2};
use super::stage::REACH_M;
use crate::catalog::Family;
use crate::flat::{Point, Rect, dot, overlap_area, push};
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
pub(super) const AWAY_MAX_M: f64 = 10.0;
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
    /// The points of the centre line as built, run after run, in the direction of the stretch.
    line: Vec<Point>,
    /// The points of the planned line the samples of `line` were carried over from.
    plan: Vec<Point>,
    /// How far along the front each of them lies, ascending. Within a run it is the length as built; across a hole the
    /// planned line's length stands in, so that a hole is a stretch of the front where nothing was built and no house
    /// stands.
    run: Vec<f64>,
    /// Where on the planned stretch each of them lies, ascending.
    planned: Vec<f64>,
    /// The runs of samples that were built without a hole between them, as ranges of indices into `line`.
    runs: Vec<(usize, usize)>,
    /// Half the width of the road as built, in map metres.
    half_m: f64,
    /// Whether the road is a main one, which a house keeps further from.
    main: bool,
    /// Whether the houses stand on its left side in the direction of the stretch.
    left: bool,
    /// The free parts of the front, as running lengths, ascending and apart.
    parts: Vec<(f64, f64)>,
    /// The ends of the front where the road ends, which a house may stand round ([`front_of_one`]).
    ends: Vec<RoadEnd>,
}

/// An end of a front where the road ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RoadEnd {
    /// Its place along the front.
    pub at_m: f64,
    /// Where the line as built ends.
    at: Point,
    /// The unit direction of the front there.
    dir: Point,
    /// The unit direction in which the road would go on: the one of the front at its last point, against it at its first.
    out: Point,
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

    /// The runs of the centre line as built.
    pub(super) fn runs(&self) -> impl Iterator<Item = &[Point]> {
        (self.runs.iter()).filter_map(|&(from, to)| self.line.get(from..to))
    }

    /// The ends of the front where the road ends.
    pub(super) fn ends(&self) -> &[RoadEnd] {
        &self.ends
    }

    /// How far round `end` the place `wish` lies, as an angle from the side the houses stand on: 0 beside the road, a
    /// quarter turn straight before its end, half a turn on the other side.
    pub(super) fn angle_round(&self, end: &RoadEnd, wish: Point) -> f64 {
        let way = (wish.0 - end.at.0, wish.1 - end.at.1);
        let beside = self.normal(end.dir);
        dot(way, end.out).atan2(dot(way, beside)).clamp(0.0, PI)
    }

    /// How long the front is, in map metres.
    #[must_use]
    pub fn length_m(&self) -> f64 {
        self.run.last().copied().unwrap_or(0.0)
    }

    /// How far the road was moved at the foot `along_m` of the planned stretch, in map metres: the built point less the
    /// planned one, so that what stands beside the road as planned stands beside the road as built.
    ///
    /// The place is read the way [`Front::foot`] reads it: of the runs the one nearest to `along_m` answers, and the
    /// points of both lines are taken at the same share of their run. `None` when `along_m` is no number.
    #[must_use]
    pub fn moved(&self, along_m: f64) -> Option<Point> {
        if !along_m.is_finite() {
            return None;
        }
        let mut best: Option<(f64, Point, Point)> = None;
        for &(from, to) in &self.runs {
            let last = to.checked_sub(1)?;
            let (Some(&first), Some(&end)) = (self.planned.get(from), self.planned.get(last))
            else {
                continue;
            };
            let asked = along_m.clamp(first, end);
            let mut i = from;
            while i < last {
                let (Some(&p0), Some(&p1)) = (self.planned.get(i), self.planned.get(i + 1)) else {
                    break;
                };
                if p1 >= asked || i + 1 == last {
                    let share = if p1 > p0 {
                        ((asked - p0) / (p1 - p0)).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let (Some(&built_0), Some(&built_1)) = (self.line.get(i), self.line.get(i + 1))
                    else {
                        break;
                    };
                    let (Some(&plan_0), Some(&plan_1)) = (self.plan.get(i), self.plan.get(i + 1))
                    else {
                        break;
                    };
                    let built = (
                        built_0.0 + share * (built_1.0 - built_0.0),
                        built_0.1 + share * (built_1.1 - built_0.1),
                    );
                    let planned = (
                        plan_0.0 + share * (plan_1.0 - plan_0.0),
                        plan_0.1 + share * (plan_1.1 - plan_0.1),
                    );
                    let distance = (asked - along_m).abs();
                    if best.is_none_or(|(least, ..)| distance < least) {
                        best = Some((distance, built, planned));
                    }
                    break;
                }
                i += 1;
            }
        }
        best.map(|(_, built, planned)| (built.0 - planned.0, built.1 - planned.1))
    }

    /// Whether `at_m` lies on a run of the front, that is beside a place where the road was built, and neither in a hole
    /// between two runs nor beyond its ends.
    #[must_use]
    pub(super) fn on_a_run(&self, at_m: f64) -> bool {
        self.runs.iter().any(|&(from, to)| {
            let last = to.saturating_sub(1);
            match (self.run.get(from), self.run.get(last)) {
                (Some(&a), Some(&b)) => at_m >= a - 1e-9 && at_m <= b + 1e-9,
                _ => false,
            }
        })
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
    /// front has no line or the place is no number.
    ///
    /// The place is taken from the run nearest to it on the planned line: the samples of a run are places on the planned
    /// stretch as much as on the front, so a place between two of them lies between two places along the front. A place
    /// inside a hole, or before or after the front, takes the nearer end of the run that is nearest to it, and so do the
    /// places of a stretch that was built in pieces: the house goes to the piece nearest to where it belongs.
    #[must_use]
    pub fn foot(&self, along_m: f64) -> Option<f64> {
        if !along_m.is_finite() {
            return None;
        }
        let mut best: Option<(f64, f64)> = None;
        for &(from, to) in &self.runs {
            let (Some(&first), Some(&last)) =
                (self.planned.get(from), self.planned.get(to.checked_sub(1)?))
            else {
                continue;
            };
            let asked = along_m.clamp(first, last);
            let Some(at) = self.place_in(from, to, asked) else {
                continue;
            };
            let distance = (asked - along_m).abs();
            if best.is_none_or(|(least, _)| distance < least) {
                best = Some((distance, at));
            }
        }
        best.map(|(_, at)| at)
    }

    /// The point of the front at `at_m` along it, and the unit direction of the road there.
    ///
    /// Only a run has points: a place in a hole takes the nearer end of the run nearest to it, so that no house stands
    /// where nothing was built.
    fn at(&self, at_m: f64) -> Option<(Point, Point)> {
        if !at_m.is_finite() {
            return None;
        }
        let mut best: Option<(f64, Point, Point)> = None;
        for &(from, to) in &self.runs {
            let (Some(first), Some(last)) = (self.run.get(from), self.run.get(to.checked_sub(1)?))
            else {
                continue;
            };
            let asked = at_m.clamp(*first, *last);
            let Some((point, dir)) = along(&self.line, &self.run, from, to, asked) else {
                continue;
            };
            let distance = (asked - at_m).abs();
            if best.is_none_or(|(least, ..)| distance < least) {
                best = Some((distance, point, dir));
            }
        }
        best.map(|(_, point, dir)| (point, dir))
    }

    /// Where a place of the planned stretch between the first and the last sample of the run `from..to` lies along the
    /// front.
    fn place_in(&self, from: usize, to: usize, planned: f64) -> Option<f64> {
        let last = to.checked_sub(1)?;
        let mut i = from;
        while i < last {
            let (Some(&p0), Some(&p1)) = (self.planned.get(i), self.planned.get(i + 1)) else {
                return None;
            };
            if p1 >= planned {
                let (Some(&r0), Some(&r1)) = (self.run.get(i), self.run.get(i + 1)) else {
                    return None;
                };
                let share = if p1 > p0 {
                    ((planned - p0) / (p1 - p0)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                return Some(r0 + share * (r1 - r0));
            }
            i += 1;
        }
        self.run.get(last).copied()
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

/// The point of the front at `s` along it within the run `from..to`, and the unit direction of the road there.
fn along(line: &[Point], run: &[f64], from: usize, to: usize, s: f64) -> Option<(Point, Point)> {
    let last = to.checked_sub(1)?;
    let mut i = from;
    while i < last {
        let (Some(&r0), Some(&r1)) = (run.get(i), run.get(i + 1)) else {
            return None;
        };
        if r1 >= s || i + 1 == last {
            let (Some(&a), Some(&b)) = (line.get(i), line.get(i + 1)) else {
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
            return Some(((a.0 + share * dx, a.1 + share * dy), dir));
        }
        i += 1;
    }
    None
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
/// The samples that follow one another are kept as the runs of the front, and every run is followed: a stretch that was
/// built in two pieces has a run in each of them. A sample without a built line ends the run before it and leaves no
/// sample of its own, so a hole in the built line is a stretch of the front where nothing was built. A sample whose
/// built point does not lie further on than the one before it ends the run as well, and one that lies a step forward
/// after a jump starts a new one; a sample that stays on the same built point, as at a corner where the plans share it,
/// is left out and does not end the run.
///
/// The free parts are the ground where a row of houses has room: along each run in steps of half a metre a probe half a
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
    let mut front = line_of(side, stretch, followers)?;
    front.parts = free_parts(&front, space);
    Some(front)
}

/// The side of `stretch` as it was built for a building that stands at the road by itself and in no row: [`front`]
/// without the free parts, which only a row asks for, and with the ends where the road ends. `free` says of the start and
/// of the end of the stretch whether no other road goes on there. An end that was not built within 4 m is none.
#[must_use]
pub(super) fn front_of_one(
    side: &SideId,
    stretch: &Stretch,
    followers: &Followers,
    free: (bool, bool),
) -> Option<Front> {
    let mut front = line_of(side, stretch, followers)?;
    let total = lengths(&stretch.points).last().copied()?;
    let first = front.planned.first().copied()?;
    let last = front.planned.last().copied()?;
    if free.0 && first <= 2.0 * SAMPLE_M {
        let (at, dir) = front.at(0.0)?;
        front.ends.push(RoadEnd {
            at_m: 0.0,
            at,
            dir,
            out: (-dir.0, -dir.1),
        });
    }
    if free.1 && total - last <= 2.0 * SAMPLE_M {
        let at_m = front.length_m();
        let (at, dir) = front.at(at_m)?;
        front.ends.push(RoadEnd {
            at_m,
            at,
            dir,
            out: dir,
        });
    }
    Some(front)
}

/// The line of the side of `stretch` as it was built, without the free parts of it.
fn line_of(side: &SideId, stretch: &Stretch, followers: &Followers) -> Option<Front> {
    let carried = carry(stretch, followers)?;
    let front = Front {
        line: carried.line,
        plan: carried.plan,
        run: carried.run,
        planned: carried.planned,
        runs: carried.runs,
        half_m: carried.half_m,
        main: carried.main || matches!(stretch.family, Family::Asf1 | Family::Asf2),
        left: side.left,
        parts: Vec::new(),
        ends: Vec::new(),
    };
    (!front.runs.is_empty() && front.length_m() > 0.0).then_some(front)
}

/// The samples of `stretch` that a built line follows, run after run.
struct Carried {
    line: Vec<Point>,
    plan: Vec<Point>,
    run: Vec<f64>,
    planned: Vec<f64>,
    runs: Vec<(usize, usize)>,
    half_m: f64,
    main: bool,
}

/// The samples of `stretch` that the built line follows, run after run.
fn carry(stretch: &Stretch, followers: &Followers) -> Option<Carried> {
    let planned_run = lengths(&stretch.points);
    let total = planned_run.last().copied()?;
    if stretch.points.len() < 2 || total <= 0.0 || !total.is_finite() {
        return None;
    }
    let mut carried = Carried {
        line: Vec::new(),
        plan: Vec::new(),
        run: Vec::new(),
        planned: Vec::new(),
        runs: Vec::new(),
        half_m: 0.0,
        main: false,
    };
    let mut last: Option<Point> = None;
    let mut open: Option<usize> = None;
    let mut walked = 0.0;
    while walked <= total + 1e-9 {
        let s = walked.min(total);
        walked += SAMPLE_M;
        let Some((at, dir)) = along(&stretch.points, &planned_run, 0, stretch.points.len(), s)
        else {
            continue;
        };
        let Some((point, half_m, main)) = follow(followers, at, dir) else {
            end_run(&mut carried, &mut open);
            last = None;
            continue;
        };
        if let Some(before) = last {
            let step = (point.0 - before.0, point.1 - before.1);
            let span = step.0.hypot(step.1);
            let on = dot(step, dir);
            if on <= 0.0 {
                if span <= JUMP * SAMPLE_M {
                    // the same built point again, as at a corner where the plans share it: left out, the run goes on
                    continue;
                }
                // it runs back: not followed, and what came before it ends here
                end_run(&mut carried, &mut open);
                last = None;
                continue;
            }
            if span > JUMP * SAMPLE_M {
                // a step forward across a gap: the run before it ends here and a new one starts
                end_run(&mut carried, &mut open);
            }
        }
        push_sample(&mut carried, &mut open, s, at, point, half_m, main);
        last = Some(point);
    }
    end_run(&mut carried, &mut open);
    (!carried.runs.is_empty()).then_some(carried)
}

/// The built point beside a sample of the planned line, with the half width and the kind of the line it was built from.
fn follow(followers: &Followers, at: Point, dir: Point) -> Option<(Point, f64, bool)> {
    let course = followers.course_near(at, CARRY_M, dir, PARALLEL)?;
    let point = followers.built_beside(course.line(), at, CARRY_M)?;
    Some((point, course.half_m, course.main))
}

/// Adds a sample to the run that is open, or opens one for it.
fn push_sample(
    carried: &mut Carried,
    open: &mut Option<usize>,
    planned: f64,
    planned_point: Point,
    point: Point,
    half_m: f64,
    main: bool,
) {
    let before = carried.run.last().copied().unwrap_or(0.0);
    let step = if open.is_some() {
        carried
            .line
            .last()
            .copied()
            .map_or(0.0, |a| (point.0 - a.0).hypot(point.1 - a.1))
    } else {
        // across a hole the planned line's length stands in, so that the hole has a length and no house in it
        carried
            .planned
            .last()
            .map_or(0.0, |&p| (planned - p).max(0.0))
    };
    if open.is_none() {
        *open = Some(carried.line.len());
    }
    if carried.line.is_empty() {
        carried.half_m = half_m;
        carried.main = main;
    } else {
        carried.main |= main;
    }
    carried.run.push(before + step);
    carried.line.push(point);
    carried.plan.push(planned_point);
    carried.planned.push(planned);
}

/// Ends the run that is open, keeping it when it is long enough to be a piece of a front.
fn end_run(carried: &mut Carried, open: &mut Option<usize>) {
    let Some(from) = open.take() else {
        return;
    };
    if carried.line.len().saturating_sub(from) >= 2 {
        carried.runs.push((from, carried.line.len()));
    } else {
        // a run of one sample says nothing of a line, and its point on the planned line goes with the rest of it
        carried.line.truncate(from);
        carried.run.truncate(from);
        carried.plan.truncate(from);
        carried.planned.truncate(from);
    }
}

/// The free parts of the front: where the probe of a house stands in nothing.
fn free_parts(front: &Front, space: &Space) -> Vec<(f64, f64)> {
    let half = PROBE_W_M / 2.0;
    let mut parts: Vec<(f64, f64)> = Vec::new();
    for &(from, to) in &front.runs {
        let (Some(&first), Some(&last)) =
            (front.run.get(from), front.run.get(to.saturating_sub(1)))
        else {
            continue;
        };
        let mut open: Option<f64> = None;
        let mut s = first;
        while s <= last + 1e-9 {
            let at = s.min(last);
            let blocked = front.probe(at).is_none_or(|probe| {
                space
                    .conflicts(&probe, false)
                    .iter()
                    .any(|&(amount, _)| amount > LEFT_M)
            });
            match (blocked, open) {
                (false, None) => open = Some((at - half).max(first)),
                (true, Some(begun)) => {
                    parts.push((begun, (at - PROBE_STEP_M + half).min(last)));
                    open = None;
                }
                (false, Some(_)) | (true, None) => {}
            }
            s += PROBE_STEP_M;
        }
        if let Some(begun) = open {
            parts.push((begun, last));
        }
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

/// Why a house has no place in a row (design 6.7, step 2), for the caller to decide what to try next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoStand {
    /// Its wish, its distance to the road or its worth is no number.
    NotANumber,
    /// There is no free part of the front within reach of its wish.
    NoPart,
    /// Its part is too short for all of its houses, or the others push it too far from its wish.
    PartFull,
    /// The curve pulls its rectangle into its neighbour's, and the part is full even with the gap widened.
    Curve,
    /// Something of the map or of the row stands in the way, with what it is.
    Taken(BTreeSet<Obstacle>),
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
/// a curve turns with the road. Its wish is carried over to the front, and it goes to the part of the front nearest to
/// it when that part lies within [`REACH_M`] of its wish; a house whose nearest part lies further off has no place.
/// Nobody is pushed further than that from its wish inside a part either: the house furthest off gives way.
/// A part that is too short for all of its houses gives its least worth to the nearest part with room — within the same
/// reach, and only to a part it has not been in — else it is dropped, and the order of reality holds within a part and
/// not across the holes of a front. Two houses nearer to each other than their gap (a curve pulls them together) are
/// held apart by widening that gap before one of them goes.
///
/// The distance to the road is the real one, held between 2 and 10 m (3 and 10 at a main road) and evened out among the
/// neighbours of a part, unless the real ones differ by more than 5 m; it is the same distance for the check of the gaps
/// and for the place. A house that finds no room at its distance is tried one metre nearer and one further in turn, as
/// far as the bounds allow, and dropped when nothing is free. The ground before its doors stays free of the row, and no
/// house has its middle across a road. Of two houses competing for the same ground the one with more worth goes first.
/// Ties go by the index, and the result does not depend on the order of `houses`.
#[must_use]
pub fn row(houses: &[RowHouse], front: &Front, space: &Space) -> Vec<Result<Stand, NoStand>> {
    let wants: Vec<Result<Want, NoStand>> = houses
        .iter()
        .map(|house| want_of(house, front, space))
        .collect();
    let mut out: Vec<Result<Stand, NoStand>> = wants
        .iter()
        .map(|want| match want {
            Err(why) => Err(why.clone()),
            Ok(_) => Err(NoStand::NoPart),
        })
        .collect();
    let parts = front.parts();
    if parts.is_empty() || front.length_m() <= 0.0 {
        return out;
    }
    let along = along_of(&wants, houses, front, parts);
    for (i, why) in along.why.iter().enumerate() {
        if let (Some(why), Some(slot)) = (why, out.get_mut(i)) {
            *slot = Err(why.clone());
        }
    }
    seat(houses, &wants, front, space, &along, &mut out);
    out
}

/// What a part of the front holds: where each of its houses stands along it and how far from the road.
struct Along {
    /// Where each house stands along the front, where it has a place.
    at: Vec<Option<f64>>,
    /// The distance to the road each house of a part settled on.
    away: Vec<Option<f64>>,
    /// The houses of each part, in the order of reality.
    standing: Vec<Vec<usize>>,
    /// Why a house has no place, where it has none.
    why: Vec<Option<NoStand>>,
}

/// Steps 2 and 3 of the row: the part each house belongs to and where it stands along it.
///
/// A house goes to the part nearest to its wish when that part lies within [`REACH_M`] of it. A part that cannot hold
/// all of its houses gives its least worth to the nearest part with room — within the same reach — which is then solved
/// again, and when no part has room the house goes. Every round either drops a house or hands one to a part it has not
/// been in, so the work ends: the rounds are bounded by the houses times the parts.
fn along_of(
    wants: &[Result<Want, NoStand>],
    houses: &[RowHouse],
    front: &Front,
    parts: &[(f64, f64)],
) -> Along {
    let mut along = Along {
        at: vec![None; houses.len()],
        away: vec![None; houses.len()],
        standing: vec![Vec::new(); parts.len()],
        why: vec![None; houses.len()],
    };
    for (i, want) in wants.iter().enumerate() {
        let Ok(want) = want else { continue };
        let nearest = nearest_parts(parts, want.at_m);
        let Some(&part) = nearest.first() else {
            continue;
        };
        let Some(&(from, to)) = parts.get(part) else {
            continue;
        };
        if distance_to(from, to, want.at_m) > REACH_M {
            if let Some(slot) = along.why.get_mut(i) {
                *slot = Some(NoStand::NoPart);
            }
            continue;
        }
        if let Some(list) = along.standing.get_mut(part) {
            list.push(i);
        }
    }
    for list in &mut along.standing {
        list.sort_by(|&a, &b| order_of(a, b, wants, houses));
    }
    let mut tried: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); houses.len()];
    let bound = houses
        .len()
        .saturating_mul(parts.len())
        .saturating_mul(2)
        .saturating_add(parts.len())
        .saturating_add(16);
    let mut rounds = 0_usize;
    let mut todo: VecDeque<usize> = (0..parts.len()).collect();
    while let Some(p) = todo.pop_front() {
        rounds += 1;
        if rounds > bound {
            break;
        }
        let Some(&(from, to)) = parts.get(p) else {
            continue;
        };
        let mut list = along.standing.get(p).cloned().unwrap_or_default();
        if list.is_empty() {
            continue;
        }
        match solution(&list, wants, houses, front, from, to) {
            Ok((found, away)) => {
                for (k, &i) in list.iter().enumerate() {
                    if let (Some(slot), Some(place)) = (along.at.get_mut(i), found.get(k)) {
                        *slot = Some(*place);
                    }
                    if let (Some(slot), Some(value)) = (along.away.get_mut(i), away.get(k)) {
                        *slot = Some(*value);
                    }
                }
            }
            Err((least, why)) => {
                list.retain(|&i| i != least);
                if let Some(slot) = along.standing.get_mut(p) {
                    *slot = list;
                }
                no_place(&mut along, least, why);
                if let Some(slot) = tried.get_mut(least) {
                    let _ = slot.insert(p);
                }
                if let Some(other) =
                    hand_on(least, wants, houses, front, parts, &mut along, &mut tried)
                {
                    todo.push_back(other);
                }
                todo.push_back(p);
            }
        }
    }
    along
}

/// Takes the place of a house away: it has none now, and `why` says what it was.
fn no_place(along: &mut Along, i: usize, why: NoStand) {
    if let Some(slot) = along.at.get_mut(i) {
        *slot = None;
    }
    if let Some(slot) = along.away.get_mut(i) {
        *slot = None;
    }
    if let Some(slot) = along.why.get_mut(i) {
        *slot = Some(why);
    }
}

/// Hands the house `least` on to the nearest part with room within the reach of its wish that it has not been in yet,
/// and gives that part back so that it is solved again. `None` when no part takes it: it stays without a place.
fn hand_on(
    least: usize,
    wants: &[Result<Want, NoStand>],
    houses: &[RowHouse],
    front: &Front,
    parts: &[(f64, f64)],
    along: &mut Along,
    tried: &mut [BTreeSet<usize>],
) -> Option<usize> {
    let wish = want_at(least, wants).map_or(0.0, |want| want.at_m);
    for other in nearest_parts(parts, wish) {
        let Some(&(from, to)) = parts.get(other) else {
            continue;
        };
        // the parts come nearest first: past the reach none of them is near enough
        if distance_to(from, to, wish) > REACH_M {
            return None;
        }
        if tried.get(least).is_some_and(|seen| seen.contains(&other)) {
            continue;
        }
        let mut moved = along.standing.get(other).cloned().unwrap_or_default();
        moved.push(least);
        moved.sort_by(|&a, &b| order_of(a, b, wants, houses));
        if solution(&moved, wants, houses, front, from, to).is_ok() {
            if let Some(slot) = along.standing.get_mut(other) {
                *slot = moved;
            }
            if let Some(slot) = along.why.get_mut(least) {
                *slot = None;
            }
            if let Some(slot) = tried.get_mut(least) {
                let _ = slot.insert(other);
            }
            return Some(other);
        }
    }
    None
}

/// The places of one part and the distances to the road its houses settled on, or the house it loses and why.
///
/// The part is solved with the usual gaps and with the distances evened out among its houses. Two houses that stand
/// nearer to each other than their gap — a curve pulls the rectangles of a row together — are told apart by widening
/// that pair's gap by what is missing, at the least a quarter of a metre, and solving the part again. When the part is
/// full even then, the one with the less worth of the two goes. A house that the others push further than [`REACH_M`]
/// from its wish goes too, the furthest first. Each round widens a gap within a part of finite length,
/// so the work ends.
fn solution(
    list: &[usize],
    wants: &[Result<Want, NoStand>],
    houses: &[RowHouse],
    front: &Front,
    from: f64,
    to: f64,
) -> Result<(Vec<f64>, Vec<f64>), (usize, NoStand)> {
    let away = even_out(list, houses, front);
    let mut room = pair_gaps(list, houses);
    let mut tries = 0_usize;
    let full = |why: NoStand| {
        list.iter()
            .copied()
            .min_by(|&a, &b| worth_order(a, b, wants, houses))
            .map_or((0, why.clone()), |least| (least, why))
    };
    loop {
        tries += 1;
        if tries > list.len().saturating_mul(8).saturating_add(8) {
            return Err(full(NoStand::PartFull));
        }
        let items = items_of(list, wants, houses);
        let Some(found) = places(&items, &room, from, to) else {
            return Err(full(NoStand::PartFull));
        };
        let Some((k, more)) = too_near(list, &found, houses, wants, &away, front) else {
            // a crowd may push a house further along the part than it may go: the one furthest off gives way
            let furthest = list
                .iter()
                .zip(&found)
                .filter_map(|(&i, at)| Some((i, (at - want_at(i, wants)?.at_m).abs())))
                .filter(|&(_, off)| off > REACH_M + 1e-9)
                .max_by(|a, b| {
                    a.1.total_cmp(&b.1)
                        .then_with(|| order_of(b.0, a.0, wants, houses))
                });
            return match furthest {
                Some((i, _)) => Err((i, NoStand::PartFull)),
                None => Ok((found, away)),
            };
        };
        // a wider front answers only in part on a curve: the chord of a bend grows with less than the front does, so
        // the gap is widened by a quarter each round on top of what is missing
        let mut wider = room.clone();
        if let Some(gap) = wider.get_mut(k) {
            *gap = (*gap + more).max(*gap * 1.25);
        }
        if places(&items, &wider, from, to).is_some() {
            room = wider;
        } else {
            // of the pair that cannot be kept apart, the one with the less worth goes
            let pair = [list.get(k), list.get(k.saturating_add(1))]
                .into_iter()
                .flatten()
                .copied()
                .min_by(|&a, &b| worth_order(a, b, wants, houses));
            return Err(match pair {
                Some(least) => (least, NoStand::Curve),
                None => full(NoStand::PartFull),
            });
        }
    }
}

/// What `i` wants of the front, when its wish is a number and the front has a line there.
fn want_at(i: usize, wants: &[Result<Want, NoStand>]) -> Option<&Want> {
    wants.get(i).and_then(|want| want.as_ref().ok())
}

/// Steps 4 to 6 of the row: the distance to the road, the ground before the doors and the obstacles.
///
/// The houses go in the order of their worth, the one with more worth first, and within the same worth in the order of
/// the row. The distance is the one the part settled on, and a rectangle that finds no room is tried at the other
/// distances in steps of a metre, the nearest to its own first, as far as the bounds allow; what stands is taken into
/// the room, so that the next house keeps its distance from it and no ground before a door lies under a house of the
/// row. A house that finds nothing says what stood in its way.
fn seat(
    houses: &[RowHouse],
    wants: &[Result<Want, NoStand>],
    front: &Front,
    space: &Space,
    along: &Along,
    out: &mut [Result<Stand, NoStand>],
) {
    let steps = steps_between(front.away_min_m(), AWAY_MAX_M, AWAY_STEP_M);
    let mut order: Vec<usize> = (0..houses.len())
        .filter(|&i| along.at.get(i).is_some_and(Option::is_some))
        .collect();
    order.sort_by(|&a, &b| {
        let one = houses.get(a).map_or(0.0, |house| house.worth);
        let other = houses.get(b).map_or(0.0, |house| house.worth);
        let (Some(one_house), Some(other_house)) = (houses.get(a), houses.get(b)) else {
            return a.cmp(&b);
        };
        other
            .total_cmp(&one)
            .then_with(|| place_at(a, &along.at).total_cmp(&place_at(b, &along.at)))
            .then_with(|| by_house(one_house, other_house))
            .then_with(|| a.cmp(&b))
    });
    let mut placed: Vec<(Rect, bool)> = Vec::new();
    let mut doors: Vec<Rect> = Vec::new();
    for &i in &order {
        let (Some(house), Some(want), Some(place)) = (
            houses.get(i),
            want_at(i, wants),
            along.at.get(i).copied().flatten(),
        ) else {
            continue;
        };
        let own = along.away.get(i).copied().flatten().unwrap_or(want.away_m);
        let mut found: Option<Stand> = None;
        let mut blockers: BTreeSet<Obstacle> = BTreeSet::new();
        for k in 0..=steps.saturating_mul(2) {
            let distance = try_away(own, k, AWAY_STEP_M);
            if distance < front.away_min_m() - 1e-9 || distance > AWAY_MAX_M + 1e-9 {
                continue;
            }
            let Some(stand) = stand_of(house, front, want, place, distance) else {
                continue;
            };
            let in_the_way = in_the_way(&stand, house, front, space, &placed, &doors);
            if in_the_way.is_empty() {
                found = Some(stand);
                break;
            }
            if k == 0 {
                blockers = in_the_way;
            }
        }
        if let Some(stand) = found {
            doors.extend(fronts(house.shape, stand.centre, stand.yaw));
            placed.push((stand.rect, house.row_house));
            if let Some(slot) = out.get_mut(i) {
                *slot = Ok(stand);
            }
        } else {
            let why = if blockers.is_empty() {
                NoStand::NoPart
            } else {
                NoStand::Taken(blockers)
            };
            if let Some(slot) = out.get_mut(i) {
                *slot = Err(why);
            }
        }
    }
}

/// The place of a house along the front, for the order of the row.
fn place_at(i: usize, at: &[Option<f64>]) -> f64 {
    at.get(i).copied().flatten().unwrap_or(f64::NAN)
}

/// How many steps of [`AWAY_STEP_M`] the distances from `from` to `to` are.
pub(super) fn steps_between(from: f64, to: f64, step: f64) -> u32 {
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

/// The `k`th distance to try, nearest to `own` first: the own one, then one `step_m` nearer the road, one further, and so
/// on. Every distance within the bounds is reached when `k` runs to twice the steps between them.
pub(super) fn try_away(own: f64, k: u32, step_m: f64) -> f64 {
    if k == 0 {
        return own;
    }
    let step = step_m * f64::from(k.div_ceil(2));
    if k.is_multiple_of(2) {
        own + step
    } else {
        own - step
    }
}

/// The distance from `at_m` to the part `from..to`: 0 for a place inside it.
fn distance_to(from: f64, to: f64, at_m: f64) -> f64 {
    (from - at_m).max(at_m - to).max(0.0)
}

/// What `house` wants of the front, or why it can want nothing.
fn want_of(house: &RowHouse, front: &Front, space: &Space) -> Result<Want, NoStand> {
    if !(house.along_m.is_finite() && house.away_m.is_finite() && house.worth.is_finite()) {
        return Err(NoStand::NotANumber);
    }
    let Some((at_m, turn, away_m)) = wish_of(house, house.shape, front, space) else {
        return Err(NoStand::NoPart);
    };
    let Some((edge, dir, _)) = edge_at(front, at_m) else {
        return Err(NoStand::NoPart);
    };
    let across = footprint(house.shape, edge, turn - angle(dir));
    Ok(Want {
        at_m,
        half_m: radius(&across, dir),
        // its yaw together with the direction of the road at its wish: at the place it stands the direction of the road
        // there is taken off again, so that a house that moves along a curve turns with the road and not against it
        turn,
        away_m,
    })
}

/// The edge of the road at `at_m` of the front, the unit direction of the road there and the unit way from the edge to
/// the side the houses stand on.
fn edge_at(front: &Front, at_m: f64) -> Option<(Point, Point, Point)> {
    let (point, dir) = front.at(at_m)?;
    let n = front.normal(dir);
    Some((
        (
            point.0 + n.0 * front.half_m(),
            point.1 + n.1 * front.half_m(),
        ),
        dir,
        n,
    ))
}

/// The real building of `house` as [`best_yaw`] needs it: its side nearest to the road counting as the one along the road,
/// which runs in `dir` at `edge`.
fn wall_at(house: &RowHouse, edge: Point, dir: Point, n: Point) -> Rect {
    let span = house.wall.along.0.hypot(house.wall.along.1);
    let unit = if span > 0.0 && span.is_finite() {
        (house.wall.along.0 / span, house.wall.along.1 / span)
    } else {
        dir
    };
    let along_nearer = dot(unit, dir).abs() >= dot(unit, n).abs();
    let (a, b) = (house.wall.half.0.abs(), house.wall.half.1.abs());
    Rect {
        centre: edge,
        along: dir,
        half: if along_nearer { (a, b) } else { (b, a) },
    }
}

/// The turn of a model of `shape` for the house `house`: its yaw at the edge of the road with the real long side along
/// it, and the direction of the road there, so that at the place it stands the direction of the road there is taken off
/// again and a house that moves along a curve turns with the road.
///
/// `None` when the wish of the house is no number or the front has no line there.
fn turn_of(shape: &Shape, house: &RowHouse, front: &Front, space: &Space) -> Option<f64> {
    let at_m = front.foot(house.along_m)?;
    let (edge, dir, n) = edge_at(front, at_m)?;
    let wall = wall_at(house, edge, dir, n);
    let yaw = best_yaw(shape, edge, &wall, Some((-n.0, -n.1)), None, space);
    Some(yaw + angle(dir))
}

/// Where the house `house` would stand on the front if a model of `shape` stood for it, and how it would be turned
/// there: its foot point, its turn ([`turn_of`]) and the distance to the road it asks for, held to the bounds.
pub(super) fn wish_of(
    house: &RowHouse,
    shape: &Shape,
    front: &Front,
    space: &Space,
) -> Option<(f64, f64, f64)> {
    let at_m = front.foot(house.along_m)?;
    let turn = turn_of(shape, house, front, space)?;
    Some((
        at_m,
        turn,
        house.away_m.clamp(front.away_min_m(), AWAY_MAX_M),
    ))
}

/// The parts of the front, nearest to `at_m` first.
fn nearest_parts(parts: &[(f64, f64)], at_m: f64) -> Vec<usize> {
    let mut order: Vec<(f64, usize)> = parts
        .iter()
        .enumerate()
        .map(|(i, &(from, to))| (distance_to(from, to, at_m), i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    order.into_iter().map(|(_, i)| i).collect()
}

/// The order of two houses by what they are, for the tails of the orders below: the distance to the road, the sizes of
/// the model, the wall of the real building and whether it is a row house. Two houses that agree in all of it are the
/// same house for the row, so their order changes nothing.
fn by_house(a: &RowHouse<'_>, b: &RowHouse<'_>) -> std::cmp::Ordering {
    let (one, other) = (a.wall, b.wall);
    a.away_m
        .total_cmp(&b.away_m)
        .then_with(|| a.shape.rect.half.0.total_cmp(&b.shape.rect.half.0))
        .then_with(|| a.shape.rect.half.1.total_cmp(&b.shape.rect.half.1))
        .then_with(|| one.centre.0.total_cmp(&other.centre.0))
        .then_with(|| one.centre.1.total_cmp(&other.centre.1))
        .then_with(|| one.along.0.total_cmp(&other.along.0))
        .then_with(|| one.along.1.total_cmp(&other.along.1))
        .then_with(|| one.half.0.total_cmp(&other.half.0))
        .then_with(|| one.half.1.total_cmp(&other.half.1))
        .then_with(|| a.row_house.cmp(&b.row_house))
}

/// The order of reality inside a part: by the wish, then by what is more worth keeping, then by the sizes, then by
/// [`by_house`], then by the index.
fn order_of(
    a: usize,
    b: usize,
    wants: &[Result<Want, NoStand>],
    houses: &[RowHouse],
) -> std::cmp::Ordering {
    let key = |i: usize| {
        let want = want_at(i, wants);
        let house = houses.get(i);
        (
            // the wish of the planned stretch, not the place on the front: a foot point beyond the front or across a
            // hole takes the same place for several houses, which says nothing of their order
            house.map_or(f64::NAN, |house| house.along_m),
            house.map_or(0.0, |house| house.worth),
            want.map_or(0.0, |want| want.half_m),
        )
    };
    let (one, other) = (key(a), key(b));
    let (Some(one_house), Some(other_house)) = (houses.get(a), houses.get(b)) else {
        return a.cmp(&b);
    };
    one.0
        .total_cmp(&other.0)
        .then_with(|| other.1.total_cmp(&one.1))
        .then_with(|| one.2.total_cmp(&other.2))
        .then_with(|| by_house(one_house, other_house))
        .then_with(|| a.cmp(&b))
}

/// The order in which two houses go when only one of them can stay: the least worth first, then the smaller, then the
/// one that stands nearer the road, then the index.
fn worth_order(
    a: usize,
    b: usize,
    wants: &[Result<Want, NoStand>],
    houses: &[RowHouse],
) -> std::cmp::Ordering {
    let key = |i: usize| {
        let want = want_at(i, wants);
        (
            houses.get(i).map_or(0.0, |house| house.worth),
            want.map_or(0.0, |want| want.half_m),
        )
    };
    let (one, other) = (key(a), key(b));
    let (Some(one_house), Some(other_house)) = (houses.get(a), houses.get(b)) else {
        return a.cmp(&b);
    };
    one.0
        .total_cmp(&other.0)
        .then_with(|| one.1.total_cmp(&other.1))
        .then_with(|| by_house(one_house, other_house))
        .then_with(|| a.cmp(&b))
}

/// The distance to the road of each house of a part: the real one, held to the bounds and evened out between the
/// neighbours of the part.
///
/// Two neighbours that differ by more than [`NEIGHBOUR_M`] raise the smaller, unless their real distances differ by more
/// than [`REAL_SPREAD_M`]. Two passes take it along the part and back again, and the bounds are held again after them: a
/// raise that a house needs must reach the houses before it as well as those after it.
fn even_out(list: &[usize], houses: &[RowHouse], front: &Front) -> Vec<f64> {
    let min = front.away_min_m();
    // the real distances, not those held to the bounds: 5.5 m and 30 m are more than 5 m apart
    let real = |i: usize| houses.get(i).map_or(AWAY_MAX_M, |house| house.away_m);
    let mut away: Vec<f64> = list
        .iter()
        .map(|&i| real(i).clamp(min, AWAY_MAX_M))
        .collect();
    let along: Vec<usize> = (1..list.len()).collect();
    let back: Vec<usize> = along.iter().rev().copied().collect();
    for _ in 0..2 {
        for &k in along.iter().chain(&back) {
            let (Some(&a), Some(&b)) = (list.get(k.saturating_sub(1)), list.get(k)) else {
                continue;
            };
            // two neighbours whose real distances are far apart keep their own
            if (real(a) - real(b)).abs() > REAL_SPREAD_M {
                continue;
            }
            let (Some(one), Some(other)) =
                (away.get(k.saturating_sub(1)).copied(), away.get(k).copied())
            else {
                continue;
            };
            if other < one - NEIGHBOUR_M
                && let Some(slot) = away.get_mut(k)
            {
                *slot = one - NEIGHBOUR_M;
            }
            if one < other - NEIGHBOUR_M
                && let Some(slot) = away.get_mut(k.saturating_sub(1))
            {
                *slot = other - NEIGHBOUR_M;
            }
        }
    }
    for value in &mut away {
        *value = value.clamp(min, AWAY_MAX_M);
    }
    away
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
fn items_of(list: &[usize], wants: &[Result<Want, NoStand>], houses: &[RowHouse]) -> Vec<RowItem> {
    list.iter()
        .filter_map(|&i| {
            let want = want_at(i, wants)?;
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

/// The first pair of a part that stands nearer to each other than its gap asks, with how much is missing. The places
/// are taken at the distances the part settled on, so that the check is the one `seat` sees.
fn too_near(
    list: &[usize],
    found: &[f64],
    houses: &[RowHouse],
    wants: &[Result<Want, NoStand>],
    away: &[f64],
    front: &Front,
) -> Option<(usize, f64)> {
    for (k, pair) in list.windows(2).enumerate() {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let (Some(one), Some(other)) = (houses.get(a), houses.get(b)) else {
            continue;
        };
        let (Some(want_a), Some(want_b)) = (want_at(a, wants), want_at(b, wants)) else {
            continue;
        };
        let (Some(&place_a), Some(&place_b)) = (found.get(k), found.get(k.saturating_add(1)))
        else {
            continue;
        };
        let (Some(first), Some(second)) = (
            stand_of(
                one,
                front,
                want_a,
                place_a,
                away.get(k).copied().unwrap_or(want_a.away_m),
            ),
            stand_of(
                other,
                front,
                want_b,
                place_b,
                away.get(k.saturating_add(1))
                    .copied()
                    .unwrap_or(want_b.away_m),
            ),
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
pub(super) fn gap_m(a: &Rect, b: &Rect) -> f64 {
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
    stand_where(house.shape, front, want.turn, at_m, away_m)
}

/// Where a model of `shape` stands at `at_m` on the front with its wall `away_m` from the edge of the road, turned by
/// `turn` (see [`turn_of`]).
pub(super) fn stand_where(
    shape: &Shape,
    front: &Front,
    turn: f64,
    at_m: f64,
    away_m: f64,
) -> Option<Stand> {
    let (point, dir) = front.at(at_m)?;
    Some(stand_beside(shape, front, turn, at_m, away_m, (point, dir)))
}

/// Where a model of `shape` stands round `end` with its wall `away_m` from it, `by` the angle from the side the houses
/// stand on ([`Front::angle_round`]): turned as beside the road, with the road turned by that angle as well.
pub(super) fn stand_round(
    shape: &Shape,
    front: &Front,
    turn: f64,
    end: &RoadEnd,
    by: f64,
    away_m: f64,
) -> Stand {
    // the way from the end to the house, and the direction of a road that has the house on its own side there
    let (sin, cos) = by.sin_cos();
    let n = front.normal(end.dir);
    let n = (n.0 * cos + end.out.0 * sin, n.1 * cos + end.out.1 * sin);
    let dir = if front.left { (n.1, -n.0) } else { (-n.1, n.0) };
    stand_beside(shape, front, turn, end.at_m, away_m, (end.at, dir))
}

/// Where a model of `shape` stands beside the point `at.0` of a road that runs in the direction `at.1` there.
fn stand_beside(
    shape: &Shape,
    front: &Front,
    turn: f64,
    at_m: f64,
    away_m: f64,
    (point, dir): (Point, Point),
) -> Stand {
    let n = front.normal(dir);
    let yaw = turn - angle(dir);
    let across = radius(&footprint(shape, point, yaw), n);
    let edge = (
        point.0 + n.0 * front.half_m(),
        point.1 + n.1 * front.half_m(),
    );
    let centre = (
        edge.0 + n.0 * (away_m + across),
        edge.1 + n.1 * (away_m + across),
    );
    Stand {
        centre,
        yaw,
        rect: footprint(shape, centre, yaw),
        at_m,
        away_m,
    }
}

/// What stands in the way of the house there: nothing of the map within its distance, nothing of its own row either,
/// the ground before its doors free of that row both ways, and its middle on this side of every road.
///
/// An empty set means it may stand.
pub(super) fn in_the_way(
    stand: &Stand,
    house: &RowHouse,
    front: &Front,
    space: &Space,
    placed: &[(Rect, bool)],
    doors: &[Rect],
) -> BTreeSet<Obstacle> {
    // what the placement leaves anywhere is no obstacle, as for the parts of the front
    let mut blockers: BTreeSet<Obstacle> = space
        .bumps(&stand.rect, house.row_house)
        .into_iter()
        .filter(|&(amount, _)| amount > LEFT_M)
        .map(|(_, kind)| kind)
        .collect();
    // what may be left is distance: two buildings may touch, but not stand in each other
    if space.overlaps_a_building(&stand.rect) {
        let _ = blockers.insert(Obstacle::Building);
    }
    let own = fronts(house.shape, stand.centre, stand.yaw);
    for &(other, other_row) in placed {
        // two row houses keep nothing from each other, any other pair keeps its distance
        let too_near = if house.row_house && other_row {
            overlap_area(&stand.rect, &other) > OVERLAP_M2
        } else {
            push(&stand.rect, &other, GAP_M).is_some_and(|(amount, _)| amount > LEFT_M)
        };
        if too_near {
            let _ = blockers.insert(Obstacle::Building);
        }
        if own.iter().any(|door| push(door, &other, 0.0).is_some())
            || doors
                .iter()
                .any(|door| push(door, &stand.rect, 0.0).is_some())
        {
            let _ = blockers.insert(Obstacle::Entrance);
        }
    }
    // the ground before its own doors keeps clear of every building of ours, not only of the ones this side placed: two
    // row houses may touch, and a door in the shared wall still needs its ground
    if own.iter().any(|door| space.on_a_building(door)) {
        let _ = blockers.insert(Obstacle::Entrance);
    }
    if let Some((point, dir)) = front.at(stand.at_m) {
        let n = front.normal(dir);
        let edge = (
            point.0 + n.0 * front.half_m(),
            point.1 + n.1 * front.half_m(),
        );
        if space.crosses_road(edge, stand.centre) {
            let road = if space.crosses_main_road(edge, stand.centre) {
                Obstacle::MainRoad
            } else {
                Obstacle::SmallRoad
            };
            let _ = blockers.insert(road);
        }
    }
    blockers
}
