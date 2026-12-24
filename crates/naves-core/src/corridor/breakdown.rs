// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Why a run still lacks its room after the step, as one class for the whole run (plan Task 16, the breakdown of Task 11).
//!
//! The first breakdown (Task 11) put a run into the class of its worst sample only. Here **every** class is judged over the same
//! samples, the **extent** of the run: the samples of the line the run is measured along, within the run's own length of its worst
//! sample and within the room of the other line on level ground. A class holds when it holds at **half or more** of the extent's
//! samples (the move is read at each sample too: how far the moved line stands from the drawn one there, not how far it moved
//! somewhere else). In the order tried:
//!
//! 1. [`RunClass::Held`]: a [`super::Hold`] of either member covers the sample (the cause that covers most of them);
//! 2. [`RunClass::NoFreeMember`]: neither member may be moved at all;
//! 3. [`RunClass::NotMoved`]: no member that may move stands off its drawn line there (a rigid stretch of a node, a failed solve, a
//!    group that was given back);
//! 4. [`RunClass::AtLimit`]: a member that may move stands as far off its drawn line as it may;
//! 5. a member moved and the room is still short, so a row of the solve binds. The rows are **not reachable** from here (the report
//!    does not carry them), so these are read off the lines: [`RunClass::Slope`] where the room asked at the sample is more than the
//!    room on level ground (the ground is given), [`RunClass::Neighbour`] where a third member is also within its level room of the
//!    sample, [`RunClass::TightArcNearby`] where the move brought the line to its family's tightest arc, and [`RunClass::Other`].
//!
//! `TightArcNearby` is an **upper bound** on "a bend row binds": the solve's own rows are relaxed where the drawn line is tighter
//! than the limit and use the railway's radius factor, and none of that is read here. It is tried after the others so that it takes
//! only what they leave.

use std::collections::BTreeMap;

use super::{Cause, Ground, Member, Pt, Run, Side, facing_side, room};
use crate::rail::along_line;
use crate::railclear::{densify, distance_to, nearest};
use crate::smooth::radius_at;

/// A mover that stands off its drawn line by less than this, in metres, did not move.
pub const MOVED_M: f64 = 0.05;

/// How near a moved line may come to its tightest arc, as a factor of the arc, to count as at it.
const BEND_BOUND: f64 = 1.05;

/// How much more room than on level ground a sample has to ask for to be blamed on the slope, in metres.
const SLOPE_SHARE_M: f64 = 0.1;

/// The class of a run that still lacks its room (plan Task 16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RunClass {
    /// Half or more of the run lies in a hold of this cause.
    Held(Cause),
    /// Neither member of the pair may be moved: both are measured only.
    NoFreeMember,
    /// A member may move and none stands off its drawn line along the run.
    NotMoved,
    /// A member that may move stands as far off its drawn line as its limit allows.
    AtLimit,
    /// The room asked along the run is more than the room on level ground.
    Slope,
    /// A third member is also within its room of the run.
    Neighbour,
    /// The move brought a mover's line to its family's tightest arc along the run: an upper bound on a binding bend row.
    TightArcNearby,
    /// Moved, room still short, and none of the above.
    Other,
}

impl RunClass {
    /// A stable name for a report line: `held_bridge`, `at_limit`, `tight_arc_nearby_upper_bound`, and so on.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            RunClass::Held(cause) => format!("held_{cause:?}").to_lowercase(),
            RunClass::NoFreeMember => "no_free_member".to_owned(),
            RunClass::NotMoved => "not_moved".to_owned(),
            RunClass::AtLimit => "at_limit".to_owned(),
            RunClass::Slope => "slope".to_owned(),
            RunClass::Neighbour => "neighbour".to_owned(),
            RunClass::TightArcNearby => "tight_arc_nearby_upper_bound".to_owned(),
            RunClass::Other => "other".to_owned(),
        }
    }
}

/// The class of each run of `runs`, in their order. `members` are the lines the step made, `drawn` the lines they were drawn on
/// (the same order), `ground` the surface for the slope (without it no run is the slope's).
#[must_use]
pub fn classify_runs(
    members: &[Member],
    drawn: &[Vec<Pt>],
    ground: Option<&Ground<'_>>,
    runs: &[Run],
) -> Vec<RunClass> {
    runs.iter()
        .map(|run| classify(members, drawn, ground, run))
        .collect()
}

/// Whether `count` of `of` samples is half or more.
fn half(count: usize, of: usize) -> bool {
    of > 0 && count * 2 >= of
}

