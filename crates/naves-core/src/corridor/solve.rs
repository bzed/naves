// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The solve for one group (spec 5.3): where the room is short, the group's lines are moved sideways until they have it.
//!
//! One convex quadratic program per group ([`crate::qp`]), on the samples the measurement walks the members in
//! ([`super::STEP_M`] apart, [`super::neighbours`] names them by index).
//!
//! **Unknowns:** the sideways offset of every free sample, along its own left normal, and one slack for every room row. A
//! sample is free in the part of its member that has a neighbour plus [`TAPER_M`] on each side, and nowhere a [`super::Hold`]
//! covers it; every other sample is an unknown that may not move, so that a row can name it like any other.
//!
//! **Cost:** the move cost of spec 4.4, `weight × o²`, which is what splits a shortfall between two members by their weights;
//! [`SHIFT_COST`] on the change of the offset between two neighbouring samples, so that a move is a long, even shift and not
//! a dent; and [`SLACK_COST`] on every slack, so that room is given up last (spec 5.3).
//!
//! **Rows:** the **room rows** from [`super::neighbours`], `distance + n · (move(b) − move(a)) + slack ≥ room` with `n` the
//! unit vector from `a`'s sample to `b`'s, and `0 ≤ slack ≤ room` — the last bound is what keeps a member on its side, so
//! that two members never swap; the **bend rows**, the second difference of the offset plus the line's own, within the
//! member's tightest bend wherever the line was within it before; the **bounds**, `±max_move_m`; and `0 ≤ o` at every sample
//! that does not move. With [`Params::rails_free`] the railway additionally moves no more than
//! [`Params::rail_slope_per_m`] per metre along its line, and no tighter than [`Params::rail_radius_factor`] times its
//! tightest arc.
//!
//! Two things are added on top of the spec's rows. A lake, a pond or a river drawn as an area is an [`super::Obstacle`]
//! that never moves (spec 4.3), so it has a room row of its own with its move fixed at zero: its room is made by the member
//! that runs beside it. And where the room depends on the height between two members (spec 4.2), a row asks for the room
//! with the slope of the ground only where a pair would be short with it — the neighbourhood itself is decided on level
//! ground (the plan's ruling), so a row does not ask for slope room the measurement would not report.
//!
//! A group whose program has no solution keeps its lines, and its shortfalls are returned in [`Solution::left`]: the room is
//! then reported, not made. [`CorridorError`] is for input that cannot be posed at all (a coordinate that is not a number, a
//! member without a line), never for a group that cannot be helped. Nothing in it depends on the order of a map — the pairs
//! come [`super::neighbours`]' own order, which is sorted, and the rows are built in the order of the members — and it runs
//! on one thread, so the same group gives the same bits (plan Task 11 solves the groups in parallel).

use std::collections::BTreeMap;

use crate::qp::{self, Problem, Row};
use crate::railclear::{SHORT_TOLERANCE_M, densify, nearest};
use crate::smooth::{radius_at, simplify_line};

use super::{Ground, Kind, Member, Obstacle, Pt, Run, conflicts, neighbours, room};

/// How far beyond the part of a member that has a neighbour the member is still free, in metres (spec 5.2): the move tapers
/// out over this much of the line on each side, and the rest of it is not a variable.
pub const TAPER_M: f64 = 60.0;

/// The room the solve asks for beyond the room of the model, in metres: the room rows are linearised and the moved line is
/// simplified to a few centimetres, which leaves centimetres of shortfall, and the corridor asks for none of them (plan
/// Task 16, measured as [`crate::railclear`] measures, to its own tolerance of a centimetre).
pub const ROOM_SLACK_M: f64 = 0.1;

/// The cost of a slack, per square metre (spec 5.3): room is given up last.
const SLACK_COST: f64 = 1e4;

/// The cost of the change of the offset between two samples (spec 5.3): small, so that it shapes a move without deciding
/// where it goes.
const SHIFT_COST: f64 = 1e-2;

/// A move below this, in metres, is no move: the member keeps its own line.
const NO_MOVE_M: f64 = 0.01;

/// The tolerance a moved line is simplified to, in metres (spec 5.3): a densified line comes back as the line it is.
const SIMPLIFY_M: f64 = 0.05;

