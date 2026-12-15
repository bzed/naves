// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The solve for one group (spec 5.3): where the room is short, the group's lines are moved sideways until they have it.
//!
//! One convex quadratic program per group ([`crate::qp`]), on the samples the measurement walks the members in
//! ([`super::STEP_M`] apart, [`super::neighbours`] names them by index).
//!
//! **Unknowns:** the sideways offset of every free sample, along its own left normal, and one slack for every room row. A
//! sample is free in the part of its member that has a neighbour plus [`TAPER_M`] on each side, and nowhere a [`super::Hold`]
//! covers it; only the samples of that window and the one on each side of them are unknowns, so a kilometre of line beyond
//! it costs nothing — a row that names such a sample names one that does not move. A sample that may not move is a variable
//! bounded to zero, so that a row can name it like any other.
//!
//! **Cost:** the move cost of spec 4.4, `weight × o²`, which is what splits a shortfall between two members by their weights;
//! [`SHIFT_COST`] on the change of the offset between two neighbouring samples, so that a move is a long, even shift and not
//! a dent; and [`SLACK_COST`] on every slack, so that room is given up last (spec 5.3).
//!
//! Every cost that is the price of a metre of line is weighed by the metres the sample stands for ([`share_m`]: half the step
//! to each neighbour, and the shares of a line add up to its length), not by the row. The move cost and the slack cost of a
//! row are therefore `weight × share × o²` and [`SLACK_COST`]` × share × slack²`. Without that, the weight of a member in a
//! trade would depend on how two sample grids happen to fall together: two members whose samples are offset get a room row
//! from each side of the pair, one from each sample, while two whose samples line up get one row, and a member would then
//! weigh twice as much per metre in the first case as in the second. The sums over the line are the same either way.
//!
//! **Rows:** the **room rows** from [`super::neighbours`], `distance + n · (move(b) − move(a)) + slack ≥ room` with `n` the
//! unit vector from `a`'s sample to `b`'s, and `0 ≤ slack ≤ room` — the last bound is what keeps a member on its side, so
//! that two members never swap; the **bend rows**, the discrete curvature of the moved line against the member's tightest
//! bend wherever the line was within it before; the **bounds**, `±max_move_m`; and `0 ≤ o` at every sample that does not
//! move. With [`Params::rails_free`] the railway additionally moves no more than [`Params::rail_slope_per_m`] per metre along
//! its line, and no tighter than [`Params::rail_radius_factor`] times its tightest arc.
//!
//! A pair's room is asked **once per metre of it**: the rows are posed from the first member's samples, one for each, and the
//! second member's own samples get a row only where the first's sample cannot cover their metre — its foot on the second's
//! line is an end of that line, or the second reaches past the end of the first. Two members whose samples are offset would
//! otherwise ask the same metre twice, once from each side, and a member would then weigh twice as much per metre against a
//! grid that lines up.
//!
//! Two things are added on top of the spec's rows. A lake, a pond or a river drawn as an area is an [`super::Obstacle`]
//! that never moves (spec 4.3), so it has a room row of its own with its move fixed at zero: its room is made by the member
//! that runs beside it, and a member that is clear of it before the solve gets the row as well, so that no move of it can
//! take it into the room it does not need to give up. That row never gets worse than it was before the solve — its slack is
//! bounded by `max(0, need + ROOM_SLACK_M − distance)`, so it may give up the room a member already lacks there and not a
//! centimetre more, and `o = 0` satisfies it wherever the sample stands, so no lake can ever make a group infeasible. A lake
//! never moves and nothing is ever pushed deeper into one; a shortfall that is already there may shrink. [[`super::measure`]'s
//! even-odd test decides whether a sample is **inside** the outline; there the distance is negative — the depth of the sample
//! in the water — and the row asks for the way out, so a road that OpenStreetMap draws a riverbank over is moved out of the
//! lake instead of deeper into it, and the room it lacks in the meantime is reported. And where the room depends on the height between two members (spec
//! 4.2), a row asks for the room with the slope of the ground only where a pair would be short with it — the neighbourhood
//! itself is decided on level ground (the plan's ruling), so a row does not ask for slope room the measurement would not
//! report.
//!
//! A group whose program has no solution keeps its lines, and its shortfalls are returned in [`Solution::left`]: the room is
//! then reported, not made. [`CorridorError`] is for input that cannot be posed at all (a coordinate that is not a number, a
//! member without a line), never for a group that cannot be helped. Nothing in it depends on the order of a map — the pairs
//! come [`super::neighbours`]' own order, which is sorted, and the rows are built in the order of the members — and it runs
//! on one thread, so the same group gives the same bits (plan Task 11 solves the groups in parallel).