/// The class of one run.
fn classify(
    members: &[Member],
    drawn: &[Vec<Pt>],
    ground: Option<&Ground<'_>>,
    run: &Run,
) -> RunClass {
    let (Some(a), b) = (members.get(run.a), members.get(run.b)) else {
        return RunClass::Other;
    };
    let extent = extent_of(a, b, run);
    let n = extent.len();
    // 1. held: the cause of the most samples, if they are half of the extent or more
    let mut shares: BTreeMap<Cause, usize> = BTreeMap::new();
    for point in &extent {
        let hold_a = hold_at(a, along_line(&a.line, *point));
        let hold_b = b.and_then(|b| hold_at(b, along_line(&b.line, *point)));
        if let Some(cause) = hold_a.into_iter().chain(hold_b).min() {
            *shares.entry(cause).or_default() += 1;
        }
    }
    if half(shares.values().sum(), n)
        && let Some((cause, _)) = shares.iter().max_by(|x, y| x.1.cmp(y.1).then(y.0.cmp(x.0)))
    {
        return RunClass::Held(*cause);
    }
    // the members that may move, with the index of their drawn line
    let movers: Vec<(&Member, &[Pt])> = [(run.a, Some(a)), (run.b, b)]
        .into_iter()
        .filter_map(|(i, m)| Some((m?, drawn.get(i)?.as_slice())))
        .filter(|(m, _)| m.free)
        .collect();
    if movers.is_empty() {
        return RunClass::NoFreeMember;
    }
    // how far each mover stands off its drawn line at each sample, and whether its line was tightened to the limit there
    let at = |m: &Member, sample: Pt| -> Pt {
        if std::ptr::eq(m, a) {
            sample
        } else {
            nearest(sample, &m.line).map_or(sample, |(foot, _)| foot)
        }
    };
    let off = |(m, was): &(&Member, &[Pt]), sample: Pt| -> f64 {
        distance_to(at(m, sample), was).unwrap_or(0.0)
    };
    let still = extent
        .iter()
        .filter(|p| movers.iter().all(|mover| off(mover, **p) < MOVED_M))
        .count();
    if half(still, n) {
        return RunClass::NotMoved;
    }
    let limited = extent
        .iter()
        .filter(|p| {
            movers
                .iter()
                .any(|mover| off(mover, **p) >= mover.0.max_move_m - MOVED_M)
        })
        .count();
    if half(limited, n) {
        return RunClass::AtLimit;
    }
    if let (Some(b), Some(ground)) = (b, ground) {
        let sloped = extent
            .iter()
            .filter(|p| asks_slope(a, b, ground, **p))
            .count();
        if half(sloped, n) {
            return RunClass::Slope;
        }
    }
    let crowded = extent
        .iter()
        .filter(|p| third_near(members, run, **p))
        .count();
    if half(crowded, n) {
        return RunClass::Neighbour;
    }
    let tight = extent
        .iter()
        .filter(|p| movers.iter().any(|(m, was)| tightened(m, was, at(m, **p))))
        .count();
    if half(tight, n) {
        return RunClass::TightArcNearby;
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

/// The samples of the run on its first member: the line a, a point every [`super::STEP_M`] metres at most, within the run's own
/// length of its worst sample along the line, and within the room of b on level ground (all of them where b is an obstacle).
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

/// Whether the room the pair asks at `sample` of `a` is more than the room on level ground by [`SLOPE_SHARE_M`]: the slope's width
/// (spec 4.2), the larger of the two orders of the pair.
fn asks_slope(a: &Member, b: &Member, ground: &Ground<'_>, sample: Pt) -> bool {
    let Some((foot, _)) = nearest(sample, &b.line) else {
        return false;
    };
    let (Some(left), dz) = (
        facing_side(&a.line, &b.line, sample).map(|side| side == Side::Left),
        (ground.0)(sample) - (ground.0)(foot),
    ) else {
        return false;
    };
    let (along_a, along_b) = (along_line(&a.line, sample), along_line(&b.line, foot));
    let level = room(a, along_a, b, along_b, left, 0.0);
    // the other order has the pair's `b` first and sees `a` on the other side
    let level_back = room(b, along_b, a, along_a, !left, 0.0);
    (room(a, along_a, b, along_b, left, dz) - level)
        .max(room(b, along_b, a, along_a, !left, -dz) - level_back)
        > SLOPE_SHARE_M
}

/// Whether a member other than the pair lies within its level room of `sample`.
fn third_near(members: &[Member], run: &Run, sample: Pt) -> bool {
    let (Some(a), Some(b)) = (members.get(run.a), members.get(run.b)) else {
        return false;
    };
    members.iter().enumerate().any(|(i, third)| {
        i != run.a
            && i != run.b
            && !(third.kind == super::Kind::Rail && a.kind == super::Kind::Rail)
            && nearest(sample, &third.line)
                .is_some_and(|(_, d)| d <= a.half_m + a.margin_m + third.margin_m + third.half_m)
            && !std::ptr::eq(third, b)
    })
}

/// The radius of `line` about the point `p`: the circle through the three densified samples around the one nearest to it.
fn radius_near(line: &[Pt], p: Pt) -> f64 {
    let dense = densify(line);
    dense
        .windows(3)
        .filter_map(|w| match w {
            [x, y, z] => Some((((y.0 - p.0).hypot(y.1 - p.1)), radius_at(*x, *y, *z))),
            _ => None,
        })
        .min_by(|u, v| u.0.total_cmp(&v.0))
        .map_or(f64::INFINITY, |(_, radius)| radius)
}

/// Whether the move brought `member`'s line to its family's tightest arc at `p`: the moved line's arc is at the limit there and the
/// drawn line's was not (a corner the drawn line already had is the data's, not a row that binds).
fn tightened(member: &Member, drawn: &[Pt], p: Pt) -> bool {
    let limit = member.min_radius_m * BEND_BOUND;
    radius_near(&member.line, p) <= limit && radius_near(drawn, p) > limit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corridor::{Hold, Kind};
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

    /// A run of the road (index 0) against the track (index 1) at x = 100: the road lies 6 m from the track's centre.
    fn run() -> Run {
        // room on level ground: 3 + 1.5 + 2.0 + 2.5 = 9.0 from centre to centre
        Run {
            a: 0,
            b: 1,
            at: (100.0, 6.0),
            length_m: 40.0,
            from_m: 80.0,
            to_m: 120.0,
            gap_m: 0.5,
            short_m: 2.5,
            summed_m2: 100.0,
        }
    }

    /// The lines the members were drawn on: their own, with the line of member `moved` shifted by `dy` metres over x in
    /// `from..=to` (the road was moved there and nowhere else).
    fn drawn(members: &[Member], moved: usize, dy: f64, from: f64, to: f64) -> Vec<Vec<Pt>> {
        members
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let y = m.line[0].1;
                if i == moved {
                    vec![
                        (0.0, y),
                        (from, y),
                        (from, y + dy),
                        (to, y + dy),
                        (to, y),
                        (200.0, y),
                    ]
                } else {
                    m.line.clone()
                }
            })
            .collect()
    }

    fn same(members: &[Member]) -> Vec<Vec<Pt>> {
        members.iter().map(|m| m.line.clone()).collect()
    }

    fn classed(
        members: &[Member],
        drawn: &[Vec<Pt>],
        ground: Option<&Ground<'_>>,
        runs: &[Run],
    ) -> Vec<RunClass> {
        classify_runs(members, drawn, ground, runs)
    }

    fn fixed_rail() -> Member {
        let mut t = rail();
        t.free = false;
        t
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
        let m = [r, rail()];
        assert_eq!(
            classed(&m, &same(&m), None, &[run()]),
            vec![RunClass::Held(Cause::Bridge)]
        );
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
        let m = [r, fixed_rail()];
        // the road stands 3 m off its drawn line along the run: nothing else to blame
        let was = drawn(&m, 0, -3.0, 40.0, 160.0);
        assert_eq!(classed(&m, &was, None, &[run()]), vec![RunClass::Other]);
    }

    #[test]
    fn two_members_that_cannot_move_are_no_free_member() {
        let (mut r, mut t) = (road("road", 6.0), rail());
        (r.free, t.free) = (false, false);
        let m = [r, t];
        assert_eq!(
            classed(&m, &same(&m), None, &[run()]),
            vec![RunClass::NoFreeMember]
        );
    }

    #[test]
    fn a_free_road_that_did_not_move_is_not_moved() {
        let m = [road("road", 6.0), fixed_rail()];
        assert_eq!(
            classed(&m, &same(&m), None, &[run()]),
            vec![RunClass::NotMoved]
        );
    }

    #[test]
    fn a_road_moved_elsewhere_but_not_at_the_run_is_not_moved_there() {
        // moved 3 m over x 150..200 only: the run at x 100 (extent 60..140) stands on its drawn line
        let m = [road("road", 6.0), fixed_rail()];
        let was = drawn(&m, 0, -3.0, 150.0, 200.0);
        assert_eq!(classed(&m, &was, None, &[run()]), vec![RunClass::NotMoved]);
    }

    #[test]
    fn a_road_moved_as_far_as_it_may_at_the_run_is_at_its_limit() {
        let m = [road("road", 6.0), fixed_rail()];
        let was = drawn(&m, 0, -20.0, 40.0, 160.0);
        assert_eq!(classed(&m, &was, None, &[run()]), vec![RunClass::AtLimit]);
    }

    #[test]
    fn a_road_at_its_limit_only_elsewhere_is_not_at_its_limit_at_the_run() {
        let m = [road("road", 6.0), fixed_rail()];
        let was = drawn(&m, 0, -20.0, 150.0, 200.0);
        assert_ne!(classed(&m, &was, None, &[run()]), vec![RunClass::AtLimit]);
    }

    #[test]
    fn a_run_that_asks_more_than_the_level_room_over_its_extent_is_the_slopes() {
        let m = [road("road", 6.0), fixed_rail()];
        let was = drawn(&m, 0, -3.0, 40.0, 160.0);
        // the ground rises 4 m from the track to the road along the whole run
        let high = |p: Pt| if p.1 > 3.0 { 4.0 } else { 0.0 };
        let ground = Ground(&high);
        assert_eq!(
            classed(&m, &was, Some(&ground), &[run()]),
            vec![RunClass::Slope]
        );
        // level ground asks no more
        let level = |_: Pt| 0.0;
        let flat = Ground(&level);
        assert_ne!(
            classed(&m, &was, Some(&flat), &[run()]),
            vec![RunClass::Slope]
        );
    }

    #[test]
    fn a_slope_at_one_sample_only_is_not_the_runs() {
        let m = [road("road", 6.0), fixed_rail()];
        let was = drawn(&m, 0, -3.0, 40.0, 160.0);
        // only the worst sample (x 100) lies on higher ground
        let bump = |p: Pt| {
            if p.1 > 3.0 && (p.0 - 100.0).abs() < 2.0 {
                4.0
            } else {
                0.0
            }
        };
        let ground = Ground(&bump);
        assert_ne!(
            classed(&m, &was, Some(&ground), &[run()]),
            vec![RunClass::Slope]
        );
    }

    #[test]
    fn a_third_member_along_the_run_is_a_neighbour() {
        let m = [road("road", 6.0), fixed_rail(), {
            let mut third = road("other", 12.0);
            third.free = false;
            third
        }];
        let was = drawn(&m, 0, -3.0, 40.0, 160.0);
        assert_eq!(classed(&m, &was, None, &[run()])[0], RunClass::Neighbour);
    }

    #[test]
    fn a_move_that_brought_the_line_to_its_tightest_arc_is_a_tight_arc_nearby() {
        // a road that turns on a 20 m arc beside the track, 20 m being the family's tightest, drawn straight
        let arc: Vec<Pt> = (0..=20)
            .map(|i| {
                let a = f64::from(i) * 0.1;
                (100.0 + 20.0 * a.sin(), 26.0 - 20.0 * a.cos())
            })
            .collect();
        let m = [
            Member::road("road", arc, [NO_NODE; 2], 6.0, 20.0),
            fixed_rail(),
        ];
        let mut was = same(&m);
        was[0] = vec![(0.0, 8.0), (200.0, 8.0)];
        let mut at = run();
        at.length_m = 8.0;
        assert_eq!(
            classed(&m, &was, None, &[at]),
            vec![RunClass::TightArcNearby]
        );
    }

    #[test]
    fn a_corner_the_drawn_line_already_had_is_no_tight_arc() {
        // a straight road with one sharp vertex near the run, in the drawn line and the moved one alike
        let line = vec![
            (0.0, 6.0),
            (98.0, 6.0),
            (100.0, 7.0),
            (102.0, 6.0),
            (200.0, 6.0),
        ];
        let m = [
            Member::road("road", line.clone(), [NO_NODE; 2], 6.0, 20.0),
            fixed_rail(),
        ];
        // drawn 3 m off, with the same corner: the move did not make it
        let mut was = same(&m);
        was[0] = line.iter().map(|p| (p.0, p.1 + 3.0)).collect();
        let found = classed(&m, &was, None, &[run()]);
        assert_ne!(found, vec![RunClass::TightArcNearby], "{found:?}");
    }

    #[test]
    fn a_moved_road_with_nothing_to_blame_is_other() {
        let m = [road("road", 6.0), fixed_rail()];
        let was = drawn(&m, 0, -3.0, 40.0, 160.0);
        assert_eq!(classed(&m, &was, None, &[run()]), vec![RunClass::Other]);
    }

    #[test]
    fn names_are_stable() {
        assert_eq!(RunClass::Held(Cause::Bridge).name(), "held_bridge");
        assert_eq!(RunClass::AtLimit.name(), "at_limit");
        assert_eq!(
            RunClass::TightArcNearby.name(),
            "tight_arc_nearby_upper_bound"
        );
        let _ = Kind::Road;
    }
}