/// How the solve is posed: spec 5.3's two passes and the retry of the second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Whether the track is a variable like the roads and the channels (the second pass) or held (the first).
    pub rails_free: bool,
    /// The most a railway's offset may change along its line, in metres per metre of it: 1 m in 25 m, 1 m in 50 m on retry.
    pub rail_slope_per_m: f64,
    /// How much of its tightest arc a moved railway may use: 1.0, or 1.5 on the retry.
    pub rail_radius_factor: f64,
}

impl Params {
    /// The first pass of spec 5.3: rails held, roads and channels make the room.
    pub const FIRST: Params = Params {
        rails_free: false,
        rail_slope_per_m: 1.0 / 25.0,
        rail_radius_factor: 1.0,
    };

    /// The second pass of spec 5.3: the rail is freed as a whole, moving no more than 1 m in 25 m and no tighter than its
    /// own tightest arc.
    pub const SECOND: Params = Params {
        rails_free: true,
        rail_slope_per_m: 1.0 / 25.0,
        rail_radius_factor: 1.0,
    };

    /// The retry of the second pass: 1 m in 50 m and 1.5 times the tightest arc.
    pub const RETRY: Params = Params {
        rails_free: true,
        rail_slope_per_m: 1.0 / 50.0,
        rail_radius_factor: 1.5,
    };
}

/// What the solve made of a group (spec 5.3).
#[derive(Debug, Clone, PartialEq)]
pub struct Solution {
    /// The line of every member, in the order they were given: the member's own line where it did not move.
    pub lines: Vec<Vec<Pt>>,
    /// The new position of every node that moved (empty until the nodes are solved, plan Task 9).
    pub nodes: BTreeMap<i64, Pt>,
    /// The furthest any sample of each member moved, in metres.
    pub moved_m: Vec<f64>,
    /// Where the room is still short between the moved lines (spec 5.5).
    pub left: Vec<Run>,
}

/// Why a group cannot be solved at all.
#[derive(Debug, thiserror::Error)]
pub enum CorridorError {
    /// The members cannot be posed as a problem: a coordinate that is not a number, a member without a line. Never a group
    /// that cannot be helped — that one keeps its lines and reports what it lacks.
    #[error("the corridor solve failed for the group at ({0:.0}, {1:.0}): {2}")]
    Solve(f64, f64, String),
}

/// The lines of `members` moved so that they have the room they need to each other and to the `obstacles`, with the two
/// passes of spec 5.3 as `params` asks them.
///
/// The members are one group (plan Task 11 builds the groups and solves them in parallel): a member is free in the part of it
/// that has a neighbour plus [`TAPER_M`], and held everywhere a [`super::Hold`] covers it.
///
/// # Errors
///
/// [`CorridorError::Solve`] for input that cannot be posed: a member without a line, a coordinate that is not a number. A
/// group whose program has no solution is not an error: its lines stay what they were and its shortfalls are in
/// [`Solution::left`].
pub fn solve(
    members: &[Member],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
    params: Params,
) -> Result<Solution, CorridorError> {
    posed(members)?;
    let walks: Vec<Walked> = members.iter().map(Walked::of).collect();
    let pairs = neighbours(members);
    // what is short of an obstacle, whoever may move: a member held at a lake has no room to make and no window either
    let mut against = against(members, &walks, obstacles);
    let windowed = windows(&walks, &pairs, &against);
    let free: Vec<Vec<bool>> = members
        .iter()
        .zip(&walks)
        .zip(&windowed)
        .map(|((member, walk), window)| walk.free(member, *window, params))
        .collect();
    against.retain(|short| {
        free.get(short.member)
            .and_then(|may| may.get(short.sample))
            .copied()
            .unwrap_or(false)
    });
    let unknowns: usize = walks.iter().map(|walk| walk.at.len()).sum();
    let mut offsets: Vec<Vec<usize>> = Vec::with_capacity(members.len());
    let mut cursor = 0;
    for walk in &walks {
        offsets.push((cursor..cursor + walk.at.len()).collect());
        cursor += walk.at.len();
    }
    // every room the solve asks for is an unknown of its own: one that cannot be posed at all is none
    let rooms = rooms(members, &walks, &pairs, &against, &offsets, ground);
    let mut problem = Problem::new(unknowns + rooms.len());
    for ((member, may), ids) in members.iter().zip(&free).zip(&offsets) {
        for (k, &id) in ids.iter().enumerate() {
            let here = may.get(k).copied().unwrap_or(false);
            // a sample that does not move is an unknown that is zero: a row names it like any other
            let bound = if here {
                length_m(member.max_move_m)
            } else {
                0.0
            };
            problem.rows.push(Row {
                terms: vec![(id, 1.0)],
                lo: -bound,
                hi: bound,
            });
            if here {
                problem.add_square(member.weight, &[(id, 1.0)], 0.0);
            }
        }
        // a move is a long, even shift: the offset changes little from sample to sample
        for k in 1..ids.len() {
            let both_free =
                may.get(k - 1).copied().unwrap_or(false) && may.get(k).copied().unwrap_or(false);
            if let (true, Some(&before), Some(&here)) = (both_free, ids.get(k - 1), ids.get(k)) {
                problem.add_square(SHIFT_COST, &[(before, 1.0), (here, -1.0)], 0.0);
            }
        }
    }
    bend_rows(&mut problem, members, &walks, &offsets, params);
    for (k, room) in rooms.iter().enumerate() {
        push_room_row(&mut problem, unknowns + k, room);
    }
    // a group whose program does not solve keeps its lines and reports what it lacks: that is no input error
    let Ok(x) = qp::solve(&problem) else {
        return Ok(left_as_they_are(members, obstacles, ground));
    };
    Ok(finish(
        members, &walks, &offsets, &free, &x, obstacles, ground,
    ))
}