use std::collections::{BTreeMap, BTreeSet};

use crate::qp::{self, Problem, Row};
use crate::railclear::{SHORT_TOLERANCE_M, densify, nearest};
use crate::smooth::{radius_at, simplify_line};

use super::{Ground, Kind, Member, Obstacle, Pt, Run, Side, conflicts, neighbours, room};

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

/// How close two members may lie and still leave no direction from one to the other worth reading, in metres: nearer than
/// this the room row takes the side the moving sample's own normal gives, so that a track lying on a road is moved off it the
/// same way on every run. A centimetre, the tolerance the measurement works to.
const NO_DIRECTION_M: f64 = SHORT_TOLERANCE_M;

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
    // what is short of an obstacle already: it is what the free window is grown from, and nothing else
    let short_of_an_obstacle = against(members, &walks, obstacles);
    let windowed = windows(&walks, &pairs, &short_of_an_obstacle);
    let free: Vec<Vec<bool>> = members
        .iter()
        .zip(&walks)
        .zip(&windowed)
        .map(|((member, walk), window)| walk.free(member, *window, params))
        .collect();
    let unknown = unknown_of(&walks, &free);
    let mut cursor = 0;
    for ids in &unknown {
        cursor += ids.iter().filter(|id| id.is_some()).count();
    }
    let mut rooms: Vec<Requirement> = Vec::new();
    // the sample of each member that already has the row of its metre towards each partner: a pair is covered once, whichever
    // side of it the row is posed from, and a sample's row to one partner leaves its rows to the others
    let mut covered: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
    for &pair in &pairs {
        if let Some(room) = neighbour_room(pair, members, &walks, &unknown, ground, &mut covered) {
            rooms.push(room);
        }
    }
    rooms.extend(obstacle_rooms(members, &walks, &free, &unknown, obstacles));
    let mut problem = Problem::new(cursor + rooms.len());
    for ((member, may), (ids, walk)) in members.iter().zip(&free).zip(unknown.iter().zip(&walks)) {
        for (k, id) in ids.iter().enumerate() {
            let Some(&id) = id.as_ref() else {
                continue;
            };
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
                // the move cost of spec 4.4 is per metre of line, so a sample pays for the length it stands for
                problem.add_square(member.weight * share_m(walk, k), &[(id, 1.0)], 0.0);
            }
        }
        // a move is a long, even shift: the offset changes little from sample to sample
        for k in 1..ids.len() {
            let both_free =
                may.get(k - 1).copied().unwrap_or(false) && may.get(k).copied().unwrap_or(false);
            if let (Some(Some(before)), Some(Some(here))) = (ids.get(k - 1), ids.get(k))
                && both_free
            {
                problem.add_square(
                    SHIFT_COST * share_m(walk, k),
                    &[(*before, 1.0), (*here, -1.0)],
                    0.0,
                );
            }
        }
    }
    bend_rows(&mut problem, members, &walks, &unknown, params);
    slope_rows(&mut problem, members, &walks, &unknown, params);
    for (k, room) in rooms.iter().enumerate() {
        push_room_row(&mut problem, cursor + k, room);
    }
    // a group whose program does not solve keeps its lines and reports what it lacks: that is no input error
    let Ok(x) = qp::solve(&problem) else {
        return Ok(left_as_they_are(members, obstacles, ground));
    };
    Ok(finish(
        members, &walks, &unknown, &free, &x, obstacles, ground,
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
    /// The samples of `member`'s line, one every [`super::STEP_M`] metres at most.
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
            .map(|&along| lo <= along && along <= hi && !is_held(member, along))
            .collect()
    }

    /// Whether a [`super::Hold`] covers sample `k`.
    fn held(&self, member: &Member, k: usize) -> bool {
        self.along_m
            .get(k)
            .is_some_and(|&along| is_held(member, along))
    }
}

