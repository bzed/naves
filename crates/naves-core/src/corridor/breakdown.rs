// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Why a run still lacks its room after the step, as one class for the whole run (plan Task 16, the breakdown of Task 11).
//!
//! The first breakdown (Task 11) put a run into the class of its worst sample only, which overstated the held runs and
//! understated the slack. Here a run is looked at over its whole extent: the samples of the line it is measured along that lie
//! within the room of the other line, within the run's own length of its worst sample. The classes, in the order they are
//! tried:
//!
//! 1. [`RunClass::Held`]: at least half of the extent lies in a [`Hold`] of either member (the cause that holds most of it);
//! 2. [`RunClass::NoFreeMember`]: neither member may be moved at all;
//! 3. [`RunClass::NotMoved`]: a member may move, but none of them moved by more than [`MOVED_M`]: a rigid stretch of a
//!    node, a failed solve, a group that was given back;
//! 4. [`RunClass::AtLimit`]: a member that may move was moved as far as it may;
//! 5. a member moved and the room is still short, so a row of the solve binds. The rows are not seen from here; what is seen
//!    is what each of them leaves on the lines: [`RunClass::Bend`] where the moved line of a mover has an arc at its
//!    tightest, [`RunClass::Slope`] where the room asked at the worst sample is more than the room on level ground,
//!    [`RunClass::Neighbour`] where a third member is short of the same member within reach, and [`RunClass::Other`] for the
//!    rest. A run that fits several of them takes the first in that order.

use std::collections::BTreeMap;

use super::{Cause, Member, Pt, Run};
use crate::rail::along_line;
use crate::railclear::{densify, nearest};
use crate::smooth::radius_at;

/// A mover that moved by less than this, in metres, did not move.
pub const MOVED_M: f64 = 0.05;

/// How near a mover may come to its tightest arc, as a factor of the arc, to count as at it.
const BEND_BOUND: f64 = 1.05;

/// How much more room than on level ground a run has to ask for to be blamed on the slope, in metres.
const SLOPE_SHARE_M: f64 = 0.1;

/// How far from the worst sample of a run another run of the same member counts as a neighbour's, in metres.
const NEIGHBOUR_REACH_M: f64 = 20.0;

/// The class of a run that still lacks its room (plan Task 16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RunClass {
    /// Half or more of the run lies in a hold of this cause.
    Held(Cause),
    /// Neither member of the pair may be moved: both are measured only.
    NoFreeMember,
    /// A member may move and none did.
    NotMoved,
    /// A member that may move was moved as far as its limit allows.
    AtLimit,
    /// A mover's moved line is at its tightest arc where the run is.
    Bend,
    /// The room asked at the worst sample is more than the room on level ground.
    Slope,
    /// A third member is short of the same member within reach.
    Neighbour,
    /// Moved, room still short, and none of the above.
    Other,
}

impl RunClass {
    /// A stable name for a report line: `held_bridge`, `at_limit`, `bend`, and so on.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            RunClass::Held(cause) => format!("held_{cause:?}").to_lowercase(),
            RunClass::NoFreeMember => "no_free_member".to_owned(),
            RunClass::NotMoved => "not_moved".to_owned(),
            RunClass::AtLimit => "at_limit".to_owned(),
            RunClass::Bend => "bend".to_owned(),
            RunClass::Slope => "slope".to_owned(),
            RunClass::Neighbour => "neighbour".to_owned(),
            RunClass::Other => "other".to_owned(),
        }
    }
}

/// The class of each run of `runs`, in their order. `members` are the lines the step made, `moved` how far the step moved each
/// member at its furthest, by id (a member that is not in it did not move).
#[must_use]
pub fn classify_runs(
    members: &[Member],
    moved: &BTreeMap<String, f64>,
    runs: &[Run],
) -> Vec<RunClass> {
    runs.iter()
        .map(|run| classify(members, moved, runs, run))
        .collect()
}