/// The check that the members can be posed at all: a member with a line and no coordinate that is not a number.
fn posed(members: &[Member]) -> Result<(), CorridorError> {
    // the group's own position names it in the error: the middle of the points it does have
    let mut sum = (0.0, 0.0);
    let mut count = 0_u64;
    for p in members
        .iter()
        .flat_map(|member| member.line.iter())
        .filter(|p| p.0.is_finite() && p.1.is_finite())
    {
        sum = (sum.0 + p.0, sum.1 + p.1);
        count += 1;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count of samples, exact in f64 far past any map"
    )]
    let middle = if count > 0 {
        let n = count as f64;
        (sum.0 / n, sum.1 / n)
    } else {
        (0.0, 0.0)
    };
    for member in members {
        if member.line.is_empty() {
            return Err(CorridorError::Solve(
                middle.0,
                middle.1,
                format!("member {} has no line", member.id),
            ));
        }
        if member
            .line
            .iter()
            .any(|p| !p.0.is_finite() || !p.1.is_finite())
        {
            return Err(CorridorError::Solve(
                middle.0,
                middle.1,
                format!("member {} has a coordinate that is not a number", member.id),
            ));
        }
    }
    Ok(())
}

/// A member's line as the solve samples it: the samples [`super::neighbours`] counts, with the left unit normal an offset
/// moves the sample along and the length along the line at it.
#[derive(Debug)]
struct Walked {
    /// Where each sample is, in map metres.
    at: Vec<Pt>,
    /// The left unit normal at each sample; `(0, 0)` where the line has no direction there.
    normal: Vec<Pt>,
    /// The length along the member's line at each sample, in metres: what a [`super::Hold`] is found by.
    along_m: Vec<f64>,
}

impl Walked {
    /// The samples of `member`'s line, one every [`STEP_M`] metres at most.
    fn of(member: &Member) -> Walked {
        let points = densify(&member.line);
        let mut at: Vec<Pt> = Vec::with_capacity(points.len());
        let mut normal: Vec<Pt> = Vec::with_capacity(points.len());
        let mut along_m: Vec<f64> = Vec::with_capacity(points.len());
        let mut along = 0.0;
        for (k, p) in points.iter().enumerate() {
            if let Some(before) = k.checked_sub(1).and_then(|j| points.get(j)) {
                along += dist(*before, *p);
            }
            at.push(*p);
            normal.push(left_normal(&points, k));
            along_m.push(along);
        }
        Walked {
            at,
            normal,
            along_m,
        }
    }

    /// Which of the samples of this line may move: those inside `window` (the part with a neighbour plus [`TAPER_M`], `None`
    /// where the member has no neighbour at all), no [`super::Hold`] over them, and a rail only where `params` frees it.
    fn free(&self, member: &Member, window: Option<(f64, f64)>, params: Params) -> Vec<bool> {
        if !member.free || (member.kind == Kind::Rail && !params.rails_free) {
            return vec![false; self.at.len()];
        }
        let Some((lo, hi)) = window else {
            return vec![false; self.at.len()];
        };
        self.along_m
            .iter()
            .map(|&along| {
                lo <= along
                    && along <= hi
                    && !member
                        .holds
                        .iter()
                        .any(|hold| hold.from_m <= along && along <= hold.to_m)
            })
            .collect()
    }
}