/// Whether a [`super::Hold`] of `member` covers the length `along` metres from its start.
fn is_held(member: &Member, along: f64) -> bool {
    member
        .holds
        .iter()
        .any(|hold| hold.from_m <= along && along <= hold.to_m)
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

/// The unknown of each sample's offset: one for every sample of a member's window and for the sample on each side of it, and
/// none for the rest of the line, which keeps its own place without a variable of its own.
fn unknown_of(walks: &[Walked], free: &[Vec<bool>]) -> Vec<Vec<Option<usize>>> {
    let mut out: Vec<Vec<Option<usize>>> = Vec::with_capacity(walks.len());
    let mut cursor = 0;
    for (walk, may) in walks.iter().zip(free) {
        let mut ids: Vec<Option<usize>> = vec![None; walk.at.len()];
        if let Some(first) = may.iter().position(|here| *here) {
            let last = may.iter().rposition(|here| *here).unwrap_or(first);
            let lo = first.saturating_sub(1);
            let hi = (last + 1).min(walk.at.len().saturating_sub(1));
            for k in lo..=hi {
                if let Some(slot) = ids.get_mut(k) {
                    *slot = Some(cursor);
                    cursor += 1;
                }
            }
        }
        out.push(ids);
    }
    out
}

/// A free sample that stands closer than its room to an obstacle's outline (spec 4.2, an obstacle has no line that bends):
/// what the free window is grown from, no more.
#[derive(Debug)]
struct Against {
    /// The index of the member, into the members the solve was given.
    member: usize,
    /// The index of the sample along it.
    sample: usize,
}

/// The samples that are closer than their room to an obstacle: the member's half width, its own margin and the obstacle's
/// margin, and no slope, because an obstacle has no surface to stand at a height (spec 4.2).
fn against(members: &[Member], walks: &[Walked], obstacles: &[Obstacle]) -> Vec<Against> {
    // the outlines are thrown away by their box before anything is measured: a group is solved for every sample of it, and
    // a lake that is nowhere near it is no sample's room
    let boxes: Vec<Option<(Pt, Pt)>> = obstacles.iter().map(|o| bounds(&o.outline)).collect();
    let mut out: Vec<Against> = Vec::new();
    for (index, (member, walk)) in members.iter().zip(walks).enumerate() {
        for (k, &at) in walk.at.iter().enumerate() {
            // a held sample (a bridge, a ford) lies inside a river area by design: it opens no free window
            if walk.held(member, k) {
                continue;
            }
            let room = widest(member, walk, k);
            for (obstacle, bounds) in obstacles.iter().zip(&boxes) {
                let reach = room + length_m(obstacle.margin_m);
                if beyond(*bounds, at, reach) {
                    continue;
                }
                let Some((foot, distance)) = from_outline(&obstacle.outline, at) else {
                    continue;
                };
                let need = need_of(member, walk, k, foot, obstacle);
                if need - distance > SHORT_TOLERANCE_M {
                    out.push(Against {
                        member: index,
                        sample: k,
                    });
                    break;
                }
            }
        }
    }
    out
}

/// The room `member` needs at its sample `k` to the point `foot` of an obstacle's outline: its half width on that side, its
/// own margin and the obstacle's margin (spec 4.2 and 4.3).
fn need_of(member: &Member, walk: &Walked, k: usize, foot: Pt, obstacle: &Obstacle) -> f64 {
    let side = if normal_side(walk, k, foot) {
        Side::Left
    } else {
        Side::Right
    };
    let along = walk.along_m.get(k).copied().unwrap_or(0.0);
    length_m(member.half_at(along, side)) + length_m(member.margin_m) + length_m(obstacle.margin_m)
}

/// The widest room `member` can need at its sample `k` to anything that adds no margin of its own: the larger of its two
/// sides there plus its own margin, which bounds every obstacle's row from that sample.
fn widest(member: &Member, walk: &Walked, k: usize) -> f64 {
    let along = walk.along_m.get(k).copied().unwrap_or(0.0);
    let left = length_m(member.half_at(along, Side::Left));
    let right = length_m(member.half_at(along, Side::Right));
    left.max(right) + length_m(member.margin_m)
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

/// Whether `at` lies further than `reach` from a bounding box, in metres.
fn beyond(bounds: Option<(Pt, Pt)>, at: Pt, reach: f64) -> bool {
    bounds.is_some_and(|(min, max)| {
        let dx = (min.0 - at.0).max(at.0 - max.0).max(0.0);
        let dy = (min.1 - at.1).max(at.1 - max.1).max(0.0);
        dx.hypot(dy) > reach + SHORT_TOLERANCE_M
    })
}

/// Which side of the line sample `k` a point `to` lies on: `true` for its left. The normal is the left unit normal, so the
/// sign of `normal · (to − at)` is the sign of the measure's `left_of`.
fn normal_side(walk: &Walked, k: usize, to: Pt) -> bool {
    let (Some(&at), Some(&normal)) = (walk.at.get(k), walk.normal.get(k)) else {
        return false;
    };
    normal.0 * (to.0 - at.0) + normal.1 * (to.1 - at.1) > 0.0
}

/// The nearest point of an obstacle's outline to `at` and how far it stands from it, negative where `at` lies inside the
/// outline: the depth of a sample that is in the water, so that its row of room is the way out and not another metre deeper
/// in. `None` for an outline without a segment.
fn from_outline(outline: &[Pt], at: Pt) -> Option<(Pt, f64)> {
    let (foot, distance) = nearest(at, outline)?;
    let signed = if super::measure::inside_outline(outline, at) {
        -distance
    } else {
        distance
    };
    Some((foot, signed))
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

/// One room the solve asks for: the row that says a sample of a member keeps `need` metres from something it stands
/// `distance` metres from, and the unknowns the row names with their coefficients (spec 5.3).
#[derive(Debug)]
struct Requirement {
    /// The unknowns of the row, without its slack: the offsets whose move changes the distance.
    terms: Vec<(usize, f64)>,
    /// How far the sample stands from what it keeps clear of, in metres.
    distance: f64,
    /// The room it needs there, in metres.
    need: f64,
    /// The length of line the row's sample stands for, in metres: what its slack costs, so that the cost of giving up room is
    /// per metre of line and not per row.
    share_m: f64,
    /// The furthest the row's slack may reach, in metres, where the row is not allowed to get worse than it was before the
    /// solve; `None` for a row between two members, which may give up its room (up to `need`).
    cap: Option<f64>,
}

/// The room of one neighbour pair, `None` where the pair's metre is covered already or no row can be posed for it.
///
/// The row is posed from the first member's sample, so that a metre of the pair is one row and its cost does not depend on how
/// the two sample grids fall: the samples of a member are one per [`super::STEP_M`] and each row is weighed by the length of
/// line its sample stands for, so a pair costs the same per metre whether the grids line up or not. The second member's own
/// sample gets a row only where the first cannot cover it — the foot of the first's sample on the second's line is an end of
/// that line, which is what a road's own ends look like from the track beside it, or the second's sample lies beyond the end
/// of the first's line, where no sample of the first reaches it. Otherwise the two sample sets would pose two rows for the
/// same metre wherever they are offset from each other.
///
/// A road that dead-ends inside the other member's room at an angle has no row at all: the foot of the pair on one line is
/// that line's end, and the other's sample's foot is the road's own end. Nothing can be asked of it here, so the room it
/// lacks there is reported by the measurement ([`Solution::left`]) and is for the junction's node (plan Task 9) and the
/// findings (plan Task 15) to settle.
fn neighbour_room(
    pair: (usize, usize, usize, usize),
    members: &[Member],
    walks: &[Walked],
    unknown: &[Vec<Option<usize>>],
    ground: Option<&Ground<'_>>,
    covered: &mut BTreeSet<(usize, usize, usize)>,
) -> Option<Requirement> {
    let (first, first_sample, second, second_sample) = pair;
    let first_at = *walks.get(first)?.at.get(first_sample)?;
    let second_at = *walks.get(second)?.at.get(second_sample)?;
    let first_line = &members.get(first)?.line;
    let second_line = &members.get(second)?.line;
    let first_covers =
        nearest(first_at, second_line).is_some_and(|(foot, _)| !at_an_end(second_line, foot));
    // the second's sample is beyond the end of the first's line: the first's samples stop short of its metre
    let second_needs =
        nearest(second_at, first_line).is_some_and(|(foot, _)| at_an_end(first_line, foot));
    // the second's own sample gets the row where the first's cannot cover its metre, and where the first's foot on the second
    // is that line's end — a road's own ends, or a second line reaching past the end of the first
    if (!first_covers || second_needs)
        && covered.insert((second, second_sample, first))
        && let Some(room) = room_from(pair, false, members, walks, unknown, ground)
    {
        return Some(room);
    }
    if first_covers && covered.insert((first, first_sample, second)) {
        return room_from(pair, true, members, walks, unknown, ground);
    }
    None
}

/// The room row of one neighbour pair, measured from its first member to its second with `toward_second`, or from the second
/// to the first without it; `None` where it cannot be posed: the foot is an end of the other's line, the room is not a
/// number, or no sample the row names can move.
///
/// The sample of the other side named by the pair is only where its line is read from: the row reads that member where the
/// foot is, between the two samples there, so that a curve is not read as a staircase.
fn room_from(
    pair: (usize, usize, usize, usize),
    toward_second: bool,
    members: &[Member],
    walks: &[Walked],
    unknown: &[Vec<Option<usize>>],
    ground: Option<&Ground<'_>>,
) -> Option<Requirement> {
    let (first, first_sample, second, second_sample) = pair;
    let (from_member, from_sample, to_member, to_sample) = if toward_second {
        (first, first_sample, second, second_sample)
    } else {
        (second, second_sample, first, first_sample)
    };
    let member_a = members.get(from_member)?;
    let member_b = members.get(to_member)?;
    let walk_a = walks.get(from_member)?;
    let walk_b = walks.get(to_member)?;
    let at = *walk_a.at.get(from_sample)?;
    let (foot, distance) = nearest(at, &member_b.line)?;
    if at_an_end(&member_b.line, foot) {
        return None;
    }
    let (low, high, blend) = samples_around(walk_b, to_sample, foot)?;
    let left = normal_side(walk_a, from_sample, foot);
    let along_a = *walk_a.along_m.get(from_sample)?;
    let along_b = along_m(walk_b, low, high, blend);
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
    let normal_a = walk_a
        .normal
        .get(from_sample)
        .copied()
        .unwrap_or((0.0, 0.0));
    let read = unit(at, foot);
    // two members that lie on each other leave no direction to read. The side is then the pair's own, not the row's: the
    // second member is read as lying beyond the first along the first's left normal, so that the two rows of one pair
    // separate them the same way round instead of pulling the same member both ways.
    let between = walks
        .get(first)
        .and_then(|walk| walk.normal.get(first_sample))
        .copied()
        .unwrap_or((0.0, 0.0));
    let tie = if toward_second {
        between
    } else {
        (-between.0, -between.1)
    };
    let towards = if distance < NO_DIRECTION_M || (read.0 == 0.0 && read.1 == 0.0) {
        tie
    } else {
        read
    };
    let mut terms: Vec<(usize, f64)> = Vec::new();
    if let Some(id) = id_at(unknown, from_member, from_sample) {
        terms.push((id, -(towards.0 * normal_a.0 + towards.1 * normal_a.1)));
    }
    for (index, weight) in [(low, 1.0 - blend), (high, blend)] {
        if weight <= 0.0 {
            continue;
        }
        let Some(id) = id_at(unknown, to_member, index) else {
            continue;
        };
        let normal = walk_b.normal.get(index).copied().unwrap_or((0.0, 0.0));
        terms.push((id, weight * (towards.0 * normal.0 + towards.1 * normal.1)));
    }
    if terms.iter().all(|(_, weight)| *weight == 0.0) {
        return None;
    }
    Some(Requirement {
        terms,
        distance,
        need,
        share_m: share_m(walk_a, from_sample),
        cap: None,
    })
}

/// The unknown of the offset of sample `sample` of member `member`, if it has one.
fn id_at(unknown: &[Vec<Option<usize>>], member: usize, sample: usize) -> Option<usize> {
    unknown
        .get(member)
        .and_then(|ids| ids.get(sample))
        .copied()
        .flatten()
}

/// The two consecutive samples of `walk` that `foot` lies between and how far along them it is, read around `hint`.
fn samples_around(walk: &Walked, hint: usize, foot: Pt) -> Option<(usize, usize, f64)> {
    let last = walk.at.len().checked_sub(1)?;
    let mut best: Option<(f64, usize, usize, f64)> = None;
    for low in [hint.saturating_sub(1), hint.min(last)] {
        let Some(high) = low.checked_add(1).filter(|h| *h <= last) else {
            continue;
        };
        let (Some(&a), Some(&b)) = (walk.at.get(low), walk.at.get(high)) else {
            continue;
        };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        if length <= 0.0 {
            continue;
        }
        let t = (((foot.0 - a.0) * dx + (foot.1 - a.1) * dy) / (length * length)).clamp(0.0, 1.0);
        let off = (a.0 + t * dx - foot.0).hypot(a.1 + t * dy - foot.1);
        if best.is_none_or(|(have, _, _, _)| off < have) {
            best = Some((off, low, high, t));
        }
    }
    let (_, low, high, blend) = best?;
    Some((low, high, blend))
}

/// The length of line the sample `k` stands for, in metres: half the step to the sample before it plus half the step to the
/// one after it, so that the shares of a line add up to its length. A line of one sample has no step to halve, and the
/// sample then answers for a whole [`super::STEP_M`].
fn share_m(walk: &Walked, k: usize) -> f64 {
    let mut share = 0.0;
    if let (Some(&here), Some(&before)) = (
        walk.at.get(k),
        k.checked_sub(1).and_then(|prev| walk.at.get(prev)),
    ) {
        share += dist(here, before) / 2.0;
    }
    if let (Some(&here), Some(&after)) = (walk.at.get(k), walk.at.get(k + 1)) {
        share += dist(here, after) / 2.0;
    }
    if share > 0.0 { share } else { super::STEP_M }
}

/// The length along `walk`'s line between its samples `low` and `high`, `blend` of the way along them.
fn along_m(walk: &Walked, low: usize, high: usize, blend: f64) -> f64 {
    let (Some(&from), Some(&to)) = (walk.along_m.get(low), walk.along_m.get(high)) else {
        return 0.0;
    };
    from + blend * (to - from)
}

/// The rooms a member's free samples ask of the obstacles (spec 4.2 and 4.3): a lake, a pond or a river drawn as an area
/// never moves, so the member that runs beside it makes the room.
///
/// A row is posed for every free sample within its own room plus the furthest it may move of the outline, and not only for
/// the samples that are short of it already: a member that is clear of a lake before the solve can otherwise be moved into
/// the room it may need one day, or across the outline itself, and nothing in the program would stop it.
fn obstacle_rooms(
    members: &[Member],
    walks: &[Walked],
    free: &[Vec<bool>],
    unknown: &[Vec<Option<usize>>],
    obstacles: &[Obstacle],
) -> Vec<Requirement> {
    let boxes: Vec<Option<(Pt, Pt)>> = obstacles.iter().map(|o| bounds(&o.outline)).collect();
    let mut out: Vec<Requirement> = Vec::new();
    for ((index, (member, walk)), may) in members.iter().zip(walks).enumerate().zip(free) {
        let max_move = length_m(member.max_move_m);
        for (k, &here) in may.iter().enumerate() {
            if !here {
                continue;
            }
            let (Some(&at), Some(id)) = (walk.at.get(k), id_at(unknown, index, k)) else {
                continue;
            };
            let room = widest(member, walk, k);
            for (obstacle, bounds) in obstacles.iter().zip(&boxes) {
                if beyond(*bounds, at, room + length_m(obstacle.margin_m) + max_move) {
                    continue;
                }
                let Some((foot, distance)) = from_outline(&obstacle.outline, at) else {
                    continue;
                };
                let need = need_of(member, walk, k, foot, obstacle);
                if distance > need + max_move + SHORT_TOLERANCE_M {
                    continue;
                }
                let normal = walk.normal.get(k).copied().unwrap_or((0.0, 0.0));
                let read = unit(at, foot);
                let towards = if distance.abs() < NO_DIRECTION_M || (read.0 == 0.0 && read.1 == 0.0)
                {
                    (-normal.0, -normal.1)
                } else {
                    read
                };
                // outside the outline a move towards it loses room; inside it, where the distance is the depth, a move
                // towards the outline point is the way out of the water
                let sign = if distance < 0.0 { 1.0 } else { -1.0 };
                out.push(Requirement {
                    terms: vec![(id, sign * (towards.0 * normal.0 + towards.1 * normal.1))],
                    distance,
                    need,
                    share_m: share_m(walk, k),
                    // an obstacle never moves (spec 4.3), so no move of a member may make its shortfall deeper than it is
                    // already: the row may give up the room it stands short of today and not a centimetre more. The cap is
                    // not held to the room itself — a sample inside the water, or one within ROOM_SLACK_M of the outline,
                    // would otherwise have to move for the row to be met, and a group must always be solvable where the
                    // lines stand
                    cap: Some((need + ROOM_SLACK_M - distance).max(0.0)),
                });
            }
        }
    }
    out
}

/// Adds the rows of one room: the room row itself, the bounds of its slack, and the slack's cost.
fn push_room_row(problem: &mut Problem, slack: usize, room: &Requirement) {
    // a row that no unknown can meet is no row: nothing could make the room there and it would only leave the program
    // unsolvable
    if room.terms.iter().all(|(_, weight)| *weight == 0.0) {
        return;
    }
    let mut terms = room.terms.clone();
    terms.push((slack, 1.0));
    problem.rows.push(Row {
        terms,
        lo: room.need + ROOM_SLACK_M - room.distance,
        hi: f64::INFINITY,
    });
    // the slack is bounded by the room itself: what keeps a member on its side, and no crossing appears or disappears. A row
    // that may not get worse than it was carries its own bound, which for a sample already inside an obstacle is deeper than
    // the room and for one that stands within ROOM_SLACK_M of it a little wider — the room of the model is what a row gives
    // up, and a metre of it is not worth a group that cannot be solved
    problem.rows.push(Row {
        terms: vec![(slack, 1.0)],
        lo: 0.0,
        hi: room.cap.unwrap_or(room.need),
    });
    // a slack is a length of line that lacks its room, and its cost is per metre of it: a pair that gets a row from each
    // sample and a pair that gets one weigh the same, however the two sample grids fall
    problem.add_square(SLACK_COST * room.share_m, &[(slack, 1.0)], 0.0);
}

/// Adds the bend rows of every member (spec 5.3): the discrete curvature of the moved line stays within the member's tightest
/// bend wherever the line was within it before. A railway may use [`Params::rail_radius_factor`] times that arc.
///
/// With `s1` and `s2` the steps to the sample before and after, the curvature of `p₋, p, p₊` read along the normal `n` of the
/// middle sample is `s2·n·(p₋ − p) + s1·n·(p₊ − p)`, the second difference scaled so that it is `s1·s2·(s1+s2)/2` times the
/// curvature at any spacing; an offset of the middle sample enters the same way. The row is therefore
/// `s2·o₋ − (s1+s2)·o + s1·o₊` within `±s1·s2·(s1+s2)/(2R)` of the line's own curvature, which at even steps is the plain
/// second difference within `s²/R`. Uneven steps — every real line, wherever two vertices of a way are not a whole number of
/// [`super::STEP_M`] apart — would otherwise leave a row the line itself cannot keep.
///
/// A row whose three samples are all fixed is no row at all, and a row whose bounds the line itself already sits at is
/// widened to take the line as it is: a bend the corridor is not asked to change must never make the group unmeetable.
fn bend_rows(
    problem: &mut Problem,
    members: &[Member],
    walks: &[Walked],
    unknown: &[Vec<Option<usize>>],
    params: Params,
) {
    for (index, (member, walk)) in members.iter().zip(walks).enumerate() {
        let factor = if member.kind == Kind::Rail {
            params.rail_radius_factor
        } else {
            1.0
        };
        let radius = length_m(member.min_radius_m) * length_m(factor);
        if radius <= 0.0 {
            continue;
        }
        for k in 1..walk.at.len().saturating_sub(1) {
            let (Some(&before), Some(&here), Some(&after)) =
                (walk.at.get(k - 1), walk.at.get(k), walk.at.get(k + 1))
            else {
                continue;
            };
            // only where the line was within its bend before: a move must not make a line tighter than it was allowed to be
            if radius_at(before, here, after) < radius {
                continue;
            }
            let s1 = dist(before, here);
            let s2 = dist(after, here);
            if s1 <= 0.0 || s2 <= 0.0 {
                continue;
            }
            let mut terms: Vec<(usize, f64)> = Vec::new();
            for (sample, weight) in [(k - 1, s2), (k, -(s1 + s2)), (k + 1, s1)] {
                if let Some(id) = id_at(unknown, index, sample) {
                    terms.push((id, weight));
                }
            }
            if terms.is_empty() {
                continue;
            }
            let normal = walk.normal.get(k).copied().unwrap_or((0.0, 0.0));
            let own = s2 * (normal.0 * (before.0 - here.0) + normal.1 * (before.1 - here.1))
                + s1 * (normal.0 * (after.0 - here.0) + normal.1 * (after.1 - here.1));
            let allowed = s1 * s2 * (s1 + s2) / (2.0 * radius);
            problem.rows.push(Row {
                terms,
                lo: (-allowed - own).min(0.0),
                hi: (allowed - own).max(0.0),
            });
        }
    }
}

/// Adds the rows spec 5.3 gives a freed railway: its offset moves no more than [`Params::rail_slope_per_m`] per metre along
/// the line, so that a move of it is a long shift and not a step — the curve it makes may not be the train's to take.
fn slope_rows(
    problem: &mut Problem,
    members: &[Member],
    walks: &[Walked],
    unknown: &[Vec<Option<usize>>],
    params: Params,
) {
    let per_m = params.rail_slope_per_m;
    if !(params.rails_free && per_m.is_finite() && per_m > 0.0) {
        return;
    }
    for (index, ((member, walk), _)) in members.iter().zip(walks).zip(unknown).enumerate() {
        if member.kind != Kind::Rail {
            continue;
        }
        for k in 1..walk.at.len() {
            let (Some(&a), Some(&b)) = (walk.at.get(k - 1), walk.at.get(k)) else {
                continue;
            };
            let step = dist(a, b);
            if step <= 0.0 {
                continue;
            }
            let (Some(before), Some(here)) =
                (id_at(unknown, index, k - 1), id_at(unknown, index, k))
            else {
                continue;
            };
            let limit = per_m * step;
            problem.rows.push(Row {
                terms: vec![(before, 1.0), (here, -1.0)],
                lo: -limit,
                hi: limit,
            });
        }
    }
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
    unknown: &[Vec<Option<usize>>],
    free: &[Vec<bool>],
    x: &[f64],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
) -> Solution {
    let mut lines: Vec<Vec<Pt>> = Vec::with_capacity(members.len());
    let mut moved_m: Vec<f64> = Vec::with_capacity(members.len());
    for ((member, walk), (ids, may)) in members.iter().zip(walks).zip(unknown.iter().zip(free)) {
        if ids.iter().all(Option::is_none) {
            lines.push(member.line.clone());
            moved_m.push(0.0);
            continue;
        }
        let shift: Vec<f64> = ids
            .iter()
            .zip(walk.at.iter().zip(may))
            .map(|(id, (_, here))| match id {
                Some(id) => {
                    let value = x.get(*id).copied().unwrap_or(0.0);
                    // a sample that may not move is exactly zero, whatever the solver's tolerance left there
                    if *here && value.is_finite() {
                        value
                    } else {
                        0.0
                    }
                }
                None => 0.0,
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