/// The class of one run.
fn classify(
    members: &[Member],
    moved: &BTreeMap<String, f64>,
    runs: &[Run],
    run: &Run,
) -> RunClass {
    let (Some(a), b) = (members.get(run.a), members.get(run.b)) else {
        return RunClass::Other;
    };
    let extent = extent_of(a, b, run);
    // held: the cause of the most samples, if they are half of the extent or more
    let mut shares: BTreeMap<Cause, usize> = BTreeMap::new();
    for point in &extent {
        let hold_a = hold_at(a, along_line(&a.line, *point));
        let hold_b = b.and_then(|b| hold_at(b, along_line(&b.line, *point)));
        if let Some(cause) = hold_a.into_iter().chain(hold_b).min() {
            *shares.entry(cause).or_default() += 1;
        }
    }
    let held: usize = shares.values().sum();
    if !extent.is_empty() && held * 2 >= extent.len() {
        // the cause with the most samples; the least cause where they tie
        if let Some((cause, _)) = shares.iter().max_by(|x, y| x.1.cmp(y.1).then(y.0.cmp(x.0))) {
            return RunClass::Held(*cause);
        }
    }
    let movers: Vec<&Member> = [Some(a), b]
        .into_iter()
        .flatten()
        .filter(|m| m.free)
        .collect();
    if movers.is_empty() {
        return RunClass::NoFreeMember;
    }
    let furthest = |m: &Member| moved.get(&m.id).copied().unwrap_or(0.0);
    if movers.iter().all(|m| furthest(m) < MOVED_M) {
        return RunClass::NotMoved;
    }
    if movers.iter().any(|m| furthest(m) >= m.max_move_m - MOVED_M) {
        return RunClass::AtLimit;
    }
    if movers
        .iter()
        .filter(|m| furthest(m) >= MOVED_M)
        .any(|m| at_tightest_arc(m, run.at))
    {
        return RunClass::Bend;
    }
    if let Some(b) = b {
        // what the pair asks at the worst sample over the margins alone: the rest of it is the slope's width
        let asked_gap = run.gap_m + run.short_m;
        if asked_gap > a.margin_m + b.margin_m + SLOPE_SHARE_M {
            return RunClass::Slope;
        }
    }
    if has_neighbour(runs, run) {
        return RunClass::Neighbour;
    }
    RunClass::Other
}

/// The cause of the hold of `member` that covers `along` metres of its line, the least where several do.
fn hold_at(member: &Member, along: f64) -> Option<Cause> {
    member
        .holds
        .iter()
        .filter(|hold| hold.from_m <= along && along <= hold.to_m)
        .map(|hold| hold.cause)
        .min()
}

/// The samples of the run on its first member: the line a, a point every metre step, within the run's own length of its worst
/// sample along the line, and within the room of b on level ground (or all of them where b is an obstacle).
fn extent_of(a: &Member, b: Option<&Member>, run: &Run) -> Vec<Pt> {
    let at = along_line(&a.line, run.at);
    let reach = run.length_m.max(super::STEP_M);
    let level = b.map_or(f64::INFINITY, |b| {
        a.half_m + a.margin_m + b.margin_m + b.half_m
    });
    densify(&a.line)
        .into_iter()
        .filter(|p| (along_line(&a.line, *p) - at).abs() <= reach)
        .filter(|p| {
            b.is_none_or(|b| nearest(*p, &b.line).is_some_and(|(_, d)| d <= level + SLOPE_SHARE_M))
        })
        .collect()
}

/// Whether the line of `member` has an arc within [`BEND_BOUND`] of its tightest, within [`NEIGHBOUR_REACH_M`] of `at`.
fn at_tightest_arc(member: &Member, at: Pt) -> bool {
    let line = densify(&member.line);
    line.windows(3).any(|w| match w {
        [p, q, r] => {
            (q.0 - at.0).hypot(q.1 - at.1) <= NEIGHBOUR_REACH_M
                && radius_at(*p, *q, *r) <= member.min_radius_m * BEND_BOUND
        }
        _ => false,
    })
}