/// The direction of `points` at sample `k` as a unit vector: towards the sample after it, or towards the one before it where
/// the line ends or does not move.
fn direction_at(points: &[Pt], k: usize) -> Pt {
    let forward = points
        .get(k)
        .zip(points.get(k + 1))
        .map(|(a, b)| (b.0 - a.0, b.1 - a.1));
    let backward = k
        .checked_sub(1)
        .and_then(|j| points.get(j))
        .zip(points.get(k))
        .map(|(a, b)| (b.0 - a.0, b.1 - a.1));
    let dir = forward
        .filter(|d| d.0.hypot(d.1) > 0.0)
        .or(backward.filter(|d| d.0.hypot(d.1) > 0.0))
        .unwrap_or((0.0, 0.0));
    let length = dir.0.hypot(dir.1);
    if length > 0.0 {
        (dir.0 / length, dir.1 / length)
    } else {
        (0.0, 0.0)
    }
}

/// The left unit normal of the direction of `points` at sample `k`.
fn left_normal(points: &[Pt], k: usize) -> Pt {
    let dir = direction_at(points, k);
    (-dir.1, dir.0)
}

/// The distance between two points, in metres.
fn dist(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// `value` as a length of the model: a finite, non-negative number, and 0.0 for anything else.
fn length_m(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// The part of each member that is a variable, in metres from the start of its line: its samples that are neighbours and
/// those that are short of an obstacle, plus [`TAPER_M`] on each side of them (spec 5.2); `None` where the member has
/// neither, so that a member with nothing to keep clear of keeps its own line.
fn windows(
    walks: &[Walked],
    pairs: &[(usize, usize, usize, usize)],
    against: &[Against],
) -> Vec<Option<(f64, f64)>> {
    let mut bounds: Vec<Option<(f64, f64)>> = vec![None; walks.len()];
    let marks: Vec<(usize, usize)> = pairs
        .iter()
        .flat_map(|&(a, k, b, m)| [(a, k), (b, m)])
        .chain(against.iter().map(|short| (short.member, short.sample)))
        .collect();
    for (member, sample) in marks {
        let (Some(walk), Some(slot)) = (walks.get(member), bounds.get_mut(member)) else {
            continue;
        };
        let Some(&along) = walk.along_m.get(sample) else {
            continue;
        };
        *slot = Some(match *slot {
            Some((lo, hi)) => (lo.min(along), hi.max(along)),
            None => (along, along),
        });
    }
    bounds
        .into_iter()
        .map(|bound| bound.map(|(lo, hi)| (lo - TAPER_M, hi + TAPER_M)))
        .collect()
}

/// A free sample that stands closer than its room to an obstacle's outline (spec 4.2, an obstacle has no line that bends).
#[derive(Debug)]
struct Against {
    /// The index of the member, into the members the solve was given.
    member: usize,
    /// The index of the sample along it.
    sample: usize,
    /// The nearest point of the obstacle's outline, in map metres.
    foot: Pt,
    /// How far the sample is from it, in metres.
    distance: f64,
    /// The room the member needs to it there, in metres.
    need: f64,
}

/// The samples that are closer than their room to an obstacle: the member's half width, its own margin and the obstacle's
/// margin, and no slope, because an obstacle has no surface to stand at a height (spec 4.2).
fn against(members: &[Member], walks: &[Walked], obstacles: &[Obstacle]) -> Vec<Against> {
    // the outlines are thrown away by their box before anything is measured: a group is solved for every sample of it, and
    // a lake that is nowhere near it is no sample's room
    let boxes: Vec<Option<(Pt, Pt)>> = obstacles.iter().map(|o| bounds(&o.outline)).collect();
    let mut out: Vec<Against> = Vec::new();
    for (index, (member, walk)) in members.iter().zip(walks).enumerate() {
        let reach = walk
            .along_m
            .iter()
            .map(|&along| {
                length_m(member.half_at(along, super::Side::Left))
                    .max(length_m(member.half_at(along, super::Side::Right)))
            })
            .fold(0.0, f64::max)
            + length_m(member.margin_m);
        for (k, &at) in walk.at.iter().enumerate() {
            for (obstacle, bounds) in obstacles.iter().zip(&boxes) {
                let room = reach + length_m(obstacle.margin_m);
                if bounds.is_some_and(|(min, max)| {
                    let dx = (min.0 - at.0).max(at.0 - max.0).max(0.0);
                    let dy = (min.1 - at.1).max(at.1 - max.1).max(0.0);
                    dx.hypot(dy) > room + SHORT_TOLERANCE_M
                }) {
                    continue;
                }
                let Some((foot, distance)) = nearest(at, &obstacle.outline) else {
                    continue;
                };
                if distance > room + SHORT_TOLERANCE_M {
                    continue;
                }
                let side = if normal_side(walk, k, foot) {
                    super::Side::Left
                } else {
                    super::Side::Right
                };
                let need =
                    length_m(member.half_at(walk.along_m.get(k).copied().unwrap_or(0.0), side))
                        + length_m(member.margin_m)
                        + length_m(obstacle.margin_m);
                if need - distance > SHORT_TOLERANCE_M {
                    out.push(Against {
                        member: index,
                        sample: k,
                        foot,
                        distance,
                        need,
                    });
                }
            }
        }
    }
    out
}

/// The corner points of an outline's bounding box, `None` for an outline without a point.
fn bounds(outline: &[Pt]) -> Option<(Pt, Pt)> {
    let first = outline.first()?;
    let mut min = *first;
    let mut max = *first;
    for p in outline {
        min = (min.0.min(p.0), min.1.min(p.1));
        max = (max.0.max(p.0), max.1.max(p.1));
    }
    Some((min, max))
}

/// Which side of the line sample `k` a point `to` lies on: `true` for its left.
fn normal_side(walk: &Walked, k: usize, to: Pt) -> bool {
    let (Some(&at), Some(&normal)) = (walk.at.get(k), walk.normal.get(k)) else {
        return false;
    };
    normal.0 * (to.1 - at.1) - normal.1 * (to.0 - at.0) > 0.0
}

/// Whether `q` is the first or the last point of `line`.
fn at_an_end(line: &[Pt], q: Pt) -> bool {
    line.first()
        .zip(line.last())
        .is_some_and(|(first, last)| dist(*first, q) <= 1e-9 || dist(*last, q) <= 1e-9)
}

/// The unit vector from `from` to `to`, and `(0, 0)` where they are the same place.
fn unit(from: Pt, to: Pt) -> Pt {
    let d = dist(from, to);
    if d > 0.0 {
        ((to.0 - from.0) / d, (to.1 - from.1) / d)
    } else {
        (0.0, 0.0)
    }
}

/// Adds the bend rows of every member: the second difference of the offset, plus the line's own second difference along its
/// normal, stays within the member's tightest bend wherever the line was within it before (spec 5.3). A railway may use
/// [`Params::rail_radius_factor`] times that arc.
fn bend_rows(
    problem: &mut Problem,
    members: &[Member],
    walks: &[Walked],
    offsets: &[Vec<usize>],
    params: Params,
) {
    for ((member, walk), ids) in members.iter().zip(walks).zip(offsets) {
        let factor = if member.kind == Kind::Rail {
            params.rail_radius_factor
        } else {
            1.0
        };
        let radius = length_m(member.min_radius_m) * length_m(factor);
        if radius <= 0.0 {
            continue;
        }
        for k in 1..ids.len().saturating_sub(1) {
            let (Some(&before), Some(&here), Some(&after)) =
                (walk.at.get(k - 1), walk.at.get(k), walk.at.get(k + 1))
            else {
                continue;
            };
            // only where the line was within its bend before: a move must not make a line tighter than it was allowed
            // to be, and a line already tighter than that has no room to make here
            if radius_at(before, here, after) < radius {
                continue;
            }
            let step = dist(before, here).min(dist(here, after));
            if step <= 0.0 {
                continue;
            }
            let (Some(own), Some(&left), Some(&middle), Some(&right)) = (
                walk.normal.get(k).map(|normal| {
                    normal.0 * (before.0 - 2.0 * here.0 + after.0)
                        + normal.1 * (before.1 - 2.0 * here.1 + after.1)
                }),
                ids.get(k - 1),
                ids.get(k),
                ids.get(k + 1),
            ) else {
                continue;
            };
            let allowed = step * step / radius;
            problem.rows.push(Row {
                terms: vec![(left, 1.0), (middle, -2.0), (right, 1.0)],
                lo: -allowed - own,
                hi: allowed - own,
            });
        }
    }
}

/// One room the solve asks for: a sample of a member that needs `need` metres to what it keeps clear of, `distance` metres
/// away, and the row that says so (spec 5.3).
#[derive(Debug)]
struct Requirement {
    /// The unknown of the sample's own offset.
    offset: usize,
    /// How the sample's offset changes the distance: `n · normal`, positive where moving it away from what it keeps clear of
    /// lengthens the distance.
    own: f64,
    /// The unknown of the other member's sample and how its offset changes the distance (`n · normal`); `None` for an
    /// obstacle, which never moves.
    other: Option<(usize, f64)>,
    /// How far the sample stands from what it keeps clear of, in metres.
    distance: f64,
    /// The room it needs there, in metres.
    need: f64,
}

/// The rooms the solve asks for (spec 5.3): one for every neighbour pair, and one for every free sample that is short of an
/// obstacle.
///
/// A pair gives `distance + n · (move(b) − move(a)) + slack ≥ room`, with `n` the unit vector from `a`'s sample to the
/// nearest point of `b`'s line, and `0 ≤ slack ≤ room` — the last bound is what keeps a member on its side, so that two
/// members never swap and no crossing appears or disappears. The room is the larger of the two figures the pair gives on
/// level ground (the plan's ruling); with `ground` it is the one the slope of the two surfaces asks for where the pair is
/// short with that one, and the level one elsewhere — the neighbourhood was decided on level ground.
///
/// A pair whose nearest point is an end of the other's line is no room to ask for, and neither is one whose room is not a
/// number: those are left out, and the measurement still reports them.
fn rooms(
    members: &[Member],
    walks: &[Walked],
    pairs: &[(usize, usize, usize, usize)],
    against: &[Against],
    offsets: &[Vec<usize>],
    ground: Option<&Ground<'_>>,
) -> Vec<Requirement> {
    let mut out: Vec<Requirement> = Vec::new();
    for &pair in pairs {
        if let Some(room) = neighbour_room(pair, members, walks, offsets, ground) {
            out.push(room);
        }
    }
    for short in against {
        if let Some(room) = obstacle_room(short, walks, offsets) {
            out.push(room);
        }
    }
    out
}

/// The room of one neighbour pair, `None` where it cannot be posed.
fn neighbour_room(
    pair: (usize, usize, usize, usize),
    members: &[Member],
    walks: &[Walked],
    offsets: &[Vec<usize>],
    ground: Option<&Ground<'_>>,
) -> Option<Requirement> {
    let (first, first_sample, second, second_sample) = pair;
    let (member_a, member_b) = (members.get(first)?, members.get(second)?);
    let (walk_a, walk_b) = (walks.get(first)?, walks.get(second)?);
    let at = *walk_a.at.get(first_sample)?;
    let along_a = *walk_a.along_m.get(first_sample)?;
    let along_b = *walk_b.along_m.get(second_sample)?;
    let (foot, distance) = nearest(at, &member_b.line)?;
    // a foot at the very end of the other's line is no room to ask for: there the distance is the distance to a point,
    // which grows more slowly than this row would have it, so the row would push the member out for nothing. The samples
    // beside it ask the room, and the measurement still reports what is short at the arm's end (spec 5.4).
    if at_an_end(&member_b.line, foot) {
        return None;
    }
    let left = normal_side(walk_a, first_sample, foot);
    let level = room(member_a, along_a, member_b, along_b, left, 0.0)
        .max(room(member_b, along_b, member_a, along_a, !left, 0.0));
    let need = match ground {
        Some(ground) => {
            let dz = (ground.0)(at) - (ground.0)(foot);
            let sloped = room(member_a, along_a, member_b, along_b, left, dz)
                .max(room(member_b, along_b, member_a, along_a, !left, -dz));
            if sloped - distance > SHORT_TOLERANCE_M {
                sloped
            } else {
                level
            }
        }
        None => level,
    };
    if !need.is_finite() || !distance.is_finite() {
        return None;
    }
    let towards = unit(at, foot);
    let normal_a = walk_a
        .normal
        .get(first_sample)
        .copied()
        .unwrap_or((0.0, 0.0));
    let normal_b = walk_b
        .normal
        .get(second_sample)
        .copied()
        .unwrap_or((0.0, 0.0));
    Some(Requirement {
        offset: *offsets.get(first)?.get(first_sample)?,
        own: towards.0 * normal_a.0 + towards.1 * normal_a.1,
        other: offsets
            .get(second)
            .and_then(|ids| ids.get(second_sample))
            .map(|&id| (id, towards.0 * normal_b.0 + towards.1 * normal_b.1)),
        distance,
        need,
    })
}

/// The room of one free sample against an obstacle's outline, `None` where it cannot be posed: the obstacle's move is zero,
/// so the row is `distance − n · move(a) + slack ≥ room`.
fn obstacle_room(short: &Against, walks: &[Walked], offsets: &[Vec<usize>]) -> Option<Requirement> {
    let walk = walks.get(short.member)?;
    let at = *walk.at.get(short.sample)?;
    let normal = walk.normal.get(short.sample).copied().unwrap_or((0.0, 0.0));
    let towards = unit(at, short.foot);
    if !short.need.is_finite() || !short.distance.is_finite() {
        return None;
    }
    Some(Requirement {
        offset: *offsets.get(short.member)?.get(short.sample)?,
        own: towards.0 * normal.0 + towards.1 * normal.1,
        other: None,
        distance: short.distance,
        need: short.need,
    })
}

/// Adds the rows of one room: the room row itself, the bounds of its slack, and the slack's cost.
fn push_room_row(problem: &mut Problem, slack: usize, room: &Requirement) {
    let mut terms = vec![(room.offset, -room.own), (slack, 1.0)];
    if let Some(other) = room.other {
        terms.push(other);
    }
    problem.rows.push(Row {
        terms,
        lo: room.need + ROOM_SLACK_M - room.distance,
        hi: f64::INFINITY,
    });
    // the slack is bounded by the room itself: what keeps a member on its side, and no crossing appears or disappears
    problem.rows.push(Row {
        terms: vec![(slack, 1.0)],
        lo: 0.0,
        hi: room.need,
    });
    problem.add_square(SLACK_COST, &[(slack, 1.0)], 0.0);
}

/// The solution for a group that was not moved at all: every member keeps its line, and what it lacks is what it lacked.
fn left_as_they_are(
    members: &[Member],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
) -> Solution {
    Solution {
        lines: members.iter().map(|member| member.line.clone()).collect(),
        nodes: BTreeMap::new(),
        moved_m: vec![0.0; members.len()],
        left: conflicts(members, obstacles, ground),
    }
}

/// What the solve made of the offsets it was given: each member's line moved by its samples' offsets, the furthest move,
/// and where the moved lines are still short.
fn finish(
    members: &[Member],
    walks: &[Walked],
    offsets: &[Vec<usize>],
    free: &[Vec<bool>],
    x: &[f64],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
) -> Solution {
    let mut lines: Vec<Vec<Pt>> = Vec::with_capacity(members.len());
    let mut moved_m: Vec<f64> = Vec::with_capacity(members.len());
    for ((member, walk), (ids, may)) in members.iter().zip(walks).zip(offsets.iter().zip(free)) {
        let shift: Vec<f64> = ids
            .iter()
            .zip(walk.at.iter().zip(may))
            .map(|(&id, (_, here))| {
                let value = x.get(id).copied().unwrap_or(0.0);
                // a sample that may not move is exactly zero, whatever the solver's tolerance left there
                if *here && value.is_finite() {
                    value
                } else {
                    0.0
                }
            })
            .collect();
        let furthest = shift.iter().fold(0.0_f64, |worst, o| worst.max(o.abs()));
        if furthest < NO_MOVE_M {
            lines.push(member.line.clone());
            moved_m.push(0.0);
            continue;
        }
        let points: Vec<Pt> = walk
            .at
            .iter()
            .zip(walk.normal.iter())
            .zip(&shift)
            .map(|((at, normal), o)| (at.0 + o * normal.0, at.1 + o * normal.1))
            .collect();
        lines.push(simplify_line(&points, SIMPLIFY_M));
        moved_m.push(furthest);
    }
    let moved: Vec<Member> = members
        .iter()
        .zip(&lines)
        .map(|(member, line)| Member {
            line: line.clone(),
            ..member.clone()
        })
        .collect();
    Solution {
        left: conflicts(&moved, obstacles, ground),
        lines,
        nodes: BTreeMap::new(),
        moved_m,
    }
}