/// Whether another run of the same member lies within reach of the worst sample of `run`, against a third member.
fn has_neighbour(runs: &[Run], run: &Run) -> bool {
    runs.iter().any(|other| {
        let shares = [run.a, run.b]
            .into_iter()
            .any(|mine| mine == other.a || mine == other.b);
        let third = ![run.a, run.b].contains(&other.a) || ![run.a, run.b].contains(&other.b);
        shares && third && (other.at.0 - run.at.0).hypot(other.at.1 - run.at.1) <= NEIGHBOUR_REACH_M
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corridor::Hold;
    use crate::roadnet::NO_NODE;

    /// A straight line along x from `x0` to `x1` at height `y`.
    fn straight(y: f64, x0: f64, x1: f64) -> Vec<Pt> {
        vec![(x0, y), (x1, y)]
    }

    fn road(id: &str, y: f64) -> Member {
        Member::road(id, straight(y, 0.0, 200.0), [NO_NODE; 2], 6.0, 20.0)
    }

    fn rail() -> Member {
        Member::rail("rail", straight(0.0, 0.0, 200.0), [NO_NODE; 2], 5.0, 150.0)
    }

    /// A run of the road (index 0) against the track (index 1) at x = 100: the road lies 5 m from the track's centre.
    fn run() -> Run {
        // room on level ground: 3 + 1.5 + 2.0 + 2.5 = 9.0 from centre to centre; the road stands 6 m off
        Run {
            a: 0,
            b: 1,
            at: (100.0, 6.0),
            length_m: 40.0,
            gap_m: 0.5,
            short_m: 2.5,
            summed_m2: 100.0,
        }
    }

    fn classed(members: &[Member], moved: &[(&str, f64)], runs: &[Run]) -> Vec<RunClass> {
        let moved = moved.iter().map(|(id, m)| ((*id).to_owned(), *m)).collect();
        classify_runs(members, &moved, runs)
    }

    #[test]
    fn a_run_in_a_bridges_hold_is_held_by_the_bridge() {
        let mut r = road("road", 6.0);
        r.holds.push(Hold {
            from_m: 60.0,
            to_m: 140.0,
            cause: Cause::Bridge,
            by: "bridge".to_owned(),
        });
        let found = classed(&[r, rail()], &[], &[run()]);
        assert_eq!(found, vec![RunClass::Held(Cause::Bridge)]);
    }

    #[test]
    fn a_hold_over_less_than_half_of_the_run_does_not_hold_it() {
        let mut r = road("road", 6.0);
        r.holds.push(Hold {
            from_m: 95.0,
            to_m: 105.0,
            cause: Cause::Bridge,
            by: "bridge".to_owned(),
        });
        let found = classed(&[r, rail()], &[("road", 3.0)], &[run()]);
        assert_ne!(found, vec![RunClass::Held(Cause::Bridge)]);
    }

    #[test]
    fn two_members_that_cannot_move_are_no_free_member() {
        let (mut r, mut t) = (road("road", 6.0), rail());
        (r.free, t.free) = (false, false);
        assert_eq!(
            classed(&[r, t], &[], &[run()]),
            vec![RunClass::NoFreeMember]
        );
    }

    #[test]
    fn a_free_road_that_did_not_move_is_not_moved() {
        let mut t = rail();
        t.free = false;
        assert_eq!(
            classed(&[road("road", 6.0), t], &[], &[run()]),
            vec![RunClass::NotMoved]
        );
    }

    #[test]
    fn a_road_moved_as_far_as_it_may_is_at_its_limit() {
        let mut t = rail();
        t.free = false;
        assert_eq!(
            classed(&[road("road", 6.0), t], &[("road", 20.0)], &[run()]),
            vec![RunClass::AtLimit]
        );
    }

    #[test]
    fn a_moved_road_at_its_tightest_arc_is_a_bend() {
        // a road that turns on a 20 m arc beside the track, 20 m being the family's tightest
        let arc: Vec<Pt> = (0..=20)
            .map(|i| {
                let a = f64::from(i) * 0.1;
                (100.0 + 20.0 * a.sin(), 26.0 - 20.0 * a.cos())
            })
            .collect();
        let r = Member::road("road", arc, [NO_NODE; 2], 6.0, 20.0);
        let mut t = rail();
        t.free = false;
        let mut at = run();
        at.at = (100.0, 6.0);
        assert_eq!(
            classed(&[r, t], &[("road", 3.0)], &[at]),
            vec![RunClass::Bend]
        );
    }

    #[test]
    fn a_run_that_asks_more_than_the_level_room_is_the_slopes() {
        let mut t = rail();
        t.free = false;
        let mut asked = run();
        // the margins are 1.5 + 2.0: the run asks 3.0 + 1.5 over them
        asked.gap_m = 3.0;
        asked.short_m = 2.0;
        assert_eq!(
            classed(&[road("road", 6.0), t], &[("road", 3.0)], &[asked]),
            vec![RunClass::Slope]
        );
    }

    #[test]
    fn a_third_member_short_of_the_same_road_is_a_neighbour() {
        let mut t = rail();
        t.free = false;
        let mut flat = run();
        flat.gap_m = 0.5;
        flat.short_m = 2.0;
        let other = Run {
            a: 0,
            b: 2,
            at: (110.0, 6.0),
            ..flat.clone()
        };
        let mut third = road("other", -6.0);
        third.free = false;
        assert_eq!(
            classed(
                &[road("road", 6.0), t, third],
                &[("road", 3.0)],
                &[flat, other]
            )[0],
            RunClass::Neighbour
        );
    }

    #[test]
    fn a_moved_road_with_nothing_to_blame_is_other() {
        let mut t = rail();
        t.free = false;
        let mut flat = run();
        flat.gap_m = 0.5;
        flat.short_m = 2.0;
        assert_eq!(
            classed(&[road("road", 6.0), t], &[("road", 3.0)], &[flat]),
            vec![RunClass::Other]
        );
    }

    #[test]
    fn names_are_stable() {
        assert_eq!(RunClass::Held(Cause::Bridge).name(), "held_bridge");
        assert_eq!(RunClass::AtLimit.name(), "at_limit");
    }
}
