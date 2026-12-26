// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor step: the lines of the build that run side by side, and the room they make for each other (spec 5).
//!
//! [`members`] turns the road graph, the railways and the water lines of a build into the members the corridor step measures
//! and moves; [`run`] is the step itself: it holds what may not move (a bridge, a tunnel, a level crossing, a lot's street,
//! a roundabout, an end at the map's edge, a `naves:keep=yes` way), measures what the members lack of each other, solves
//! every group of them alone and puts the moved lines back into the graph and the railways.
//!
//! **The track is fitted first, plainly** (spec 5.1, ruling R18): the fit that chooses the widened curves runs before the step
//! measures anything, and the rail members are the lines it chose, so the room is made beside the track as it is built and
//! [`place_rails`](crate::generate) takes that fit instead of fitting again.
//!
//! Then the two passes of spec 5.3: the roads beside a track give way first (the track held), and only where a group of
//! neighbours still lacks more than `SECOND_PASS_M2` does the railway of the group move as a whole, with one refit. That move
//! is kept only when the fit of the moved lines has no new gap, kink or left-out stretch (ruling R53, now per group) and the
//! group lacks less than before; else one retry with the looser limits, else the first pass stands. A move that is not used is
//! recorded in [`CorridorCarry::refused`] with its cause.
//!
//! A build in which no two members are neighbours has no group: nothing is measured, nothing moves, and the graph and the
//! railways come back as they were — with the track fitted once. What the step did reaches `report.json` as the section
//! `corridor` ([`CorridorReport`]); what later stages read of it ([`CorridorCarry`]) does not.

mod explain;

use self::explain::{Explain, blocked_of, held_causes};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use naves_core::boxes::{Boxes, bounds_of};
use naves_core::catalog::PieceKind;
use naves_core::catalog::{Family, PieceCatalog};
use naves_core::corridor::{
    Areas, Broke, Cause, Channel, CorridorError, Dropped, END_CONTACT_M, Exception, Extra, Fold,
    Ground, Hold, Kind, Member, Obstacle, Params, Pt, Run, RunClass, Side, Solution, TAPER_M,
    WaterClass, classify_runs, conflicts, crossings, folds, mark_crossing_zones, neighbours,
    solve_among_until, water_breaks, water_intrusions,
};
use naves_core::features::{Feature, FeatureKind, WaterLine};
use naves_core::heightmap::Heightmap;
use naves_core::lot::{LotArea, contains};
use naves_core::rail::{RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M, along_line, point_along};
use naves_core::railclear::{STEP_M, densify, distance_to};
use naves_core::railwiden::{WidenCache, place_widened_rails_with};
use naves_core::reroute::{PLAN_BRIDGE_HOLD_M, PLAN_CROSSING_END_M};
use naves_core::roadfit::FitRules;
use naves_core::roadnet::lines_cross_at;
use naves_core::roadnet::{
    NO_NODE, Rails, RoadGraph, Stretch, join_rails, over_crossings, polyline_length, rings,
    road_rail_crossings,
};
use naves_core::stop::Stop;
use naves_core::water::LAKE_SHORE_TOLERANCE_M;
use naves_core::water::network::{FlowNetwork, Lake, Reach};
use rayon::prelude::*;
use tracing::warn;

use crate::generate::{BROKEN_HOPS_MAX, broken_by_pushes};

/// How far from a member an area of water counts as one it has to keep clear of, in metres: the furthest a member moves and
/// the widest room it asks of the bank.
const WATER_REACH_M: f64 = 40.0;

/// How many times a group is solved again after its solve put a line in a water area or made a move longer than its reason.
const DRY_ROUNDS: usize = 4;

/// How much further than the largest shortfall it was moved for a road may be moved, in metres (plan Task 16, part B3a). A
/// move removes a shortfall, and a road that is moved ten metres further than the shortfall it removes is a detour: it is the
/// pins of the crossing rule and the tapers of the window that make one (road 90238829 was moved 20 m over 136 m for a
/// shortfall of 5.6 m), and the detour costs earthwork and drivability elsewhere. 3 m is the room a taper needs to bring the
/// move back to the line, and the least a bend row leaves; the 20 m limit of a road's move ([`Member::max_move_m`]) stays.
pub const MOVE_SLACK_M: f64 = 3.0;

/// How far on each side of a point of a moved line that stands in a water area the line is held where it is drawn, in metres:
/// the length of line a step of the solve (4 m) and its bend rows need to come back out of the water.
const WET_HOLD_M: f64 = 12.0;

/// How near to a node a point in the water is the node's, in metres: the piece of a road at a node stands past the end of its
/// line, and a node that moves takes the ends of all its arms with it.
const NODE_REACH_M: f64 = 8.0;

/// The lines of `solution` as the build gets them: the ends of a member that stands at a node that moved are at the node
/// ([`move_stretches`]).
fn ends_at_nodes(members: &[Member], solution: &Solution) -> Vec<Vec<Pt>> {
    members
        .iter()
        .zip(&solution.lines)
        .map(|(member, line)| {
            let mut line = line.clone();
            if member.nodes[0] != NO_NODE
                && let Some(&at) = solution.nodes.get(&member.nodes[0])
                && let Some(first) = line.first_mut()
            {
                *first = at;
            }
            if member.nodes[1] != NO_NODE
                && let Some(&at) = solution.nodes.get(&member.nodes[1])
                && let Some(last) = line.last_mut()
            {
                *last = at;
            }
            line
        })
        .collect()
}

/// Whether `member`'s line, drawn as `was`, may become `line` without a point of it going into a water area of `areas` that it
/// was not in: the follow of an end under a road that moved ([`follow_moved_ends`]) is made after the solves, which cannot
/// see it.
fn follows_dry(member: &Member, was: &[Pt], line: &[Pt], areas: &Areas<'_>) -> bool {
    let near = areas.near(std::slice::from_ref(member), WATER_REACH_M);
    let drawn = Member {
        line: was.to_vec(),
        ..member.clone()
    };
    water_intrusions(
        std::slice::from_ref(&drawn),
        std::slice::from_ref(&line.to_vec()),
        &near,
    )
    .is_empty()
}

/// What the guarded solves of one build refused or could not mend, by member id.
#[derive(Debug, Default, Clone)]
struct GuardLog {
    /// The members that still stand in a water area after the last round, or that a water still breaks its rules with, with a
    /// place of it and what it is ([`Cause::Water`], [`Cause::OtherWater`], [`Cause::OffMap`], [`Cause::SelfCrossing`]).
    wet: BTreeMap<String, (Pt, Cause)>,
    /// The members whose move was refused because it was longer than the shortfall near it plus [`MOVE_SLACK_M`].
    long: BTreeSet<String>,
    /// The members whose line is still tied into a knot after the last round ([`folds`]), with the first knot.
    knots: BTreeMap<String, Fold>,
    /// Where the guard held a member of a solve, by its id, with the cause: what explains the runs that stay short there
    /// ([`explain`]).
    held: BTreeMap<String, Vec<Hold>>,
}

/// What is measured on the lines of a group before a solve moves them. The rounds, attempts and sub-groups of a group start
/// from the same lines again and again and differ only in what is held, on which none of this depends.
struct Measures {
    lines: Vec<Vec<Pt>>,
    neighbours: OnceLock<Vec<(usize, usize, usize, usize)>>,
    conflicts: OnceLock<Vec<Run>>,
    crossings: OnceLock<BTreeMap<(usize, usize), usize>>,
}

impl Measures {
    /// [`neighbours`] of `members`.
    fn neighbours(&self, members: &[Member]) -> &[(usize, usize, usize, usize)] {
        self.neighbours.get_or_init(|| neighbours(members))
    }

    /// [`conflicts`] of `members` with each other.
    fn conflicts(&self, members: &[Member], ground: Option<&Ground<'_>>) -> &[Run] {
        self.conflicts
            .get_or_init(|| conflicts(members, &[], ground))
    }

    /// [`crossings`] of `members`.
    fn crossings(&self, members: &[Member]) -> &BTreeMap<(usize, usize), usize> {
        self.crossings.get_or_init(|| crossings(members))
    }
}

/// The [`Measures`] of the lines one group had last.
#[derive(Default)]
struct Measured(std::sync::Mutex<Option<Arc<Measures>>>);

impl Measured {
    /// The measures of `members`, which are the group this is kept for: the ones made before if no line changed since.
    fn of(&self, members: &[Member]) -> Arc<Measures> {
        let mut last = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(last) = last.as_ref()
            && last.lines.len() == members.len()
            && last.lines.iter().zip(members).all(|(a, b)| *a == b.line)
        {
            return Arc::clone(last);
        }
        let new = Arc::new(Measures {
            lines: members.iter().map(|member| member.line.clone()).collect(),
            neighbours: OnceLock::new(),
            conflicts: OnceLock::new(),
            crossings: OnceLock::new(),
        });
        *last = Some(Arc::clone(&new));
        new
    }
}

/// The water areas a group keeps out of and where its guarded solves write what they refused.
///
/// A solve of the step is often thrown away (a crossing round, an attempt of the second pass): what it refused counts only
/// if the solve is kept. Each guarded solve keeps its own log with its lines, and [`Guard::commit`] writes the log of the one
/// that was kept into the build's.
struct Guard<'a> {
    /// The areas (spec 4.3).
    areas: &'a [Obstacle],
    /// The map's least and greatest corner in map metres, which no water leaves.
    map_m: (Pt, Pt),
    /// What was refused by the solves that were kept, for the report.
    log: &'a std::sync::Mutex<GuardLog>,
    /// The log of every solve made so far, with the lines it ended with and what it held.
    trials: std::sync::Mutex<Vec<Trial>>,
    /// Whether the water members are reaches that may move: then a road's move is bounded sample by sample by what it
    /// removes, so that a road is not held whole for a detour.
    reaches: bool,
    /// What was measured on the lines of the group.
    measured: Arc<Measured>,
    /// Whether the solves are still wanted.
    stop: Stop,
}

/// One solve the guard saw: the lines it ended with, what it refused and what it held.
type Trial = (Vec<Vec<Pt>>, GuardLog, Vec<Held>);

/// What the guard held of one member in a solve.
#[derive(Debug, Clone, Default, PartialEq)]
struct Held {
    /// The member did not move at all, though it was free.
    whole: bool,
    /// The windows the guard added along it.
    windows: Vec<Hold>,
}

impl<'a> Guard<'a> {
    /// A guard of `areas` that commits to `log`.
    fn new(
        areas: &'a [Obstacle],
        map_m: (Pt, Pt),
        log: &'a std::sync::Mutex<GuardLog>,
    ) -> Guard<'a> {
        Guard {
            areas,
            map_m,
            log,
            trials: std::sync::Mutex::new(Vec::new()),
            reaches: false,
            measured: Arc::default(),
            stop: Stop::NEVER,
        }
    }

    /// Notes what a solve that ended with `lines` refused.
    fn note(&self, lines: &[Vec<Pt>], log: GuardLog, held: Vec<Held>) {
        if let Ok(mut trials) = self.trials.lock() {
            trials.push((lines.to_vec(), log, held));
        }
    }

    /// What the solve that ended with `lines` refused and held.
    fn state_of(&self, lines: &[Vec<Pt>]) -> Option<(GuardLog, Vec<Held>)> {
        let trials = self.trials.lock().ok()?;
        trials
            .iter()
            .rev()
            .find(|(of, ..)| of == lines)
            .map(|(_, log, held)| (log.clone(), held.clone()))
    }

    /// The solve that ended with `lines` started from what earlier ones refused and held: `before` is its own too.
    fn inherit(&self, lines: &[Vec<Pt>], before: &(GuardLog, Vec<Held>)) {
        if let Ok(mut trials) = self.trials.lock()
            && let Some((_, log, held)) = trials.iter_mut().rev().find(|(of, ..)| of == lines)
        {
            let (before_log, before_held) = before;
            log.carry(before_log);
            for (held, earlier) in held.iter_mut().zip(before_held) {
                held.merge(earlier);
            }
        }
    }

    /// The solve with `solution` is the one the step keeps: what it refused goes to the build's log.
    fn commit(&self, solution: &Solution) {
        let Some((kept, _)) = self.state_of(&solution.lines) else {
            return;
        };
        if let Ok(mut log) = self.log.lock() {
            log.merge(&kept);
        }
    }
}

impl Held {
    /// Adds what `other` held.
    fn merge(&mut self, other: &Held) {
        self.whole |= other.whole;
        for window in &other.windows {
            if !self.windows.contains(window) {
                self.windows.push(window.clone());
            }
        }
    }
}

impl GuardLog {
    /// Adds the holds `other` posed, with their reasons: what a later solve started with. What `other` found in its lines
    /// (`wet`, `knots`) was of a solve that is thrown away.
    fn carry(&mut self, other: &GuardLog) {
        self.long.extend(other.long.iter().cloned());
        for (id, holds) in &other.held {
            let have = self.held.entry(id.clone()).or_default();
            for hold in holds {
                if !have.contains(hold) {
                    have.push(hold.clone());
                }
            }
        }
    }

    /// Adds what `other` refused; what is told already stays as it was told.
    fn merge(&mut self, other: &GuardLog) {
        for (id, found) in &other.wet {
            self.wet.entry(id.clone()).or_insert(*found);
        }
        for (id, knot) in &other.knots {
            self.knots.entry(id.clone()).or_insert(*knot);
        }
        self.carry(other);
    }
}

/// What the guard's solves of one group carry from one crossing round into the next (reaches only: without them the rounds
/// start from nothing otherwise, and find the same places again).
struct Carry {
    before: Option<(GuardLog, Vec<Held>)>,
}

impl Carry {
    /// What the rounds after the solve `first` start with.
    fn after(guard: Option<&Guard<'_>>, first: &Solution) -> Carry {
        Carry {
            before: guard
                .filter(|guard| guard.reaches)
                .and_then(|guard| guard.state_of(&first.lines)),
        }
    }

    /// Solves `lines` again with what the rounds before held, and keeps that with what this solve holds for the next.
    fn solve(
        &mut self,
        guard: &Guard<'_>,
        lines: &[Member],
        ground: Option<&Ground<'_>>,
    ) -> Option<Solution> {
        let again = self
            .before
            .as_ref()
            .map_or_else(|| lines.to_vec(), |(_, held)| held_again(lines, held));
        let solved = solve_dry(&again, guard, ground, Params::FIRST).ok()?;
        if let Some(before) = &self.before {
            guard.inherit(&solved.lines, before);
            self.before = guard.state_of(&solved.lines);
        }
        Some(solved)
    }
}

/// What the guard held of each member of `held`, which started as `members`.
fn held_of(held: &[Member], members: &[Member]) -> Vec<Held> {
    held.iter()
        .zip(members)
        .map(|(after, before)| Held {
            whole: before.free && !after.free,
            windows: after
                .holds
                .iter()
                .skip(before.holds.len())
                .cloned()
                .collect(),
        })
        .collect()
}

/// `lines` with what a solve before held of them ([`Held`], in the order of the lines).
fn held_again(lines: &[Member], held: &[Held]) -> Vec<Member> {
    let mut out = lines.to_vec();
    for (member, held) in out.iter_mut().zip(held) {
        member.free &= !held.whole;
        for window in &held.windows {
            if !member.holds.contains(window) {
                member.holds.push(window.clone());
            }
        }
    }
    out
}

/// How near the line of its member a place a solve found must still lie to be told, in metres.
const STILL_THERE_M: f64 = 0.5;

/// Whether the member `id` of `members` still passes `at`: a later pass may have moved it off what a solve found.
fn still_there(members: &[Member], id: &str, at: Pt) -> bool {
    members
        .iter()
        .find(|member| member.id == id)
        .and_then(|member| naves_core::railclear::distance_to(at, &member.line))
        .is_some_and(|d| d <= STILL_THERE_M)
}

/// The limits of the move of `member` along its line ([`Member::limits`]): at every step the shortfall near the place plus
/// [`MOVE_SLACK_M`], so that a move is as long as what it removes and no longer.
fn move_limits(
    member: &Member,
    places: &[Place],
    at_nodes: &BTreeMap<i64, f64>,
) -> Vec<(f64, f64)> {
    let length = polyline_length(&member.line);
    let steps = (length / LIMIT_STEP_M).ceil().max(1.0);
    let mut out = Vec::new();
    let mut t = 0.0;
    while t <= steps {
        let along = length * t / steps;
        out.push((
            along,
            allowed_move_m(member, length, along, places, at_nodes),
        ));
        t += 1.0;
    }
    out
}

/// Gives every free road of `held` its [`move_limits`], from the shortfalls `places` of `members`.
fn bound_moves(held: &mut [Member], members: &[Member], places: &[Vec<Place>]) {
    let at_nodes = node_shortfalls(members, places);
    for (member, places) in held.iter_mut().zip(places) {
        if member.free && member.kind == Kind::Road {
            member.limits = move_limits(member, places, &at_nodes);
        }
    }
}

/// The step between the limits of [`move_limits`], in metres.
const LIMIT_STEP_M: f64 = 2.0;

/// A part of a member's line that another member or an obstacle is too close to: where it lies along the line (`from` and `to`)
/// and how far the room is short there (`short`), all in metres.
#[derive(Debug, Clone, Copy)]
struct Place {
    from: f64,
    to: f64,
    short: f64,
}

/// The places each member of `members` is short of room, in the order of the members: what it is moved for. A run is
/// measured along one member; for the other the place is the part of its line the run's ends project onto.
///
/// `runs` are the [`conflicts`] of the members.
fn shortfall_places(members: &[Member], runs: &[Run]) -> Vec<Vec<Place>> {
    let mut out: Vec<Vec<Place>> = vec![Vec::new(); members.len()];
    for run in runs {
        if let Some(places) = out.get_mut(run.a) {
            places.push(Place {
                from: run.from_m.min(run.to_m),
                to: run.from_m.max(run.to_m),
                short: run.short_m,
            });
        }
        // for the other member the place is where the run's ends project onto its line
        if let (Some(this), Some(other)) = (members.get(run.a), members.get(run.b))
            && let Some(first) = along_nearest(&other.line, point_along(&this.line, run.from_m))
            && let Some(last) = along_nearest(&other.line, point_along(&this.line, run.to_m))
            && let Some(places) = out.get_mut(run.b)
        {
            places.push(Place {
                from: first.min(last),
                to: first.max(last),
                short: run.short_m,
            });
        }
    }
    out
}

/// The largest shortfall near each node that a member ends at, in metres: a node is moved for what any of the members that
/// meet at it is short of within [`TAPER_M`] of it, and takes the ends of all of them along.
fn node_shortfalls(members: &[Member], places: &[Vec<Place>]) -> BTreeMap<i64, f64> {
    let mut out: BTreeMap<i64, f64> = BTreeMap::new();
    for (member, places) in members.iter().zip(places) {
        let length = polyline_length(&member.line);
        for (end, node) in member.nodes.iter().enumerate() {
            if *node == NO_NODE {
                continue;
            }
            let near = places
                .iter()
                .filter(|place| {
                    if end == 0 {
                        place.from <= TAPER_M
                    } else {
                        place.to >= length - TAPER_M
                    }
                })
                .fold(0.0_f64, |most, place| most.max(place.short));
            let entry = out.entry(*node).or_insert(0.0);
            *entry = entry.max(near);
        }
    }
    out
}

/// How far the move of a point of a road may reach, in metres, at the point `along` of `member`'s line: the largest shortfall
/// within [`TAPER_M`] of it (the reach of a move of a sample, [`naves_core::corridor`]) or, within [`TAPER_M`] of an end at a
/// node, the largest shortfall near that node, plus [`MOVE_SLACK_M`].
fn allowed_move_m(
    member: &Member,
    length: f64,
    along: f64,
    places: &[Place],
    at_nodes: &BTreeMap<i64, f64>,
) -> f64 {
    let mut most = places
        .iter()
        .filter(|place| place.from - TAPER_M <= along && along <= place.to + TAPER_M)
        .fold(0.0_f64, |most, place| most.max(place.short));
    for (end, node) in member.nodes.iter().enumerate() {
        let near = if end == 0 {
            along <= TAPER_M
        } else {
            length - along <= TAPER_M
        };
        if near && let Some(short) = at_nodes.get(node) {
            most = most.max(*short);
        }
    }
    most + MOVE_SLACK_M
}

/// The members of `held` that `solution` moves further, somewhere, than the shortfall near that place allows
/// ([`allowed_move_m`]): roads that are free, since a held member was not moved for anything and a railway's move is the whole
/// chain's (spec 5.3). A detour is a big move where nothing is short; a road short over its whole length may move as far as
/// that, and the arm of a junction is carried as far as the junction is moved for.
fn long_moves(held: &[Member], solution: &Solution, places: &[Vec<Place>]) -> Vec<usize> {
    let at_nodes = node_shortfalls(held, places);
    let mut out = Vec::new();
    for (i, (member, line)) in held.iter().zip(&solution.lines).enumerate() {
        if member.kind != Kind::Road || !member.free {
            continue;
        }
        let Some(places) = places.get(i) else {
            continue;
        };
        let length = polyline_length(&member.line);
        let steps = (length / LONG_STEP_M).ceil().max(1.0);
        let mut t = 0.0;
        let mut long = false;
        while t <= steps && !long {
            let along = length * t / steps;
            let at = point_along(&member.line, along);
            if let Some(moved) = naves_core::railclear::distance_to(at, line) {
                long = moved > allowed_move_m(member, length, along, places, &at_nodes);
            }
            t += 1.0;
        }
        if long {
            out.push(i);
        }
    }
    out
}

/// The step between the points of a road whose move [`long_moves`] looks at, in metres.
const LONG_STEP_M: f64 = 4.0;

/// [`solve`] for a group, with its water areas kept as they are and its moves kept to what they are for (plan Task 16, part
/// B3a). A road that the solve moved much further than the shortfall it removes ([`MOVE_SLACK_M`]) stays where it is drawn. A
/// line that the solve put into a water area it was not in is held where it is drawn for [`WET_HOLD_M`] either side of every
/// point in the water, and the whole line if that did not take it out; the group is solved again each time, [`DRY_ROUNDS`]
/// at most. A line that the solve tied into a knot its drawn line does not have ([`folds`]: one leg of a hairpin moved onto the
/// other) is held the same way, because no piece follows a knot and the placement would run the road off its line. Water, knots
/// and refused detours share the rounds: a group that spends rounds on one has fewer for the others. What still stands in the
/// water or is still knotted after the last round is written to the guard's log (`corridor_in_water`, `corridor_knot`), and so
/// is what was refused: its runs keep their shortfall and their findings.
fn solve_dry(
    members: &[Member],
    guard: &Guard<'_>,
    ground: Option<&Ground<'_>>,
    params: Params,
) -> Result<Solution, CorridorError> {
    solve_dry_rounds(members, guard, ground, params, DRY_ROUNDS)
}

/// [`solve_dry`] with at most `rounds` solves after the first.
fn solve_dry_rounds(
    members: &[Member],
    guard: &Guard<'_>,
    ground: Option<&Ground<'_>>,
    params: Params,
    rounds: usize,
) -> Result<Solution, CorridorError> {
    let _span = tracing::debug_span!("fn.corridor.solve_dry").entered();
    // short links are bound with reaches only: without water the step moves as it did
    let params = Params {
        short_links: guard.reaches,
        ..params
    };
    let measures = guard.measured.of(members);
    let pairs = measures.neighbours(members);
    let mut held: Vec<Member> = members.to_vec();
    // the places each member is short are worked out when a road has moved further than the slack alone allows: no move
    // shorter than that can be a detour, and the measure is a full pass over the group
    let mut places: Option<Vec<Vec<Place>>> = None;
    let mut log = GuardLog::default();
    if guard.reaches {
        let found = places
            .get_or_insert_with(|| shortfall_places(members, measures.conflicts(members, ground)));
        bound_moves(&mut held, members, found);
    }
    let mut solution = {
        let _solve = tracing::debug_span!("fn.corridor.solve_dry.solve").entered();
        solve_among_until(&held, pairs, &[], ground, params, &guard.stop)?
    };
    // what made a member of this solve stay whole, the first that did; a detour is told as one, whatever else
    let mut whole_by: BTreeMap<usize, (Cause, String)> = BTreeMap::new();
    let mut detoured: BTreeSet<usize> = BTreeSet::new();
    for round in 0..=rounds {
        guard.stop.check()?;
        let (wet, knots, detours) = guard_round(
            &held,
            &solution,
            guard,
            (members, &measures),
            ground,
            &mut places,
        );
        if wet.is_empty() && knots.is_empty() && detours.is_empty() {
            break;
        }
        if round == rounds {
            for (i, points) in &wet {
                if let (Some(member), Some((at, cause, _))) = (held.get(*i), points.first()) {
                    log.wet.entry(member.id.clone()).or_insert((*at, *cause));
                }
            }
            for (i, found) in &knots {
                if let (Some(member), Some(&knot)) = (held.get(*i), found.first()) {
                    log.knots.entry(member.id.clone()).or_insert(knot);
                }
            }
            break;
        }
        // a knot is held like a point in the water: no piece follows it, and the placement runs the road off its line
        let mut troubled: BTreeMap<usize, Vec<Trouble>> = BTreeMap::new();
        for (i, points) in wet {
            troubled.entry(i).or_default().extend(points);
        }
        for (i, found) in knots {
            troubled.entry(i).or_default().extend(
                found
                    .iter()
                    .map(|knot| (knot.at, Cause::Knot, "a knot".to_owned())),
            );
        }
        hold_troubles(&mut held, &troubled, &mut whole_by);
        for &i in &detours {
            detoured.insert(i);
            if let Some(member) = held.get_mut(i) {
                member.free = false;
                log.long.insert(member.id.clone());
            }
        }
        solution = {
            let _solve = tracing::debug_span!("fn.corridor.solve_dry.solve").entered();
            solve_among_until(&held, pairs, &[], ground, params, &guard.stop)?
        };
    }
    for i in detoured {
        whole_by.insert(i, (Cause::Detour, "a detour".to_owned()));
    }
    log.held = held_causes(&held, members, &whole_by);
    guard.note(&solution.lines, log, held_of(&held, members));
    Ok(solution)
}

/// Holds each troubled member where it is in trouble: a window of [`WET_HOLD_M`] either side of the point, or the whole
/// line where the point is at a node or a window of an earlier round did not take it out; `whole_by` keeps what made it
/// stay whole, the first that did.
fn hold_troubles(
    held: &mut [Member],
    troubled: &BTreeMap<usize, Vec<Trouble>>,
    whole_by: &mut BTreeMap<usize, (Cause, String)>,
) {
    for (i, points) in troubled {
        let Some(member) = held.get_mut(*i) else {
            continue;
        };
        let length = polyline_length(&member.line);
        let mut whole = false;
        // the windows of the rounds before: a window held in this one is what the next round judges
        let before = member.holds.clone();
        for (at, cause, by) in points {
            let along = along_nearest(&member.line, *at).unwrap_or(0.0);
            // a point at a node is the node's: a window does not stop a node that moves, only holding the member does
            if (along <= NODE_REACH_M && member.nodes[0] != NO_NODE)
                || (length - along <= NODE_REACH_M && member.nodes[1] != NO_NODE)
            {
                whole = true;
                whole_by.entry(*i).or_insert((*cause, by.clone()));
                continue;
            }
            let covered = before
                .iter()
                .any(|hold| of_the_guard(hold.cause) && hold.from_m <= along && along <= hold.to_m);
            // a point inside a window of this round is the window's
            if !covered
                && member.holds.iter().any(|hold| {
                    of_the_guard(hold.cause) && hold.from_m <= along && along <= hold.to_m
                })
            {
                continue;
            }
            if covered {
                whole = true;
                whole_by.entry(*i).or_insert((*cause, by.clone()));
            } else {
                member.holds.push(Hold {
                    from_m: (along - WET_HOLD_M).max(0.0),
                    to_m: (along + WET_HOLD_M).min(length),
                    cause: *cause,
                    by: by.clone(),
                });
            }
        }
        if whole {
            member.free = false;
        }
    }
}

/// A place that troubles a solve: where, why, and what is in the way.
type Trouble = (Pt, Cause, String);

/// Whether `cause` is one the guard holds a member for, so that a window of it is the guard's own.
fn of_the_guard(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::Water | Cause::Knot | Cause::OtherWater | Cause::OffMap | Cause::SelfCrossing
    )
}

/// What one round of the guard finds: the members that stand in a water area, with the points there, the members whose line
/// the solve tied into a knot, with the knots, and the roads it moved further than the shortfall near them allows.
type GuardFound = (
    Vec<(usize, Vec<Trouble>)>,
    Vec<(usize, Vec<Fold>)>,
    Vec<usize>,
);

/// What one round of the guard finds on the solved lines of a group: the members that stand in a water area, the ones whose
/// line the solve tied into a knot, and the roads it moved further than the shortfall near them allows (`places` is worked
/// out once, on the first round that needs it). The lines are the members' ends taken to the nodes they moved to
/// ([`ends_at_nodes`]).
fn guard_round(
    held: &[Member],
    solution: &Solution,
    guard: &Guard<'_>,
    (members, measures): (&[Member], &Measures),
    ground: Option<&Ground<'_>>,
    places: &mut Option<Vec<Vec<Place>>>,
) -> GuardFound {
    let _span = tracing::debug_span!("fn.corridor.solve_dry.guards").entered();
    let lines = ends_at_nodes(held, solution);
    let mut wet: Vec<(usize, Vec<Trouble>)> = water_intrusions(held, &lines, guard.areas)
        .into_iter()
        .map(|(i, points)| {
            let points = points
                .into_iter()
                .map(|p| (p, Cause::Water, "water area".to_owned()))
                .collect();
            (i, points)
        })
        .collect();
    // the water's own rules: no line leaves the map, enters a lake it did not touch, runs into another water or crosses
    // itself (spec 8)
    for (i, found) in water_breaks(held, &lines, guard.areas, guard.map_m) {
        let id = held.get(i).map_or_else(String::new, |m| m.id.clone());
        let points = found
            .into_iter()
            .map(|(p, broke)| match broke {
                Broke::Area(area) => (p, Cause::Water, area),
                Broke::Water(other) => (p, Cause::OtherWater, other),
                Broke::OffMap => (p, Cause::OffMap, "the map's edge".to_owned()),
                Broke::Itself => (p, Cause::SelfCrossing, id.clone()),
            })
            .collect();
        wet.push((i, points));
    }
    let knots = folds(held, &lines);
    let far = held
        .iter()
        .zip(&solution.moved_m)
        .any(|(member, moved)| member.kind == Kind::Road && member.free && *moved > MOVE_SLACK_M);
    let detours = if far {
        let places = places
            .get_or_insert_with(|| shortfall_places(members, measures.conflicts(members, ground)));
        long_moves(held, solution, places)
    } else {
        Vec::new()
    };
    (wet, knots, detours)
}

/// What the corridor step needs of the build that the graph does not carry (spec 5.2): the lots, whose streets stay where they
/// are drawn, and the map's edge, where an end may not move.
pub struct Holds<'a> {
    /// The lots the lot stage took ([`naves_core::lot::assess`], empty when the stage is off): a stretch that lies inside one
    /// of them is held, with that lot's id as the cause's `by`. The test is [`naves_core::lot::contains`], the one the
    /// clean-up took the roads inside a lot out with, so both stages agree on what "inside a lot" is.
    pub lots: &'a [HeldLot<'a>],
    /// The map's extent in map metres: its least (x, y) and its greatest.
    pub map_m: (Pt, Pt),
    /// The flow network of the water stage. With it the water members are its reaches and may move (spec 8); without it
    /// they are the lines `run` is given and are measured only.
    pub network: Option<&'a FlowNetwork>,
    /// The water drawn as an area (lakes, ponds, rivers): the outlines that never move (spec 4.3). A member the solve of its
    /// group moves into one it did not stand in stays where it is drawn (`solve_dry`).
    pub areas: &'a [Obstacle],
}

/// A lot the lot stage took, with the box its outline is in: a road is held only if its middle lies in the lot, and the box
/// keeps the point-in-ring test for the lots that could hold it at all.
#[derive(Debug, Clone)]
pub struct HeldLot<'a> {
    /// The lot as the lot stage assessed it.
    pub area: &'a LotArea,
    /// The box of its outline: least x, least y, greatest x, greatest y.
    pub bounds: (f64, f64, f64, f64),
}

impl<'a> HeldLot<'a> {
    /// `area` with the box of its outer ring worked out once.
    #[must_use]
    pub fn new(area: &'a LotArea) -> HeldLot<'a> {
        let mut bounds = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in &area.outer {
            bounds = (
                bounds.0.min(p.0),
                bounds.1.min(p.1),
                bounds.2.max(p.0),
                bounds.3.max(p.1),
            );
        }
        HeldLot { area, bounds }
    }

    /// Whether `p` lies in the lot: its box first, its outline ([`naves_core::lot::contains`]) after.
    #[must_use]
    pub fn holds(&self, p: Pt) -> bool {
        self.bounds.0 <= p.0
            && p.0 <= self.bounds.2
            && self.bounds.1 <= p.1
            && p.1 <= self.bounds.3
            && contains(self.area, p)
    }
}

/// What the corridor step hands to the stages after it: the fit of the railway (plan Task 12), the moved water lines (plan
/// Task 18) and the moves the step would not use, with their cause (plan Task 15). None of it is written down — only
/// [`CorridorReport`] reaches `report.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CorridorCarry {
    /// The railway as the last fit of this step placed it; the placement of the track takes it instead of fitting again.
    pub rail_fit: Option<RailFit>,
    /// The reaches the step moved, by their id ([`Reach::id`]), with their new lines; empty without the water stage.
    pub water_lines: Vec<(String, Vec<Pt>)>,
    /// The nodes of the water the step moved, by their OpenStreetMap id, with their new places.
    pub water_nodes: Vec<(i64, Pt)>,
    /// The moves the step did not use, each with the run of [`CorridorReport::after`] it would have shortened, the cause and
    /// the id of the member it would have moved. Task 15's `exceptions` turn them into `corridor_exception` findings.
    pub refused: Vec<(usize, Cause, String)>,
}

/// The fit of the railway the corridor step took (plan Task 12): the stretches as it fitted them, the lines the track is
/// placed from and what the widening of the tight curves did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RailFit {
    /// The rail stretches with the lines the fit chose, in the order they were given.
    pub stretches: Vec<Stretch>,
    /// The track of every stretch: the pieces, or why it was left out.
    pub lines: Vec<naves_core::roadplace::RailLine>,
    /// What the widening of the tight curves did.
    pub widening: naves_core::railwiden::RailWidenReport,
}

/// What the corridor step needs to fit the railway plainly before it measures (spec 5.1, ruling R18): the switches of the fit
/// and the platforms the track's sides widen for.
pub struct RailSpec<'a> {
    /// Whether the small set may be used for a stretch (a spur, an industrial line).
    pub small_ok: &'a dyn Fn(&Stretch) -> bool,
    /// Whether a stretch is never widened (the trackbed of an abandoned line).
    pub skip_widen: &'a dyn Fn(&Stretch) -> bool,
    /// Whether a stretch carries no track at all (a tunnel, a trackbed).
    pub skip: &'a dyn Fn(&Stretch) -> bool,
    /// The nodes at which a stretch has to close on its line exactly.
    pub strict_nodes: &'a BTreeSet<i64>,
    /// The platforms beside the track: each widens the side of its track over its length (spec 4.1, ruling R43).
    pub platforms: &'a [PlatformLine],
    /// How many times a solve that would change a crossing is solved again with the members of the changed crossings held
    /// ([`CROSSING_ROUNDS`] in a build).
    pub crossing_rounds: usize,
    /// Whether the step is still wanted. Asked, it ends early and hands the roads back as they came: the caller throws them
    /// away.
    pub stop: Stop,
}

/// A platform as the corridor step measures it (spec 4.1, ruling R43): the track it lies beside, the part of that track's
/// stretch's line it covers, the side it lies on and how far its far edge stands from the track's centre line, in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct PlatformLine {
    /// The id of the rail stretch whose side it widens.
    pub own: String,
    /// Where it starts, in metres along that stretch's line.
    pub from_m: f64,
    /// Where it ends, in metres along that stretch's line.
    pub to_m: f64,
    /// The side of the track it lies on.
    pub side: Side,
    /// How far its far edge stands from the track's centre line, in metres: what the platform itself takes.
    pub far_m: f64,
}

/// A member that the corridor step moved (spec 5.5): a move is not a finding, so every moved member is listed.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    /// What moved.
    pub kind: Kind,
    /// Its id.
    pub id: String,
    /// The furthest any sample of its line was displaced, in metres: its move sideways and the slide along the line a node's
    /// move gives it, together. The 20 m a road may move bound the sideways part only ([`Moved::sideways_m`]).
    pub furthest_m: f64,
    /// How far it went sideways, in metres: the furthest any point of the line it was drawn on lies from its moved line, which
    /// is what [`naves_core::corridor::ROAD_MAX_MOVE_M`] bounds (task 16 B3d).
    pub sideways_m: f64,
    /// How much of its line was moved, in metres.
    pub length_m: f64,
}

/// What the corridor step made of a build (spec 5.5): where the members were short of each other before it and after, what
/// it moved and what it dropped. The ids name the members in the order of the build, then the obstacles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CorridorReport {
    /// Where the members and the obstacles were short of each other before the step (spec 5.2).
    pub before: Vec<Run>,
    /// Where they still are after it (spec 5.5).
    pub after: Vec<Run>,
    /// The members whose lines moved, in the order of the build.
    pub moved: Vec<Moved>,
    /// The minor roads the step cut out (spec 5.5); empty until the dropping exists (plan Task 15).
    pub dropped: Vec<Dropped>,
    /// The members in the order of the build, then the obstacles: what a [`Run`]'s indices name.
    pub ids: Vec<(Kind, String)>,
    /// The ids of the members that are abandoned trackbeds (held, and a path's room for the roads beside them).
    pub trackbeds: BTreeSet<String>,
    /// The holds the members carry into the step (spec 5.2), by member id: what the step is told stays where it is, and why.
    /// Not written to `report.json`.
    pub holds: BTreeMap<String, Vec<Hold>>,
    /// What the second pass of spec 5.3 did with each group of the step, in the order of the groups. Not written to
    /// `report.json` (the example `road-analysis` prints it); empty for a build in which no group was solved.
    pub pass2: Vec<Pass2Group>,
    /// The moves the step gave back because they would have made or removed a crossing (spec 5.2), in the order of the
    /// groups: every one, told once per build.
    pub reverted: Vec<Reverted>,
    /// Every crossing a solve of the step would have changed, per round: the members of it that were held at their input
    /// lines and re-solved, and the ones that were still changed after the last round and gave their group back. Not written
    /// to `report.json`.
    pub crossing_sites: Vec<CrossingSite>,
    /// The runs that still lack room and whose cause the step knows (spec 5.5, plan Task 15): what the build reports as a
    /// `corridor_exception` instead of a `road_rail_conflict`. A run without one stays a `road_rail_conflict`. Not written
    /// to `report.json`.
    pub exceptions: Vec<Exception>,
    /// The runs, or parts of runs, of a road or a railway against water that no cause explains, with the water stage on: the
    /// build reports them as `road_water_conflict` and `rail_water_conflict`. Not written to `report.json`.
    pub unexplained_water: Vec<Run>,
    /// The class of each run of [`CorridorReport::after`], in its order: why the run is still short ([`RunClass`], plan Task 16).
    /// Not written to `report.json`.
    pub classes: Vec<RunClass>,
    /// The railway stretches whose platform is **not** placed because the room it needs beside the track could not be made
    /// (spec 5.5, plan Task 16): filled by the build once the platforms are laid, since the corridor step does not know
    /// which of them stands. Every clearance run against `platform of <stretch>` is [`Cause::Platform`] for it
    /// ([`CorridorReport::platform_not_placed`]). Not written to `report.json`.
    pub unplaced_platforms: BTreeSet<String>,
    /// How many widenings of a stretch the fits of the step asked for and how many of those the widenings it had already
    /// made answered (`(calls, hits)`, plan Task 16, part B2): the step fits the railway up to eleven times, and a stretch
    /// whose line, ends, set and near roads did not change is not widened again. Not written to `report.json`.
    pub widen_memo: (u64, u64),
    /// The members that still stand in a water area after the step held them (plan Task 16, part B3a), by id and the place
    /// of one point in the water: what the build reports as `corridor_in_water`. The cause says what the line does there
    /// (a water area, another water, off the map, across itself). Not written to `report.json`.
    pub in_water: Vec<(String, Pt, Cause)>,
    /// The members whose move was longer than their shortfall plus [`MOVE_SLACK_M`] and stayed where they are drawn. Not
    /// written to `report.json`.
    pub refused_long: Vec<String>,
    /// The members whose moved line the step could not keep from tying into a knot that its drawn line does not have
    /// ([`folds`]), by id, with the knot's place and turn: what the build reports as `corridor_knot`. Not written to
    /// `report.json`.
    pub knots: Vec<(String, Fold)>,
}

/// A crossing a solve of the corridor step would have made or removed (spec 5.2), and what the step did about it.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossingSite {
    /// The pass whose solve it was.
    pub pass: RevertedIn,
    /// The round of the hold-and-solve loop: 0 is the solve as it came, 1 the first one with members held.
    pub round: usize,
    /// The two members, the lesser id first.
    pub members: (String, String),
    /// The place, in map metres.
    pub at: Pt,
    /// How often the two lines crossed before and how often after the solve.
    pub crossings: (usize, usize),
    /// Whether the place is an end-on contact (one line ends on the other, within [`END_CONTACT_M`] of an end of a line) and not a
    /// pass-through.
    pub end_on: bool,
    /// `true`: both members were held at their input lines for the next round; `false`: no round was left and the group (or
    /// sub-group) was given back.
    pub held: bool,
}

/// A move the corridor step gave back because it would have made or removed a crossing (spec 5.2): which pass gave it back,
/// where the crossing it would have changed is, and the two members whose crossing changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Reverted {
    /// The pass that gave the move back.
    pub pass: RevertedIn,
    /// The place of the crossing the move would have changed, in map metres.
    pub at: Pt,
    /// The ids of the two members whose crossing changed, the lesser id first.
    pub members: (String, String),
}

/// Which pass of the corridor step gave a move back ([`Reverted`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevertedIn {
    /// The first pass: the group keeps the lines it is drawn on.
    First,
    /// The second pass: the sub-group keeps the lines the first pass left it.
    Second,
}

impl RevertedIn {
    /// What the step kept instead of the move, for a report and a warning: `the group keeps the lines it is drawn on` or `the
    /// sub-group keeps the lines the first pass left it`.
    #[must_use]
    pub fn what_it_kept(self) -> &'static str {
        match self {
            RevertedIn::First => "the group keeps the lines it is drawn on",
            RevertedIn::Second => "the sub-group keeps the lines the first pass left it",
        }
    }

    /// Its name in `report.json`: `first` or `second`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            RevertedIn::First => "first",
            RevertedIn::Second => "second",
        }
    }
}

/// What the second pass did with one group (plan Task 12): whether it qualified and what each attempt came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Pass2Group {
    /// The ids of the railways of the group, in the order of the build.
    pub rails: Vec<String>,
    /// How many members the group has.
    pub members: usize,
    /// What the group lacked after the first pass, in square metres; `None` where the first pass had no solution for it.
    pub short_m2: Option<f64>,
    /// Why the second pass was not tried for the group; `None` when it qualified (a railway and more than 20 m² left).
    pub skipped: Option<Pass2Skip>,
    /// The sub-groups the second pass solved, in the order it solved them; empty where the group was skipped.
    pub subs: Vec<Pass2Sub>,
}

/// One sub-group of a group the second pass solved (ruling of fix round 4): the railway chains with a neighbour, the members
/// that lie next to them or share a node with them. Everything else of the group is held and has no unknowns.
#[derive(Debug, Clone, PartialEq)]
pub struct Pass2Sub {
    /// The ids of the railways of the sub-group, in the order of the build.
    pub rails: Vec<String>,
    /// How many members are free in it (the unknowns' owners; the rest of the group is held).
    pub members: usize,
    /// How many unknowns the last program of it had; 0 where none was solved.
    pub unknowns: usize,
    /// What the runs that touch the sub-group lacked before it was solved, in square metres: the measure its moves are judged
    /// by, before and after.
    pub before_m2: f64,
    /// The attempts, [`Params::SECOND`] first and the retry second, as far as they were made; empty where the sub-group
    /// lacked no more than the pass wants to make up.
    pub attempts: Vec<Pass2Attempt>,
}

impl Pass2Group {
    /// What the second pass came to for the group as a whole: kept at the first attempt or at the retry, else why not — a
    /// crossing a move would have changed (spec 5.2), else a break of the track, else a move that gained nothing, else a solve
    /// that failed or moved nothing.
    #[must_use]
    pub fn outcome(&self) -> Pass2Outcome {
        if self.skipped.is_some() {
            return Pass2Outcome::Skipped;
        }
        let kept_at = |params: &str| {
            self.subs.iter().any(|sub| {
                matches!(
                    sub.attempts.last(),
                    Some(Pass2Attempt { params: at, result: Pass2Result::Kept(_) }) if *at == params
                )
            })
        };
        let any = |test: fn(&Pass2Result) -> bool| {
            self.subs
                .iter()
                .flat_map(|sub| &sub.attempts)
                .any(|attempt| test(&attempt.result))
        };
        if kept_at("second") {
            Pass2Outcome::Kept
        } else if kept_at("retry") {
            Pass2Outcome::RetryKept
        } else if any(|r| matches!(r, Pass2Result::Crossing(_))) {
            Pass2Outcome::ChangedCrossing
        } else if any(|r| matches!(r, Pass2Result::Broken(..))) {
            Pass2Outcome::RefusedBreak
        } else if any(|r| matches!(r, Pass2Result::NoGain(_))) {
            Pass2Outcome::RefusedNoGain
        } else {
            Pass2Outcome::Failed
        }
    }
}

/// What the second pass came to for a group ([`Pass2Group::outcome`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass2Outcome {
    /// Not tried: the group did not qualify.
    Skipped,
    /// The move was kept at the first attempt.
    Kept,
    /// The move was kept at the retry.
    RetryKept,
    /// Refused: the fit of the moved lines breaks the track.
    RefusedBreak,
    /// Refused: the move breaks nothing but the group would lack no less.
    RefusedNoGain,
    /// Reverted: the move would have made or removed a crossing (spec 5.2), so the group keeps its lines.
    ChangedCrossing,
    /// The solve failed or left the railway where it is.
    Failed,
}

/// Why the second pass was not tried for a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass2Skip {
    /// The first pass had no solution for the group.
    NoSolution,
    /// The first pass gave its move back for a crossing it would have changed (spec 5.2), so the group keeps the lines it is
    /// drawn on and the second pass is not tried: its solve would free the same roads over the same crossing.
    Reverted,
    /// The group has no railway.
    NoRail,
    /// The group lacks no more than `SECOND_PASS_M2` after the first pass.
    Enough,
}

/// One attempt of the second pass for a group.
#[derive(Debug, Clone, PartialEq)]
pub struct Pass2Attempt {
    /// `second` or `retry`.
    pub params: &'static str,
    /// What it came to.
    pub result: Pass2Result,
}

/// What an attempt of the second pass came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Pass2Result {
    /// The move is kept; what the group lacks after it, in square metres.
    Kept(f64),
    /// The fit of the moved lines breaks the track (ruling R53): the ids that break, and what the group would lack.
    Broken(Vec<String>, f64),
    /// The move breaks nothing but the group would lack no less than it did: what it would lack.
    NoGain(f64),
    /// The move would have made or removed a crossing of the group (spec 5.2): the crossing it would have changed.
    Crossing(Reverted),
    /// The solve left the railway where it is.
    NoMove,
    /// The solve failed (a program that cannot be posed).
    SolveFailed,
}

impl CorridorReport {
    /// Where the first run that names the member `id` was before the step moved anything, in map metres.
    #[must_use]
    pub fn place_of(&self, id: &str) -> Option<Pt> {
        let index = self.ids.iter().position(|(_, name)| name == id)?;
        self.before
            .iter()
            .find(|run| run.a == index || run.b == index)
            .map(|run| run.at)
    }

    /// The exception of the run between the members `a` and `b` (in either order) that lies at `at` over `length_m`
    /// metres, as a clearance run of the placed track is measured: the one the step explains (spec 5.5, plan Task 15).
    ///
    /// A pair can have more than one run — one held in a bridge and one 300 m along with no cause — and only the one that
    /// is held is an exception. So the place has to match as well as the pair: the exception's place has to lie within the
    /// clearance run's own extent, or within [`EXCEPTION_MATCH_M`] of it where the run is shorter than that. `None`
    /// where the run is one the step cannot explain, which stays a `road_rail_conflict`.
    ///
    /// The members are matched by the **way** they belong to (the part of the id before the `:`) and not by the id of
    /// their stretch: a line that OpenStreetMap splits at a node is two stretches of one way, and the room a run of one
    /// of them lacks is the run the step made for the other (plan Task 16).
    #[must_use]
    pub fn explains(&self, a: &str, b: &str, at: Pt, length_m: f64) -> Option<&Exception> {
        // the run is never longer from its worst place than its own length, and the two lines are walked with different
        // steps: a run shorter than the tolerance still matches its own exception
        let reach = length_m.max(EXCEPTION_MATCH_M);
        let mut best: Option<(f64, &Exception)> = None;
        for exception in self.exceptions.iter().filter(|exception| {
            let [first, second] = [exception.run.a, exception.run.b]
                .map(|index| self.ids.get(index).map_or("", |(_, id)| id.as_str()));
            let (first, second) = (way_of(first), way_of(second));
            (first == way_of(a) && second == way_of(b))
                || (first == way_of(b) && second == way_of(a))
        }) {
            let away = (exception.run.at.0 - at.0).hypot(exception.run.at.1 - at.1);
            if away > reach {
                continue;
            }
            if best.is_none_or(|(have, _)| away < have) {
                best = Some((away, exception));
            }
        }
        best.map(|(_, exception)| exception)
    }

    /// The parts of the exceptions of the pair `a`/`b` that lie on the extent `from_m` to `to_m` of the line `line`, each with
    /// the stretch of that line it covers, in the order they lie along it (plan Task 16, fix round 1).
    ///
    /// This is what a clearance run is cut with ([`crate::generate::cut_clearance_run`]): a covered part is a
    /// `corridor_exception` of its own length and place, and every uncovered rest is a `road_rail_conflict`. The pair is
    /// matched by **way**, as [`CorridorReport::explains`] does, so that a run of another stretch of the same way is cut with
    /// the part too; the part's own extent ([`Exception::from_at`], [`Exception::to_at`]) is read onto `line` at the place
    /// nearest each of its ends.
    ///
    /// **No metre of `line` is covered twice**: the parts are sorted by where they start and each is clipped against the end
    /// of the one before it, so that one part never explains the same stretch of a run twice.
    #[must_use]
    pub fn overlaps(
        &self,
        a: &str,
        b: &str,
        line: &[Pt],
        from_m: f64,
        to_m: f64,
    ) -> Vec<(&Exception, f64, f64)> {
        let (lo, hi) = (from_m.min(to_m), from_m.max(to_m));
        let (want_a, want_b) = (way_of(a), way_of(b));
        let mut parts: Vec<(&Exception, f64, f64)> = self
            .exceptions
            .iter()
            .filter(|exception| {
                let [first, second] = [exception.run.a, exception.run.b]
                    .map(|index| self.ids.get(index).map_or("", |(_, id)| id.as_str()));
                let (first, second) = (way_of(first), way_of(second));
                (first == want_a && second == want_b) || (first == want_b && second == want_a)
            })
            .filter_map(|exception| {
                let start = along_line(line, exception.from_at);
                let end = along_line(line, exception.to_at);
                let (start, end) = (start.min(end).max(lo), start.max(end).min(hi));
                (end - start > 1e-6).then_some((exception, start, end))
            })
            .collect();
        parts.sort_by(|left, right| left.1.total_cmp(&right.1));
        let mut out: Vec<(&Exception, f64, f64)> = Vec::with_capacity(parts.len());
        let mut covered = lo;
        for (exception, start, end) in parts {
            let start = start.max(covered);
            if end - start <= 1e-6 {
                continue;
            }
            out.push((exception, start, end));
            covered = end;
        }
        out
    }

    /// Whether the platform of the railway stretch `own` is not placed because the room it needs beside its track could
    /// not be made (spec 5.5, plan Task 16). A clearance run of another track against `platform of <own>` is then the
    /// platform's ([`Cause::Platform`]), and what holds it is `own`.
    #[must_use]
    pub fn platform_not_placed(&self, own: &str) -> bool {
        self.unplaced_platforms.contains(own)
    }

    /// Whether the step had anything to do, and so whether the build writes the section `corridor` at all: a build in which
    /// no two members are neighbours has neither a run nor a move, and the `report.json` it had before.
    #[must_use]
    pub fn touched(&self) -> bool {
        !(self.before.is_empty()
            && self.after.is_empty()
            && self.moved.is_empty()
            && self.dropped.is_empty())
    }

    /// The section `corridor` of `build/report.json`, with the ids of every member a run names.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        let name = |i: usize| -> serde_json::Value {
            self.ids.get(i).map_or(
                serde_json::Value::Null,
                |(kind, id)| serde_json::json!({ "kind": kind_name_of(*kind), "id": id }),
            )
        };
        let runs = |runs: &[Run]| -> Vec<serde_json::Value> {
            runs.iter()
                .map(|run| {
                    serde_json::json!({
                        "a": name(run.a),
                        "b": name(run.b),
                        "x": run.at.0,
                        "y": run.at.1,
                        "gap_m": run.gap_m,
                        "short_m": run.short_m,
                        "length_m": run.length_m,
                        "summed_m2": run.summed_m2,
                    })
                })
                .collect()
        };
        serde_json::json!({
            "before": runs(&self.before),
            "after": runs(&self.after),
            "moved": self
                .moved
                .iter()
                .map(|moved| serde_json::json!({
                    "kind": kind_name_of(moved.kind),
                    "id": moved.id,
                    "furthest_m": moved.furthest_m,
                    "sideways_m": moved.sideways_m,
                    "length_m": moved.length_m,
                }))
                .collect::<Vec<_>>(),
            "dropped": self
                .dropped
                .iter()
                .map(|dropped| serde_json::json!({
                    "id": dropped.id,
                    "beside": dropped.beside,
                    "from_m": dropped.from,
                    "to_m": dropped.to,
                    "length_m": dropped.length_m,
                }))
                .collect::<Vec<_>>(),
            "reverted": self
                .reverted
                .iter()
                .map(|reverted| serde_json::json!({
                    "pass": reverted.pass.name(),
                    "a": reverted.members.0,
                    "b": reverted.members.1,
                    "x": reverted.at.0,
                    "y": reverted.at.1,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

/// The name of a [`Kind`]: `road`, `rail` or `water`, for the lines of a report and for a warning.
#[must_use]
pub fn kind_name_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Road => "road",
        Kind::Rail => "rail",
        Kind::Water => "water",
    }
}

/// How much of `was` moved, in metres: the length of its line whose samples the step left further than a centimetre from
/// the line it made of them.
fn moved_length_m(was: &[Pt], now: &[Pt]) -> f64 {
    let mut length = 0.0;
    for sample in densify(was) {
        if distance_to(sample, now).is_some_and(|d| d > MOVE_M) {
            length += STEP_M;
        }
    }
    length
}

/// A move below this, in metres, is no move: the member keeps its line (the tolerance the corridor's measurement works to).
const MOVE_M: f64 = 0.01;

/// How far from the place of a clearance run the place of the exception that explains it may lie, in metres
/// ([`CorridorReport::explains`]): a run and the exception over it cover the same part of the same two lines, but the
/// track's clearance is measured on the planned line and the run of the corridor step on its own samples, so the place
/// that is worst in each need not fall on the same metre. It is small on purpose: two runs of the same pair that are
/// apart stay apart, so a defect is not hidden behind the exception of the other run.
pub const EXCEPTION_MATCH_M: f64 = 10.0;

/// How long a rest of a clearance run may be and still belong to the exception part it touches, in metres
/// ([`crate::generate::cut_clearance_run`]): the corridor step measures its own run on its samples and the track's
/// clearance on the planned line, so the two ends of one cause do not fall on the same metre. A rest longer than this, or
/// one with no part beside it, is a run no cause holds. It is a length, not a place: it is no [`EXCEPTION_MATCH_M`].
pub const EXCEPTION_REST_JOIN_M: f64 = 10.0;

/// The way a member id belongs to: a stretch id is `<way>:<node>-<node>`, so the part before the first colon is the
/// OpenStreetMap way the stretch was cut from, and an id without one (a waterway's `<way>#<n>`, a platform's) is its own.
///
/// It is what [`CorridorReport::explains`] matches a run with: one way drawn as two stretches at a node is one line.
#[must_use]
pub fn way_of(id: &str) -> &str {
    id.split_once(':').map_or(id, |(way, _)| way)
}

/// The members of a build: its railways, then its roads, then its waterways, each in the order of the build. A run is
/// measured along its lower-indexed member, and spec 9 counts metres of track: so the railways come first.
///
/// A road is as wide as its family ([`naves_core::catalog::Family::width_m`]) and as tight in its bends as the catalog's
/// tightest arc for it; a railway's bed is [`RAIL_BED_SINGLE_M`] wide, or [`RAIL_BED_DOUBLE_M`] where `tracks` says the
/// stretch carries two, and it bends as tight as its own set's arc. A waterway's channel is [`Channel::of`] with its class and
/// the raw `width` tag of the way — never [`WaterLine::width`], whose 2, 6 and 10 m defaults are not the channel's (spec 4.3).
///
/// A way whose line leaves the map and comes back is several water lines, and they are named `<way>#<n>` for the n-th of them
/// in order: one id each, so that a report can tell them apart.
///
/// `water_free` says whether the water may be moved at all: it is `false` until the water stage exists (spec 8), and then a
/// water member is measured but never moved.
#[must_use]
pub fn members(
    graph: &RoadGraph,
    rails: &Rails,
    water: &[WaterLine],
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&Stretch) -> u8,
    water_free: bool,
) -> Vec<Member> {
    let mut out: Vec<Member> =
        Vec::with_capacity(graph.stretches.len() + rails.stretches.len() + water.len());
    let mut roads: Vec<Member> = Vec::with_capacity(graph.stretches.len());
    for stretch in &graph.stretches {
        let min_radius_m = catalog
            .tightest_arc(stretch.family)
            .unwrap_or(f64::INFINITY);
        let mut member = Member::road(
            &stretch.id,
            stretch.points.clone(),
            [stretch.start, stretch.end],
            stretch.family.width_m(),
            min_radius_m,
        );
        // a track, a service road or one no vehicle has to drive may be cut out where it lies in a railway's bed (spec 5.5)
        member.droppable = naves_core::corridor::droppable_stretch(stretch);
        roads.push(member);
    }
    for stretch in &rails.stretches {
        // a tunnel is under the ground and does not bend with the corridor
        if stretch.tunnel || !stretch.family.is_rail() {
            continue;
        }
        // an abandoned trackbed is laid as a path on its old line: it stays there, and a road keeps its side of it with the
        // room of a path (spec 5.2). It comes after the roads, so that the railways stay first
        // (no path is built over a trackbed that is a bridge in OpenStreetMap: `rail_bridge_not_built`, so it holds nothing; a
        // crossing with it is held all the same, from the stretches)
        if is_trackbed(stretch) {
            if stretch.bridge {
                continue;
            }
            roads.push(Member::trackbed(
                &stretch.id,
                stretch.points.clone(),
                [stretch.start, stretch.end],
                naves_core::rail::TRACKBED_PATH_M,
            ));
            continue;
        }
        let bed_m = if tracks(stretch) >= 2 {
            RAIL_BED_DOUBLE_M
        } else {
            RAIL_BED_SINGLE_M
        };
        let min_radius_m = naves_core::railwiden::min_rail_radius(catalog, stretch.family)
            .or_else(|| catalog.tightest_arc(stretch.family))
            .unwrap_or(f64::INFINITY);
        out.push(Member::rail(
            &stretch.id,
            stretch.points.clone(),
            [stretch.start, stretch.end],
            bed_m,
            min_radius_m,
        ));
    }
    let mut pieces: BTreeMap<i64, usize> = BTreeMap::new();
    out.extend(roads);
    for line in water {
        let class = class_of(line);
        let n = pieces.entry(line.way).or_insert(0);
        let id = format!("{}#{n}", line.way);
        *n += 1;
        let mut member = Member::water(
            &id,
            line.points.clone(),
            [naves_core::roadnet::NO_NODE; 2],
            Channel::of(class, line.width_m),
            class,
        );
        member.free = water_free;
        out.push(member);
    }
    out
}

/// The member a road or a railway of the map is for its room to water, before any stage made a stretch of it: a road as
/// wide as its family, a track with the bed of its tracks, an abandoned one as the path on its trackbed. `None` for what
/// is neither.
#[must_use]
pub fn way_member(feature: &Feature) -> Option<Member> {
    let none = [naves_core::roadnet::NO_NODE; 2];
    match feature.kind {
        FeatureKind::Road { family, .. } => Some(Member::road(
            &feature.id,
            feature.points.clone(),
            none,
            family.width_m(),
            f64::INFINITY,
        )),
        FeatureKind::Rail {
            trackbed_only: true,
            ..
        } => Some(Member::trackbed(
            &feature.id,
            feature.points.clone(),
            none,
            naves_core::rail::TRACKBED_PATH_M,
        )),
        FeatureKind::Rail { tracks, .. } => Some(Member::rail(
            &feature.id,
            feature.points.clone(),
            none,
            if tracks >= 2 {
                RAIL_BED_DOUBLE_M
            } else {
                RAIL_BED_SINGLE_M
            },
            f64::INFINITY,
        )),
        _ => None,
    }
}

/// The cross-section class of a water line (spec 4.3), as [`naves_core::features::water_class`] gives it: a river and
/// a canal are a river, a stream and a brook are streams unless they are marked `intermittent` or `seasonal`, and a
/// ditch, a drain and an intermittent stream are creeks.
///
/// The corridor step knows of no area of a river, so the one input it cannot give is whether the line lies in one
/// (`false` here): the water stage reads the areas and passes them to the same function (ruling F1).
#[must_use]
pub fn class_of(line: &WaterLine) -> WaterClass {
    line.class(false)
}

/// The holds a bridge and a tunnel set on the members of a build, each over the whole stretch and over the
/// [`PLAN_BRIDGE_HOLD_M`] of line that leads up to it (spec 5.2): what the height solve's bank ties are given, since no
/// tie may pull a deck to the line it passes over (plan Task 16, [`naves_core::corridor::bank_ties`]).
///
/// The corridor step itself sets every hold of a member ([`run`], which knows the lots and the map's edge too); this is
/// the part of them the height solve needs and the placement can give, since a tie is made from the lines as they are
/// placed and before the corridor step runs.
pub fn bridge_holds(members: &mut [Member], built: &RoadGraph, rails: &Rails) {
    let stretches: BTreeMap<&str, &Stretch> = built
        .stretches
        .iter()
        .chain(&rails.stretches)
        .map(|stretch| (stretch.id.as_str(), stretch))
        .collect();
    let sources = HoldSources::of(built, rails);
    for member in members.iter_mut() {
        let length = polyline_length(&member.line);
        if let Some(stretch) = stretches.get(member.id.as_str()).copied()
            && (stretch.bridge || stretch.tunnel)
        {
            let cause = if stretch.tunnel {
                Cause::Tunnel
            } else {
                Cause::Bridge
            };
            member.holds.push(Hold {
                from_m: 0.0,
                to_m: length,
                cause,
                by: stretch.id.clone(),
            });
        }
        if let Some(parts) = sources.approaches.get(&member.id) {
            for &(from_m, to_m, cause, ref by) in parts {
                member.holds.push(Hold {
                    from_m,
                    to_m,
                    cause,
                    by: by.clone(),
                });
            }
        }
    }
}

/// What a member of the build is: `road`, `rail` or `water`, for the lines of a report.
#[must_use]
pub fn kind_name(member: &Member) -> &'static str {
    kind_name_of(member.kind)
}

/// The members of the drawn water lines, for a build without the water stage: measured only (spec 8).
fn water_alone(
    water: &[WaterLine],
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&Stretch) -> u8,
) -> Vec<Member> {
    let graph = RoadGraph {
        stretches: Vec::new(),
        crossings: Vec::new(),
    };
    let rails = Rails {
        drawn_roads: BTreeMap::new(),
        stretches: Vec::new(),
        shared: Vec::new(),
        osm_lines: BTreeMap::new(),
        interrupted: BTreeSet::new(),
    };
    members(&graph, &rails, water, catalog, tracks, false)
}

/// Adds to `report` what the roads and railways of `built` lack to the channels of `water`, on their `drawn` lines before the
/// step and on the lines they have after it. The water takes no part in the step: only the report is told. A road the step
/// cut out has no run.
fn measure_apart(
    report: &mut CorridorReport,
    built: &[Member],
    drawn: &[Vec<Pt>],
    water: &[Member],
    ground: Option<&Ground<'_>>,
) {
    if water.is_empty() {
        return;
    }
    let first = built.len();
    let with_water =
        |lines: Vec<Member>| -> Vec<Member> { lines.into_iter().chain(water.to_vec()).collect() };
    let of_water = |all: &[Member]| -> Vec<Run> {
        conflicts(all, &[], ground)
            .into_iter()
            // one of the two is water, not both
            .filter(|run| (run.a >= first) != (run.b >= first))
            .filter(|run| {
                !report.dropped.iter().any(|cut| {
                    [run.a, run.b]
                        .iter()
                        .any(|&i| built.get(i).is_some_and(|member| member.id == cut.id))
                })
            })
            .collect()
    };
    let as_drawn = with_water(
        built
            .iter()
            .zip(drawn)
            .map(|(member, line)| Member {
                line: line.clone(),
                ..member.clone()
            })
            .collect(),
    );
    let as_built = with_water(built.to_vec());
    let lines: Vec<Vec<Pt>> = as_drawn.iter().map(|member| member.line.clone()).collect();
    let before = of_water(&as_drawn);
    let after = of_water(&as_built);
    report
        .classes
        .extend(classify_runs(&as_built, &lines, ground, &after));
    report.before.extend(before);
    report.after.extend(after);
    report
        .ids
        .extend(water.iter().map(|member| (member.kind, member.id.clone())));
}

/// The corridor step of one build (spec 5): the track fitted plainly, the members of `built`, `rails` and `water`, the holds of
/// `held` set on them, the groups of neighbours solved one by one and the moved lines put back into the graph and the railways.
///
/// A group is a set of members that are neighbours (spec 5.2, [`naves_core::corridor::neighbours`]) or that share an
/// OpenStreetMap node they may move. Each group is solved on its own in the pool the build already runs in, and the results
/// are collected in the order of the groups, so the same map gives the same bytes for any number of threads.
///
/// The nodes that moved go into every stretch that ends at them — the members' arms and the stretches that are no members — and
/// into [`Rails::shared`], so that no junction of the moved network is left open. A group that still lacks more than
/// `SECOND_PASS_M2` gets the second pass of spec 5.3, which frees its railway as a whole (see `second_pass`).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "the step in the order it takes: fit, holds, measure, groups, solve, second pass, put back, measure"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "one input per source and switch: the graph, the railways, the water, the catalog, the ground, the holds, the tracks and the fit"
)]
pub fn run(
    built: &RoadGraph,
    rails: &Rails,
    water: &[WaterLine],
    catalog: &PieceCatalog,
    base: &Heightmap,
    held: &Holds<'_>,
    tracks: &dyn Fn(&Stretch) -> u8,
    spec: &RailSpec<'_>,
) -> (RoadGraph, Rails, CorridorReport, CorridorCarry) {
    // the lines of the roads a widened curve of the railway must not cut across, as the placement gets them: the fit runs on
    // the lines as they are drawn, before the step moves any of them (spec 5.1)
    let road_lines = road_lines_of(built, &BTreeMap::new());
    // the widenings of every fit of this step: a stretch whose line, ends, set and near roads did not change is not widened
    // again (plan Task 16, part B2)
    let widen = std::cell::RefCell::new(WidenCache::new());
    // the plain fit first, so that the rail members are the lines the track is built from (spec 5.1, ruling R18)
    let mut fit = fit_rails(
        &rails.stretches,
        catalog,
        spec,
        &road_lines,
        &mut widen.borrow_mut(),
    );
    let fitted = with_fit(rails, &fit);
    let unfinished = || {
        let nothing = (CorridorReport::default(), CorridorCarry::default());
        (built.clone(), rails.clone(), nothing.0, nothing.1)
    };
    if spec.stop.asked() {
        return unfinished();
    }
    // with the water stage the water members are the reaches of its network, which may move. Without it the drawn water
    // lines take no part in the step, so that nothing moves, is held or is cut for them: they are measured apart, at its end
    // (`measure_apart`)
    let mut group_members = members(built, &fitted, &[], catalog, tracks, false);
    let apart = if held.network.is_some() {
        Vec::new()
    } else {
        water_alone(water, catalog, tracks)
    };
    if let Some(network) = held.network {
        group_members.extend(reach_members(network));
    }
    // with water lines in the solve a road may move far enough to get across a track whose widening already cuts it: the
    // line of the map is watched too (without the water stage the build stays as it was)
    if held.network.is_some() {
        keep_drawn_tracks(&mut group_members, rails);
    }
    platform_extras(&mut group_members, spec.platforms);
    hold_members(
        &mut group_members,
        built,
        rails,
        &trackbed_bridges(&fitted),
        held,
    );
    if let Some(network) = held.network {
        water_holds(&mut group_members, network);
        mark_crossing_zones(&mut group_members);
    }
    let member_holds: BTreeMap<String, Vec<Hold>> = group_members
        .iter()
        .filter(|member| !member.holds.is_empty())
        .map(|member| (member.id.clone(), member.holds.clone()))
        .collect();
    let report_ids: Vec<(Kind, String)> = group_members
        .iter()
        .map(|member| (member.kind, member.id.clone()))
        .collect();
    let trackbeds: BTreeSet<String> = group_members
        .iter()
        .filter(|member| member.trackbed)
        .map(|member| member.id.clone())
        .collect();
    let ground = |p: Pt| f64::from(base.sample(p.0, p.1).height);
    let ground = Ground(&ground);
    let before = conflicts(&group_members, &[], Some(&ground));
    let groups = groups_of(&group_members);
    if group_members.len() < 2 || groups.is_empty() {
        // nothing is solved, so nothing moved: what the step leaves behind is what it found, and the track's fit is the one it
        // was fitted with
        let lines: Vec<Vec<Pt>> = group_members
            .iter()
            .map(|member| member.line.clone())
            .collect();
        let mut report = CorridorReport {
            before: before.clone(),
            classes: classify_runs(&group_members, &lines, None, &before),
            after: before,
            ids: report_ids,
            trackbeds,
            holds: member_holds,
            widen_memo: widen.borrow().counts(),
            ..CorridorReport::default()
        };
        measure_apart(&mut report, &group_members, &lines, &apart, Some(&ground));
        return (
            built.clone(),
            fitted,
            report,
            CorridorCarry {
                rail_fit: Some(fit),
                ..CorridorCarry::default()
            },
        );
    }
    // the lines as they were drawn, before any solve: an end that lies under a road which moves goes with it (spec 5.3)
    let drawn: Vec<Vec<Pt>> = group_members
        .iter()
        .map(|member| member.line.clone())
        .collect();
    // the water areas each group keeps clear of: every move of a group is solved against the same ones
    let guard_log = std::sync::Mutex::new(GuardLog::default());
    let areas = Areas::of(held.areas);
    let group_water: Vec<Vec<Obstacle>> = groups
        .iter()
        .map(|group| areas.near(&group_lines(group, &group_members), WATER_REACH_M))
        .collect();
    let guards: Vec<Guard<'_>> = group_water
        .iter()
        .map(|water| Guard {
            reaches: held.network.is_some(),
            stop: spec.stop.clone(),
            ..Guard::new(water, held.map_m, &guard_log)
        })
        .collect();
    let solved: Vec<Result<Solution, CorridorError>> = groups
        .par_iter()
        .zip(&guards)
        .map(|(group, guard)| {
            let lines: Vec<Member> = group
                .iter()
                .filter_map(|&i| group_members.get(i).cloned())
                .collect();
            solve_dry(&lines, guard, Some(&ground), Params::FIRST)
        })
        .collect();
    // the moved line of every member, by id, and what moved it so that a report can say so
    let mut moved_lines: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
    let mut moved: Vec<Moved> = Vec::new();
    let mut nodes: BTreeMap<i64, Pt> = BTreeMap::new();
    // what each group still lacks after the first pass: what the second pass is judged against (spec 5.3)
    let mut left_m2: Vec<Option<f64>> = vec![None; groups.len()];
    // the crossing the first pass gave a group's move back for, where it did (spec 5.2)
    let mut first_reverted: Vec<Option<Reverted>> = vec![None; groups.len()];
    // every move the step gave back, in the order of the groups: told once at the end of the step
    let mut reverted: Vec<Reverted> = Vec::new();
    let mut crossing_sites: Vec<CrossingSite> = Vec::new();
    // the moves the step did not use, with the cause and the member that would have moved
    let mut refused_members: Vec<(usize, Cause, String)> = Vec::new();
    // what the crossing rule held in the first pass, by member id: the second pass starts with it held
    let mut carried_holds: BTreeMap<String, MemberHold> = BTreeMap::new();
    for (k, (group, solution)) in groups.iter().zip(&solved).enumerate() {
        if spec.stop.asked() {
            return unfinished();
        }
        // a group whose program has no solution keeps its lines: the room it lacks is reported, not made
        let solution = match solution {
            Ok(solution) => solution,
            Err(error) => {
                warn!(
                    ?error,
                    members = ?group
                        .iter()
                        .filter_map(|&i| group_members.get(i))
                        .map(|member| member.id.as_str())
                        .collect::<Vec<_>>(),
                    "the corridor step has no solution for a group: its lines stay where they are drawn"
                );
                continue;
            }
        };
        // the step may neither make nor remove a crossing (spec 5.2): a group whose solve would gives its lines back, and
        // what it lacks stays what it lacked. A group nothing moved in has none to compare
        let mut resolved: Option<Solution> = None;
        if solution.moved_m.iter().any(|&moved| moved > MOVE_M) {
            let current = group_lines(group, &group_members);
            // what the guard held in the solve before stays held in the next round
            let mut carry = Carry::after(guards.get(k), solution);
            let mut resolve = |lines: &[Member]| {
                // a program that cannot be posed is no solve: the group is given back (told by the caller)
                carry.solve(guards.get(k)?, lines, Some(&ground))
            };
            match hold_for_crossings(
                &current,
                solution,
                spec.crossing_rounds,
                &mut resolve,
                &mut crossing_sites,
            ) {
                Ok(settled) => {
                    resolved = settled.solve;
                    // what was held is a move the step did not use, and what the second pass starts from
                    refused_members.extend(settled.holds.refused(
                        group,
                        &current,
                        &CrossingHolds::default(),
                    ));
                    carried_holds.extend(settled.holds.by_id(&current));
                }
                Err(at) => {
                    if let Some(slot) = first_reverted.get_mut(k) {
                        *slot = Some(at);
                    }
                    continue;
                }
            }
        }
        let solution = resolved.as_ref().unwrap_or(solution);
        // what the solve that is kept refused is what the build is told of
        if let Some(guard) = guards.get(k) {
            guard.commit(solution);
        }
        if let Some(slot) = left_m2.get_mut(k) {
            *slot = Some(summed_m2(&solution.left));
        }
        apply(
            group,
            solution,
            &mut group_members,
            &drawn,
            Record {
                moved_lines: &mut moved_lines,
                moved: &mut moved,
                nodes: &mut nodes,
            },
        );
    }
    // the second pass of spec 5.3 for the groups whose railway may still make the room (see `second_pass`). The groups are
    // judged one after the other in the order of the groups, each on the fit with every move kept before it: a later group's
    // refit starts from the plain fit plus those moves, and never takes an earlier group's track back to its plain line
    let closure = |family: Family| FitRules::for_family(catalog, family).end_closure_m;
    let pass = RailPass {
        rails,
        catalog,
        spec,
        built,
        widen: &widen,
    };
    let mut kept_rails: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
    let plain = plain_rail_nodes(rails, spec.strict_nodes);
    let mut pass2: Vec<Pass2Group> = Vec::with_capacity(groups.len());
    for (k, group) in groups.iter().enumerate() {
        let short = left_m2.get(k).copied().flatten();
        let rail_ids: Vec<String> = group
            .iter()
            .filter(|&&i| is_rail(&group_members, i))
            .filter_map(|&i| group_members.get(i).map(|member| member.id.clone()))
            .collect();
        let mut entry = Pass2Group {
            rails: rail_ids,
            members: group.len(),
            short_m2: short,
            skipped: None,
            subs: Vec::new(),
        };
        let first = first_reverted.get(k).cloned().flatten();
        let skip = match short {
            None if first.is_some() => Some(Pass2Skip::Reverted),
            None => Some(Pass2Skip::NoSolution),
            Some(_) if entry.rails.is_empty() => Some(Pass2Skip::NoRail),
            Some(m2) if m2 <= SECOND_PASS_M2 => Some(Pass2Skip::Enough),
            Some(_) => None,
        };
        if short.is_none() || skip.is_some() {
            reverted.extend(first);
            entry.skipped = skip;
            pass2.push(entry);
            continue;
        }
        // the sub-groups of the group are solved one after the other, in the order of their railways, each on the members as
        // the ones before it left them; what is outside a sub-group is held there. The neighbourhoods are those of the lines
        // as they stand now: a sub-group is not worked out again after another one moved
        let at_start = group_lines(group, &group_members);
        let of_group = guards.get(k).map(|guard| Arc::clone(&guard.measured));
        let of_group = of_group.unwrap_or_default();
        let measures = of_group.of(&at_start);
        let pairs = measures.neighbours(&at_start);
        let whole = whole_rails(&at_start, &plain, pairs);
        let chains = rail_chains(&at_start, &plain);
        let subs = sub_groups(&at_start, &whole, &chains, pairs);
        for positions in &subs {
            if spec.stop.asked() {
                return unfinished();
            }
            let current = group_lines(group, &group_members);
            let sub = Sub {
                positions,
                whole: &whole,
                chains: &chains,
                before_m2: 0.0,
            };
            let before_m2 = sub.m2_of(of_group.of(&current).conflicts(&current, Some(&ground)));
            let sub = Sub { before_m2, ..sub };
            let mut record = Pass2Sub {
                rails: positions
                    .iter()
                    .filter_map(|&p| current.get(p))
                    .filter(|member| member.kind == Kind::Rail)
                    .map(|member| member.id.clone())
                    .collect(),
                members: positions.len(),
                unknowns: 0,
                before_m2,
                attempts: Vec::new(),
            };
            if before_m2 <= SECOND_PASS_M2 {
                entry.subs.push(record);
                continue;
            }
            let state = PassState {
                fit: &fit,
                kept_rails: &kept_rails,
                moved_lines: &moved_lines,
            };
            let sub_guard = Guard {
                reaches: held.network.is_some(),
                measured: Arc::clone(&of_group),
                stop: spec.stop.clone(),
                ..Guard::new(
                    group_water.get(k).map_or(&[][..], Vec::as_slice),
                    held.map_m,
                    &guard_log,
                )
            };
            // what each member has left of its move after the passes before: the limit bounds the move from the drawn line
            let limits: Vec<(usize, f64)> = group
                .iter()
                .filter_map(|&i| group_members.get(i).map(|member| (i, member.max_move_m)))
                .collect();
            for &(i, _) in &limits {
                if let (Some(member), Some(was)) = (group_members.get_mut(i), drawn.get(i)) {
                    member.max_move_m = left_to_move(member, was);
                }
            }
            let ((outcome, log), unknowns, sites) = second_pass(
                group,
                &mut group_members,
                &sub,
                &pass,
                &state,
                (&ground, &closure, &plain, &sub_guard),
                (&carried_holds, spec.crossing_rounds),
            );
            for &(i, limit) in &limits {
                if let Some(member) = group_members.get_mut(i) {
                    member.max_move_m = limit;
                }
            }
            record.attempts = log;
            record.unknowns = unknowns;
            crossing_sites.extend(sites);
            // a sub-group whose every attempt would have changed a crossing keeps the lines the first pass left it: that is a
            // move given back, and the build is told of it once at the end (spec 5.2). A retry that was kept is a move used
            reverted.extend(reverted_by_sub(&record.attempts));
            entry.subs.push(record);
            match outcome {
                Ok((refit, solution, refusals)) => {
                    sub_guard.commit(&solution);
                    for ((&index, line), &moved_m) in
                        group.iter().zip(&solution.lines).zip(&solution.moved_m)
                    {
                        if let Some(member) = group_members.get(index)
                            && member.kind == Kind::Rail
                            && moved_m > MOVE_M
                        {
                            kept_rails.insert(member.id.clone(), line.clone());
                        }
                    }
                    apply(
                        group,
                        &solution,
                        &mut group_members,
                        &drawn,
                        Record {
                            moved_lines: &mut moved_lines,
                            moved: &mut moved,
                            nodes: &mut nodes,
                        },
                    );
                    fit = refit;
                    refused_members.extend(refusals);
                }
                Err(refusals) => refused_members.extend(refusals),
            }
        }
        pass2.push(entry);
    }
    if spec.stop.asked() {
        return unfinished();
    }
    // the build is told once what the step gave back, with how many moves and the first of them (spec 5.2)
    warn_reverted(&reverted);
    // a road the first pass moved can lie across a curve the plain fit widened: the fit is made again with the roads as they
    // stand now (spec 5.3: the moved road lines change the candidate lines), as often as that can matter
    if fit.widening.curves > 0 && moved.iter().any(|entry| entry.kind == Kind::Road) {
        let candidate = pass.refit(&kept_rails, &road_lines_of(built, &moved_lines));
        fit = accept_refit(fit, candidate, &rails.stretches, &closure);
    }
    // an end drawn under a road that moved stays under it: the piece placed there is worked out again from the moved line,
    // and the road it belongs to is a moved member like any other (spec 5.5)
    for (index, line) in follow_moved_ends(&group_members, &drawn, &moved_lines, &nodes) {
        let (Some(member), Some(was)) = (group_members.get(index), drawn.get(index)) else {
            continue;
        };
        // an end that would follow its road into a water area stays where it is: the water never moves (spec 4.3), and the run
        // it is in stays reported
        if !follows_dry(member, was, &line, &areas) {
            continue;
        }
        let entry = Moved {
            kind: member.kind,
            id: member.id.clone(),
            furthest_m: furthest_of(was, &line),
            sideways_m: furthest_of(was, &line),
            length_m: moved_length_m(was, &line),
        };
        if let Some(member) = group_members.get_mut(index) {
            member.line.clone_from(&line);
        }
        moved_lines.insert(entry.id.clone(), line);
        match moved.iter_mut().find(|other| other.id == entry.id) {
            Some(other) => *other = entry,
            None => moved.push(entry),
        }
    }
    // what the step leaves behind, measured on the lines it made: a group that did not move keeps its runs here too
    let left = conflicts(&group_members, &[], Some(&ground));
    // a road that was moved as far as it may and is still short is the limit's: the step knows that cause (plan Task 15)
    if held.network.is_none() {
        at_limit(&mut refused_members, &group_members, &moved, &left);
    }
    moved.sort_by(|a, b| a.id.cmp(&b.id));
    let mut graph = built.clone();
    let mut out_rails = fitted.clone();
    // a move of water alone leaves the roads and the railways as they are
    let lines_moved = moved.iter().any(|entry| entry.kind != Kind::Water);
    if lines_moved {
        if held.network.is_some() {
            for stretch in &built.stretches {
                if moved_lines.contains_key(&stretch.id) {
                    out_rails
                        .drawn_roads
                        .entry(stretch.id.clone())
                        .or_insert_with(|| stretch.points.clone());
                }
            }
        }
        move_graph(&mut graph, &moved_lines, &nodes);
        move_stretches(&mut out_rails.stretches, &moved_lines, &nodes);
        // a stretch the step moved keeps the line it came in on as its line of OpenStreetMap (a crossing only the moved line makes
        // is none, and the room the track keeps from a road is measured against that line): the moved line is never taken for it
        for stretch in &out_rails.stretches {
            if let Some(was) = rails.stretches.iter().find(|other| other.id == stretch.id)
                && was.points != stretch.points
            {
                out_rails
                    .osm_lines
                    .entry(stretch.id.clone())
                    .or_insert_with(|| was.points.clone());
            }
        }
        // a road and a railway that shared a node keep sharing it: each node is put on the crossing of its own two moved lines,
        // looked for from the place it stood at (spec 5.4, plan Task 13). It happens before the posing below, so that the place a
        // node stood at is the one the lines are still judged by; the ends the solve itself moved then go with it
        // the nodes that had to keep their place are counted and told inside `reanchor_shared`, not here
        let _kept = out_rails.reanchor_shared(&graph.stretches, &built.stretches);
        for (point, node) in &mut out_rails.shared {
            if let Some(at) = nodes.get(node) {
                *point = *at;
            }
        }
    }
    // back towards the bed, so the cut is made that far out
    let cap_len = |family: Family| {
        catalog
            .pieces(family)
            .iter()
            .find(|piece| piece.kind == PieceKind::EndCap)
            .map_or(0.0, naves_core::catalog::RoadPiece::chord)
    };
    let (graph, dropped, kept) =
        naves_core::corridor::drop_in_beds(&graph, &group_members, &left, &cap_len);
    // the runs of a stretch that was cut out are none any more
    let after: Vec<Run> = left
        .into_iter()
        .filter(|run| {
            !dropped.iter().any(|cut| {
                group_members
                    .get(run.a)
                    .is_some_and(|member| member.id == cut.id)
                    || group_members
                        .get(run.b)
                        .is_some_and(|member| member.id == cut.id)
            })
        })
        .collect();
    // ruling R1: a crossing hold is the cause of a run only where the member it held stayed — a rail that the second pass
    // moved and kept is no exception for the crossing it was held at
    refused_members.retain(|(_, cause, id)| {
        *cause != Cause::Crossing
            || !moved
                .iter()
                .any(|entry| entry.id == *id && entry.furthest_m > MOVE_M)
    });
    // a run whose cause the step knows is a `corridor_exception`; one it cannot explain stays a `road_rail_conflict`
    let (refused, (exceptions, unexplained)) = if held.network.is_some() {
        // with water each cause covers the part of each run it was found at: `Explain::parts` finds them, the members'
        // holds among them. The other path, without water, is the `else` below, where `exceptions` reads the holds
        let parts = Explain {
            members: &group_members,
            drawn: &drawn,
            areas: held.areas,
            ground: &ground,
            blocked: &blocked_of(
                &guard_log,
                &carried_holds,
                &refused_members,
                &group_members,
                &drawn,
            ),
        }
        .parts(&after);
        let platforms = refused_runs(&[], &group_members, &after);
        let told = naves_core::corridor::exceptions_with(
            &group_members,
            &after,
            &kept,
            &platforms,
            &parts,
        );
        let mut refused = platforms;
        refused.extend(
            parts
                .into_iter()
                .map(|(run, _, _, cause, by)| (run, cause, by)),
        );
        (refused, told)
    } else {
        // the path without water: the refusals hold whole runs and `exceptions` reads the members' holds. With water the
        // causes are found by `Explain::parts` (above) and `exceptions_with` reads no hold
        let refused = refused_runs(&refused_members, &group_members, &after);
        // a water area still keeps a moved line out of the water: where it does, it is a hold of the line like another
        let blocked = blocked_of(
            &guard_log,
            &carried_holds,
            &refused_members,
            &group_members,
            &drawn,
        );
        let mut held_members = group_members.clone();
        for member in &mut held_members {
            member.holds.extend(
                blocked
                    .get(&member.id)
                    .into_iter()
                    .flatten()
                    .filter(|hold| hold.cause == Cause::Water)
                    .cloned(),
            );
        }
        let told = naves_core::corridor::exceptions(&held_members, &after, &kept, &refused);
        (refused, told)
    };
    let unexplained_water = if held.network.is_some() {
        unexplained
    } else {
        Vec::new()
    };
    let (water_lines, water_nodes) = water_moves(&group_members, &moved_lines, &nodes);
    // why each run is still short, by whole run (plan Task 16)
    let classes = classify_runs(&group_members, &drawn, Some(&ground), &after);
    let mut report = CorridorReport {
        before,
        after,
        classes,
        moved,
        dropped,
        ids: report_ids,
        trackbeds,
        holds: member_holds,
        pass2,
        reverted,
        crossing_sites,
        exceptions,
        unexplained_water,
        widen_memo: widen.borrow().counts(),
        // the platforms are laid after the step ran: the build fills this in (plan Task 16)
        unplaced_platforms: BTreeSet::new(),
        in_water: guard_log
            .lock()
            .map(|log| {
                log.wet
                    .iter()
                    .filter(|(id, (at, _))| {
                        held.network.is_none() || still_there(&group_members, id, *at)
                    })
                    .map(|(id, (at, cause))| (id.clone(), *at, *cause))
                    .collect()
            })
            .unwrap_or_default(),
        refused_long: guard_log
            .lock()
            .map(|log| log.long.iter().cloned().collect())
            .unwrap_or_default(),
        knots: guard_log
            .lock()
            .map(|log| {
                log.knots
                    .iter()
                    .filter(|(id, knot)| {
                        held.network.is_none() || still_there(&group_members, id, knot.at)
                    })
                    .map(|(id, knot)| (id.clone(), *knot))
                    .collect()
            })
            .unwrap_or_default(),
    };
    measure_apart(&mut report, &group_members, &drawn, &apart, Some(&ground));
    let carry = CorridorCarry {
        rail_fit: Some(fit),
        refused,
        water_lines,
        water_nodes,
    };
    if !lines_moved {
        // nothing moved, so the rails are the ones the plain fit made
        return (graph, fitted, report, carry);
    }
    (graph, out_rails, report, carry)
}

/// The members of the reaches of `network`, which may move (spec 8): each with its class and channel, its id and nodes. A
/// reach in a culvert carries no water at the surface: it is a fixed line that asks no room, so that a crossing with it is
/// watched like any other; [`water_holds`] holds what joins it.
fn reach_members(network: &FlowNetwork) -> Vec<Member> {
    network
        .reaches
        .iter()
        .filter(|reach| reach.points.len() > 1)
        .map(|reach| {
            let mut member = Member::water(
                &reach.id,
                reach.points.clone(),
                reach.nodes,
                reach.channel,
                reach.class,
            );
            member.reach = true;
            member.culvert = !reach.culverts.is_empty();
            member.free = !member.culvert;
            member
        })
        .collect()
}

/// How far from a waterfall, a weir, a dam, a lock gate or a ford, and how far up from a lake's shore, a reach stays where
/// it is, in metres.
const WATER_HOLD_M: f64 = 10.0;

/// The holds of the water members (spec 8): a reach in a river area whole; the last [`WATER_HOLD_M`] at a lake's shore, at
/// a node a culvert shares and either side of a waterfall, a weir, a dam, a lock gate or a ford; and, where a road or a
/// railway crosses water, [`PLAN_CROSSING_END_M`] either side of the place on both lines, as two crossing lines are held.
fn water_holds(members: &mut [Member], network: &FlowNetwork) {
    let reaches: BTreeMap<&str, &Reach> = network
        .reaches
        .iter()
        .map(|reach| (reach.id.as_str(), reach))
        .collect();
    let culvert_nodes: BTreeMap<i64, &str> = network
        .reaches
        .iter()
        .filter(|reach| !reach.culverts.is_empty())
        .flat_map(|reach| reach.nodes.map(|node| (node, reach.id.as_str())))
        .filter(|(node, _)| *node != NO_NODE)
        .collect();
    let lakes: Vec<&Lake> = network.lakes.iter().filter(|l| l.has_level()).collect();
    // the shore of an island is a shore of the lake too
    let shores: Vec<Vec<Pt>> = lakes
        .iter()
        .map(|lake| {
            let islands = lake.holes.iter().flatten();
            lake.outline.iter().chain(islands).copied().collect()
        })
        .collect();
    let shores = Boxes::of(shores.iter().map(Vec::as_slice));
    for member in members.iter_mut().filter(|m| m.kind == Kind::Water) {
        let Some(reach) = reaches.get(member.id.as_str()) else {
            continue;
        };
        let length = polyline_length(&member.line);
        let hold = |from_m: f64, to_m: f64, cause: Cause, by: &str| Hold {
            from_m: from_m.max(0.0),
            to_m: to_m.min(length),
            cause,
            by: by.to_owned(),
        };
        let mut found = Vec::new();
        if reach.in_area {
            found.push(hold(0.0, length, Cause::WaterArea, "river area"));
        }
        let ends = [
            (member.line.first(), reach.nodes[0], 0.0, WATER_HOLD_M),
            (
                member.line.last(),
                reach.nodes[1],
                length - WATER_HOLD_M,
                length,
            ),
        ];
        for (end, node, from_m, to_m) in ends {
            let Some(&end) = end else {
                continue;
            };
            let near = shores.near(bounds_of(&[end], 2.0 * LAKE_SHORE_TOLERANCE_M));
            if let Some(lake) = near
                .into_iter()
                .filter_map(|k| lakes.get(k))
                .find(|lake| lake.holds(end))
            {
                found.push(hold(from_m, to_m, Cause::WaterArea, &lake.id));
            }
            if let Some(culvert) = culvert_nodes.get(&node) {
                found.push(hold(from_m, to_m, Cause::WaterStructure, culvert));
            }
        }
        for &(share, step, _) in &reach.steps {
            let at = share.clamp(0.0, 1.0) * length;
            found.push(hold(
                at - WATER_HOLD_M,
                at + WATER_HOLD_M,
                Cause::WaterStructure,
                step.name(),
            ));
        }
        member.holds.extend(found);
    }
    hold_water_crossings(members, network);
}

/// The holds where a road or a railway crosses a reach, culvert or not, [`PLAN_CROSSING_END_M`] either side on both lines,
/// so that the crossing stands where its bridge or culvert goes.
fn hold_water_crossings(members: &mut [Member], network: &FlowNetwork) {
    let boxes = Boxes::of(members.iter().map(|m| m.line.as_slice()));
    let water: BTreeMap<&str, usize> = members
        .iter()
        .enumerate()
        .filter(|(_, m)| m.kind == Kind::Water)
        .map(|(i, m)| (m.id.as_str(), i))
        .collect();
    let mut holds: Vec<(usize, Pt, String)> = Vec::new();
    for reach in &network.reaches {
        for i in boxes.near(bounds_of(&reach.points, 0.0)) {
            let Some(member) = members.get(i).filter(|m| m.kind != Kind::Water) else {
                continue;
            };
            for at in lines_cross_at(&member.line, &reach.points) {
                holds.push((i, at, reach.id.clone()));
                if let Some(&w) = water.get(reach.id.as_str()) {
                    holds.push((w, at, member.id.clone()));
                }
            }
        }
    }
    for (i, at, by) in holds {
        let Some(member) = members.get_mut(i) else {
            continue;
        };
        let along = along_line(&member.line, at);
        let length = polyline_length(&member.line);
        member.holds.push(Hold {
            from_m: (along - PLAN_CROSSING_END_M).max(0.0),
            to_m: (along + PLAN_CROSSING_END_M).min(length),
            cause: Cause::Crossing,
            by,
        });
    }
}

/// What the step moved of the water, for the flow network (spec 8): the lines of the moved reaches, ending where their
/// nodes went, and the moved nodes of the water.
#[expect(
    clippy::type_complexity,
    reason = "the two lists the flow network takes back"
)]
fn water_moves(
    members: &[Member],
    moved_lines: &BTreeMap<String, Vec<Pt>>,
    nodes: &BTreeMap<i64, Pt>,
) -> (Vec<(String, Vec<Pt>)>, Vec<(i64, Pt)>) {
    let water = || members.iter().filter(|m| m.kind == Kind::Water);
    let lines = water()
        .filter_map(|member| {
            let mut line = moved_lines.get(&member.id)?.clone();
            if let (Some(at), Some(first)) = (nodes.get(&member.nodes[0]), line.first_mut()) {
                *first = *at;
            }
            if let (Some(at), Some(last)) = (nodes.get(&member.nodes[1]), line.last_mut()) {
                *last = *at;
            }
            Some((member.id.clone(), line))
        })
        .collect();
    let ends: BTreeSet<i64> = water().flat_map(|m| m.nodes).collect();
    let moved = nodes
        .iter()
        .filter(|(id, _)| ends.contains(id))
        .map(|(id, at)| (*id, *at))
        .collect();
    (lines, moved)
}

/// Records [`Cause::AtLimit`] for every run of `left` whose free member was moved as far as its [`Member::max_move_m`]
/// allows: the room it still lacks is the limit's (spec 5.5, plan Task 15).
fn at_limit(
    refused: &mut Vec<(usize, Cause, String)>,
    members: &[Member],
    moved: &[Moved],
    left: &[Run],
) {
    for run in left {
        for index in [run.a, run.b] {
            let Some(member) = members.get(index) else {
                continue;
            };
            if member.kind != Kind::Road || !member.free {
                continue;
            }
            let at_limit = moved.iter().any(|entry| {
                entry.id == member.id && entry.sideways_m >= member.max_move_m - AT_LIMIT_M
            });
            if at_limit {
                refused.push((index, Cause::AtLimit, member.id.clone()));
            }
        }
    }
}

/// How far short of its [`Member::max_move_m`] a member may have stopped, in metres, and still count as moved as far as
/// it may.
const AT_LIMIT_M: f64 = 0.05;

/// How much a group of members still lacks after a pass, in square metres: the shortfall of every run of the pass times the
/// length of the line it runs over (spec 5.3, the measure the second pass is judged by).
fn summed_m2(left: &[Run]) -> f64 {
    left.iter().map(|run| run.summed_m2).sum()
}

/// How many times a solve that would change a crossing is solved again with the members of the changed crossings held at their
/// input lines, at most; a crossing that is still changed after the last one gives the group back.
///
/// Six, measured on the 2048 map: the first pass settles in the first round, but the largest sub-group of the second pass changes
/// 26, 6, 4 and 1 crossings in its rounds and is clean at the fifth solve, so three rounds gave back a whole sub-group for one
/// road end that lost its contact, and six leave room for a longer chain of holds.
pub const CROSSING_ROUNDS: usize = 6;

/// What the crossing rule holds of one member: the whole line, or windows of [`PLAN_CROSSING_END_M`] either side of the places
/// where a crossing of it would have changed (the crossing hold of spec 5.2, [`Cause::Crossing`], `by` the other member).
#[derive(Debug, Clone, Default, PartialEq)]
struct MemberHold {
    /// The whole member is held: a site within [`PLAN_CROSSING_END_M`] of one of its nodes, or one a window did not mend.
    whole: bool,
    /// The windows held.
    windows: Vec<Hold>,
}

/// What the crossing rule holds, by the position of the member in the lines it is solved on.
#[derive(Debug, Clone, Default, PartialEq)]
struct CrossingHolds(BTreeMap<usize, MemberHold>);

impl CrossingHolds {
    /// What `carried` (by id, from the pass before) holds of `lines`.
    fn carried(lines: &[Member], carried: &BTreeMap<String, MemberHold>) -> CrossingHolds {
        CrossingHolds(
            lines
                .iter()
                .enumerate()
                .filter_map(|(p, member)| carried.get(&member.id).map(|hold| (p, hold.clone())))
                .collect(),
        )
    }

    /// Holds both members of `change` around its place. A member whose node lies within [`PLAN_CROSSING_END_M`] of the place
    /// is held whole, so that a node cannot drag the held stretch; so is one a window against the same other member held
    /// before and did not mend, so that the rounds cannot chase a crossing along two near-parallel lines.
    fn add(&mut self, change: &Change, lines: &[Member]) {
        for (p, q) in [
            (change.pair.0, change.pair.1),
            (change.pair.1, change.pair.0),
        ] {
            if change.holds.is_some_and(|held| held != p) {
                continue;
            }
            let (Some(member), Some(other)) = (lines.get(p), lines.get(q)) else {
                continue;
            };
            let length = polyline_length(&member.line);
            let along = along_nearest(&member.line, change.at).unwrap_or(0.0);
            let near_node = (along <= PLAN_CROSSING_END_M && member.nodes[0] != NO_NODE)
                || (length - along <= PLAN_CROSSING_END_M && member.nodes[1] != NO_NODE);
            let window = Hold {
                from_m: (along - PLAN_CROSSING_END_M).max(0.0),
                to_m: (along + PLAN_CROSSING_END_M).min(length),
                cause: Cause::Crossing,
                by: other.id.clone(),
            };
            let entry = self.0.entry(p).or_default();
            // a window that did not mend the crossing with this member (the lines run at a shallow angle, so the crossing
            // slides along them as the window grows) is widened to the whole member
            let again = entry.windows.iter().any(|held| held.by == other.id);
            if near_node || again {
                entry.whole = true;
            } else {
                entry.windows.push(window);
            }
        }
    }

    /// `lines` with what is held: a whole member not free, a window a hold along it.
    fn apply(&self, lines: &[Member]) -> Vec<Member> {
        lines
            .iter()
            .enumerate()
            .map(|(p, member)| {
                let mut member = member.clone();
                if let Some(hold) = self.0.get(&p) {
                    member.free &= !hold.whole;
                    member.holds.extend(hold.windows.iter().cloned());
                }
                member
            })
            .collect()
    }

    /// What is held, by the id of the member.
    fn by_id(&self, lines: &[Member]) -> BTreeMap<String, MemberHold> {
        self.0
            .iter()
            .filter_map(|(p, hold)| {
                lines
                    .get(*p)
                    .map(|member| (member.id.clone(), hold.clone()))
            })
            .collect()
    }

    /// The members held that `before` did not hold, as moves the step did not use (spec 5.5): the index of the member in the
    /// build (`group` maps the position), the cause and the id.
    fn refused(
        &self,
        group: &[usize],
        lines: &[Member],
        before: &CrossingHolds,
    ) -> Vec<(usize, Cause, String)> {
        self.0
            .keys()
            .filter(|p| !before.0.contains_key(p))
            .filter_map(|&p| Some((*group.get(p)?, Cause::Crossing, lines.get(p)?.id.clone())))
            .collect()
    }
}

/// The distance along `line` of its point nearest to `at`, in metres.
fn along_nearest(line: &[Pt], at: Pt) -> Option<f64> {
    let mut walked = 0.0;
    let mut best: Option<(f64, f64)> = None;
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        let t = if length > 0.0 {
            (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (length * length)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let foot = (t.mul_add(dx, a.0), t.mul_add(dy, a.1));
        let gap = (at.0 - foot.0).hypot(at.1 - foot.1);
        if best.is_none_or(|(least, _)| gap < least) {
            best = Some((gap, walked + t * length));
        }
        walked += length;
    }
    best.map(|(_, along)| along)
}

/// What the first pass's crossing rule made of a group's solve ([`hold_for_crossings`]).
struct Settled1 {
    /// The solve to use instead of the first one; `None`: the first one itself.
    solve: Option<Solution>,
    /// What was held to get it.
    holds: CrossingHolds,
}

/// The first pass's solve of a group against the crossings of its lines (spec 5.2): the step may neither make nor remove one.
/// Where the solve would, both members of each changed crossing are held around its place (see [`CrossingHolds::add`]) and the
/// group is solved again (up to `rounds` times), the rest of the group still moving. `Ok` is what to use instead of
/// `solution`; `Err` is the crossing that was still changed after the last round, which gives the group back, or the one the
/// last solve could not mend (a solve that gave up, [`Solution::solved`] false). Every changed crossing of every round is
/// written to `sites`.
fn hold_for_crossings(
    current: &[Member],
    solution: &Solution,
    rounds: usize,
    resolve: &mut dyn FnMut(&[Member]) -> Option<Solution>,
    sites: &mut Vec<CrossingSite>,
) -> Result<Settled1, Reverted> {
    let was = crossings(current);
    let mut holds = CrossingHolds::default();
    let mut owned: Option<Solution> = None;
    let mut round = 0;
    loop {
        let now = owned.as_ref().unwrap_or(solution);
        let changed = changes(&was, current, &with_lines(current, &now.lines));
        let Some(first) = changed.first() else {
            return Ok(Settled1 {
                solve: owned,
                holds,
            });
        };
        let last = round >= rounds;
        sites.extend(
            changed
                .iter()
                .map(|change| change.site(current, RevertedIn::First, round, !last)),
        );
        if last {
            return Err(first.reverted(current, RevertedIn::First));
        }
        for change in &changed {
            holds.add(change, current);
        }
        let Some(again) = resolve(&holds.apply(current)).filter(|again| again.solved) else {
            warn!(
                members = ?first.reverted(current, RevertedIn::First).members,
                at = ?first.at,
                "the corridor step could not solve a group again with the members of a changed crossing held: the group keeps its lines"
            );
            return Err(first.reverted(current, RevertedIn::First));
        };
        owned = Some(again);
        round += 1;
    }
}

/// The lines of the members of `group` as positions in `members`: what the crossings of a group are found on, before and
/// after a pass.
fn group_lines(group: &[usize], members: &[Member]) -> Vec<Member> {
    group
        .iter()
        .filter_map(|&i| members.get(i).cloned())
        .collect()
}

/// The move a member has left after the passes before: its [`Member::max_move_m`] less how far its line already went
/// sideways from `drawn`, the line it was drawn on, so that the 20 m a road may move bound its move over all passes, not
/// each pass's own (task 16 B3d, I3). A rail keeps its limit: the second pass solves it as a whole from its plain line.
fn left_to_move(member: &Member, drawn: &[Pt]) -> f64 {
    if member.kind == Kind::Rail {
        return member.max_move_m;
    }
    (member.max_move_m - furthest_of(drawn, &member.line)).max(0.0)
}

/// `lines` with what a pass made of them, `moved`, in the same order.
fn with_lines(lines: &[Member], moved: &[Vec<Pt>]) -> Vec<Member> {
    lines
        .iter()
        .zip(moved)
        .map(|(member, line)| Member {
            line: line.clone(),
            ..member.clone()
        })
        .collect()
}

/// One crossing a move makes or removes: the pair of members (positions), the place, how often the two lines crossed before
/// and after, and whether the place is an end-on contact.
#[derive(Debug, Clone, PartialEq)]
struct Change {
    pair: (usize, usize),
    at: Pt,
    crossings: (usize, usize),
    end_on: bool,
    /// The one member that is held for the change, where only it is at fault (a road taken across the track of the map);
    /// `None`: both.
    holds: Option<usize>,
}

impl Change {
    /// What a revert for this change reports.
    fn reverted(&self, lines: &[Member], pass: RevertedIn) -> Reverted {
        Reverted {
            pass,
            at: self.at,
            members: pair_ids(lines, self.pair),
        }
    }

    /// The record of it for the report.
    fn site(&self, lines: &[Member], pass: RevertedIn, round: usize, held: bool) -> CrossingSite {
        CrossingSite {
            pass,
            round,
            members: pair_ids(lines, self.pair),
            at: self.at,
            crossings: self.crossings,
            end_on: self.end_on,
            held,
        }
    }
}

/// The line of the map of every railway member of `members`: the line of OpenStreetMap the widening kept, else the line the
/// stretch came into the step with.
fn keep_drawn_tracks(members: &mut [Member], rails: &Rails) {
    let drawn: BTreeMap<&str, &Vec<Pt>> = rails
        .stretches
        .iter()
        .map(|stretch| {
            (
                stretch.id.as_str(),
                rails.osm_lines.get(&stretch.id).unwrap_or(&stretch.points),
            )
        })
        .collect();
    for member in members.iter_mut().filter(|m| m.kind == Kind::Rail) {
        member.drawn = drawn.get(member.id.as_str()).map(|line| (*line).clone());
    }
}

/// The places where the road `road` passes through `track`, not counting those at an end of the road (a node, where it
/// may meet the line).
fn passes(road: &[Pt], track: &[Pt]) -> Vec<Pt> {
    lines_cross_at(road, track)
        .into_iter()
        .filter(|&at| !near_an_end(road, at))
        .collect()
}

/// The pairs where a move takes a road across the line of the map of a railway ([`Member::drawn`]) more often than it went
/// before. The crossings of the widened lines do not see this where the widening already cuts the road: the move keeps
/// their count and takes the road across the track of the map.
fn drawn_changes(before: &[Member], after: &[Member]) -> Vec<Change> {
    let mut out = Vec::new();
    for (j, rail) in before.iter().enumerate() {
        let Some(track) = rail.drawn.as_deref() else {
            continue;
        };
        for (i, (was, now)) in before.iter().zip(after).enumerate() {
            if was.kind != Kind::Road || was.trackbed || was.line == now.line {
                continue;
            }
            let old = passes(&was.line, track);
            let new = passes(&now.line, track);
            if new.len() <= old.len() {
                continue;
            }
            // the new place farthest from every place the road crossed at before
            let gap = |at: &Pt| {
                old.iter()
                    .map(|q| (q.0 - at.0).hypot(q.1 - at.1))
                    .fold(f64::INFINITY, f64::min)
            };
            let Some(&at) = new.iter().max_by(|a, b| gap(a).total_cmp(&gap(b))) else {
                continue;
            };
            out.push(Change {
                pair: (i.min(j), i.max(j)),
                at,
                crossings: (old.len(), new.len()),
                end_on: false,
                holds: Some(i),
            });
        }
    }
    out
}

/// Every crossing of `before` that a move makes or removes (spec 5.2: a crossing is held ten metres either side on both lines, so
/// the step may neither make nor remove one), by its place and the two members: those whose count is not what it is once the
/// lines are as `after` has them.
///
/// `was` is [`crossings`] of `before`, counted once for the lines a move is judged on and compared for every round and attempt
/// (a frozen round keeps the lines where they are, so its crossings are these). Debug and release builds give the same answer,
/// which is why the step checks this in every profile rather than asserting it: no input may make it panic (see `AGENTS.md`).
fn changes(
    was: &BTreeMap<(usize, usize), usize>,
    before: &[Member],
    after: &[Member],
) -> Vec<Change> {
    let now = crossings(after);
    let mut pairs: BTreeSet<(usize, usize)> = was.keys().copied().collect();
    pairs.extend(now.keys().copied());
    let mut out = Vec::new();
    for (i, j) in pairs {
        let count =
            |found: &BTreeMap<(usize, usize), usize>| found.get(&(i, j)).copied().unwrap_or(0);
        if count(was) == count(&now) {
            continue;
        }
        let at = crossing_of(before, after, (i, j)).unwrap_or_else(|| {
            before
                .get(i)
                .and_then(|member| member.line.first().copied())
                .unwrap_or((0.0, 0.0))
        });
        let ends = [before.get(i), before.get(j), after.get(i), after.get(j)];
        let end_on = ends
            .into_iter()
            .flatten()
            .any(|member| near_an_end(&member.line, at));
        out.push(Change {
            pair: (i, j),
            at,
            crossings: (count(was), count(&now)),
            end_on,
            holds: None,
        });
    }
    for change in drawn_changes(before, after) {
        if out.iter().all(|known| known.pair != change.pair) {
            out.push(change);
        }
    }
    out
}

/// Whether `at` is within [`END_CONTACT_M`] of the first or the last point of `line`.
fn near_an_end(line: &[Pt], at: Pt) -> bool {
    line.first()
        .into_iter()
        .chain(line.last())
        .any(|end| (end.0 - at.0).hypot(end.1 - at.1) <= END_CONTACT_M)
}

/// The ids of the members `pair` of `members`, the lesser id first: the two a warning names.
fn pair_ids(members: &[Member], pair: (usize, usize)) -> (String, String) {
    let id = |i: usize| {
        members
            .get(i)
            .map_or_else(String::new, |member| member.id.clone())
    };
    let (a, b) = (id(pair.0), id(pair.1));
    if a <= b { (a, b) } else { (b, a) }
}

/// The place of the crossing of the members `pair` that a move made or removed: the place of the two lines that the other set
/// of lines has none near (the one farthest from every place it has), so that what is told names the crossing that is not the
/// same one any more.
fn crossing_of(before: &[Member], after: &[Member], pair: (usize, usize)) -> Option<Pt> {
    let places = |members: &[Member]| -> Vec<Pt> {
        match (members.get(pair.0), members.get(pair.1)) {
            (Some(a), Some(b)) => lines_cross_at(&a.line, &b.line),
            _ => Vec::new(),
        }
    };
    let was = places(before);
    let now = places(after);
    let farthest = |of: &[Pt], from: &[Pt]| -> Option<Pt> {
        of.iter()
            .map(|&at| {
                let gap = from
                    .iter()
                    .map(|&q| (q.0 - at.0).hypot(q.1 - at.1))
                    .fold(f64::INFINITY, f64::min);
                (gap, at)
            })
            .max_by(|a, b| {
                a.0.total_cmp(&b.0)
                    // the same distance twice: the lower place, so that the same build tells the same one
                    .then(b.1.0.total_cmp(&a.1.0))
                    .then(b.1.1.total_cmp(&a.1.1))
            })
            .map(|(_, at)| at)
    };
    farthest(&now, &was).or_else(|| farthest(&was, &now))
}

/// Tells the build that the step gave moves back because they would have changed a crossing: once per build, with how many and
/// the first of them — the two members whose crossing changed, its place and what the step kept instead — so that a map that
/// meets this is not flooded with one warning per group and no later move is hidden by an earlier one. `reverted` is every
/// move given back, in the order of the groups.
fn warn_reverted(reverted: &[Reverted]) {
    let Some(first) = reverted.first() else {
        return;
    };
    let count = reverted.len();
    let (a, b) = &first.members;
    let at = first.at;
    let kept = first.pass.what_it_kept();
    warn!(
        "the corridor step gave back {count} move(s) that would have changed a crossing: the first at ({:.1}, {:.1}) between {a} and {b}, where {kept}",
        at.0, at.1
    );
}

/// The crossing a sub-group gave its move back for (spec 5.2): the first attempt that would have changed one, where no attempt
/// was kept. A move the retry kept is a move the step used, so nothing was given back and nothing is told.
fn reverted_by_sub(attempts: &[Pass2Attempt]) -> Option<Reverted> {
    let kept = attempts
        .iter()
        .any(|attempt| matches!(attempt.result, Pass2Result::Kept(_)));
    if kept {
        return None;
    }
    attempts.iter().find_map(|attempt| match &attempt.result {
        Pass2Result::Crossing(reverted) => Some(reverted.clone()),
        _ => None,
    })
}

/// Whether the member `index` of `members` is a railway.
fn is_rail(members: &[Member], index: usize) -> bool {
    members
        .get(index)
        .is_some_and(|member| member.kind == Kind::Rail)
}

/// The nodes of the railways that only continue the track: exactly two rail arms, no road shares them (a crossing) and none of
/// `strict_nodes` (a switch, a crossing, the end of a bridge or a line the fit has to close on exactly).
fn plain_rail_nodes(rails: &Rails, strict_nodes: &BTreeSet<i64>) -> BTreeSet<i64> {
    let mut arms: BTreeMap<i64, usize> = BTreeMap::new();
    for stretch in &rails.stretches {
        for node in [stretch.start, stretch.end] {
            *arms.entry(node).or_default() += 1;
        }
    }
    let shared: BTreeSet<i64> = rails.shared.iter().map(|(_, node)| *node).collect();
    arms.into_iter()
        .filter(|(node, count)| {
            *count == 2
                && !shared.contains(node)
                && !strict_nodes.contains(node)
                && *node != NO_NODE
        })
        .map(|(node, _)| node)
        .collect()
}

/// `candidate`, the fit made again on the roads as the step moved them, where it breaks nothing the fit `fit` it replaces does not
/// (R53, as for a move of the railway); else `fit` stands, and the build says so.
fn accept_refit(
    fit: RailFit,
    candidate: RailFit,
    stretches: &[Stretch],
    closure: &dyn Fn(Family) -> f64,
) -> RailFit {
    let broken = broken_by_pushes(
        &fit.lines,
        &candidate.lines,
        stretches,
        closure,
        BROKEN_HOPS_MAX,
    );
    if broken.is_empty() {
        return candidate;
    }
    warn!(
        stretches = ?broken,
        "the fit made again on the moved roads breaks the track: the fit before it stands"
    );
    fit
}

/// Which of `lines` the second pass frees as a whole (spec 5.3): the rail members that lie in the same chain as a rail member
/// with a neighbour. A chain is the rail stretches joined through plain nodes (`plain`); a switch or any other node with more
/// than two rail arms ends it, and a stretch beyond it keeps the lines of the first pass.
fn whole_rails(
    lines: &[Member],
    plain: &BTreeSet<i64>,
    pairs: &[(usize, usize, usize, usize)],
) -> Vec<bool> {
    let mut parent: Vec<usize> = (0..lines.len()).collect();
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, member) in lines.iter().enumerate() {
        if member.kind != Kind::Rail {
            continue;
        }
        for node in member.nodes.iter().filter(|node| plain.contains(node)) {
            at.entry(*node).or_default().push(i);
        }
    }
    for indices in at.values() {
        for pair in indices.windows(2) {
            if let [a, b] = *pair {
                join(&mut parent, a, b);
            }
        }
    }
    let mut with_neighbour: BTreeSet<usize> = BTreeSet::new();
    for &(a, _, b, _) in pairs {
        for i in [a, b] {
            if lines.get(i).is_some_and(|member| member.kind == Kind::Rail) {
                with_neighbour.insert(root(&parent, i));
            }
        }
    }
    (0..lines.len())
        .map(|i| {
            lines.get(i).is_some_and(|member| member.kind == Kind::Rail)
                && with_neighbour.contains(&root(&parent, i))
        })
        .collect()
}

/// What the passes of the corridor step make of the build, written down as they go: the moved lines by id, the members that
/// moved and the nodes of the solves.
struct Record<'a> {
    moved_lines: &'a mut BTreeMap<String, Vec<Pt>>,
    moved: &'a mut Vec<Moved>,
    nodes: &'a mut BTreeMap<i64, Pt>,
}

/// The lines of the members of `group` as `solution` made them written back into `members`, with what moved written down in
/// `record`.
///
/// A member is listed once: a road that both passes moved has the one entry of the later pass, measured from the line it was
/// drawn on (`drawn`, by member index), not from the line the first pass left.
fn apply(
    group: &[usize],
    solution: &Solution,
    members: &mut [Member],
    drawn: &[Vec<Pt>],
    record: Record<'_>,
) {
    let Record {
        moved_lines,
        moved,
        nodes,
    } = record;
    let mut group_moved: Vec<(usize, Moved, Vec<Pt>)> = Vec::new();
    for ((&index, line), &furthest_m) in group.iter().zip(&solution.lines).zip(&solution.moved_m) {
        let Some(member) = members.get(index) else {
            continue;
        };
        if furthest_m <= MOVE_M {
            continue;
        }
        let again = moved.iter().any(|other| other.id == member.id);
        let (furthest_m, length_m) = match drawn.get(index) {
            Some(was) if again => (furthest_of(was, line), moved_length_m(was, line)),
            _ => (furthest_m, moved_length_m(&member.line, line)),
        };
        // sideways from the line it was drawn on, whichever pass moved it
        let sideways_m = furthest_of(drawn.get(index).unwrap_or(&member.line), line);
        group_moved.push((
            index,
            Moved {
                kind: member.kind,
                id: member.id.clone(),
                furthest_m,
                sideways_m,
                length_m,
            },
            line.clone(),
        ));
    }
    for (index, entry, line) in group_moved {
        if let Some(member) = members.get_mut(index) {
            member.line.clone_from(&line);
        }
        moved_lines.insert(entry.id.clone(), line);
        match moved.iter_mut().find(|other| other.id == entry.id) {
            Some(other) => *other = entry,
            None => moved.push(entry),
        }
    }
    nodes.extend(solution.nodes.iter().map(|(id, at)| (*id, *at)));
}

/// The lines of the roads a widened curve of the railway must not cut across, as the placement gets them: every stretch of
/// `built` that is not a tunnel, on the line `moved` (by id) gives it where it moved and on the line it is drawn on otherwise.
fn road_lines_of(built: &RoadGraph, moved: &BTreeMap<String, Vec<Pt>>) -> Vec<Vec<Pt>> {
    built
        .stretches
        .iter()
        .filter(|stretch| !stretch.tunnel)
        .map(|stretch| moved.get(&stretch.id).unwrap_or(&stretch.points).clone())
        .collect()
}

/// How much a group of members still lacks for its railway to move as a whole, in square metres: above this the second pass of
/// spec 5.3 is solved for the group.
const SECOND_PASS_M2: f64 = 20.0;

/// The railway as the second pass of spec 5.3 judges it: the railways of the build, the catalog the track is fitted from, the
/// switches of that fit and the roads a widened curve must not cut across.
struct RailPass<'a> {
    rails: &'a Rails,
    catalog: &'a PieceCatalog,
    spec: &'a RailSpec<'a>,
    built: &'a RoadGraph,
    /// The widenings of the fits of this step, which every fit is given: the widening of a stretch whose inputs did not
    /// change is not redone (plan Task 16, part B2). Behind a cell because a fit is a `&self` of the pass and the step
    /// refits from several places of it.
    widen: &'a std::cell::RefCell<WidenCache>,
}

/// What the groups before the one being judged have made of the build: the fit as it stands, the moves of railways they kept
/// and every line moved so far, by id.
struct PassState<'a> {
    fit: &'a RailFit,
    kept_rails: &'a BTreeMap<String, Vec<Pt>>,
    moved_lines: &'a BTreeMap<String, Vec<Pt>>,
}

impl RailPass<'_> {
    /// The fit of the railway with the stretches of `rail_moves` (by id) on their new lines and every other as it is drawn, the
    /// roads on `road_lines` (the moved ones, [`road_lines_of`]): the memo of the build's fits (plan Task 2) makes a stretch
    /// whose line did not move a hit, and the moved road lines change the candidates a widened curve may take
    /// (`without_new_crossings`).
    fn refit(&self, rail_moves: &BTreeMap<String, Vec<Pt>>, road_lines: &[Vec<Pt>]) -> RailFit {
        let stretches: Vec<Stretch> = self
            .rails
            .stretches
            .iter()
            .map(|stretch| {
                let mut stretch = stretch.clone();
                if let Some(line) = rail_moves.get(&stretch.id) {
                    stretch.points.clone_from(line);
                }
                stretch
            })
            .collect();
        fit_rails(
            &stretches,
            self.catalog,
            self.spec,
            road_lines,
            &mut self.widen.borrow_mut(),
        )
    }

    /// The stretches of `group` that are railways, as they are drawn: what the fit of the moved lines is judged on (ruling R53,
    /// now per group).
    fn group_stretches(&self, group: &[usize], members: &[Member]) -> Vec<Stretch> {
        let ids: BTreeSet<&str> = group
            .iter()
            .filter_map(|&i| members.get(i))
            .filter(|member| member.kind == Kind::Rail)
            .map(|member| member.id.as_str())
            .collect();
        self.rails
            .stretches
            .iter()
            .filter(|stretch| ids.contains(stretch.id.as_str()))
            .cloned()
            .collect()
    }
}

/// What a group leaves short when the moves of its railway are refused: the index of the run in the report, why the move
/// was not used, and the id of the member whose line would have moved (plan Task 12).
type Refused = Vec<(usize, Cause, String)>;

/// One sub-group of the second pass, with what it is judged by ([`sub_groups`]).
struct Sub<'a> {
    /// Its members, as positions in the group.
    positions: &'a BTreeSet<usize>,
    /// Which members of the group are railways freed as a whole ([`whole_rails`]).
    whole: &'a [bool],
    /// The chain of every member of the group ([`rail_chains`]).
    chains: &'a [usize],
    /// What the runs that touch the sub-group lacked before it was solved, in square metres.
    before_m2: f64,
}

impl Sub<'_> {
    /// What the runs of `runs` that touch the sub-group lack, in square metres: the measure a sub-group is judged by, before
    /// its solve (on the lines as they stand) and after it (on the lines it made), over the same members.
    fn m2_of(&self, runs: &[Run]) -> f64 {
        runs.iter()
            .filter(|run| self.positions.contains(&run.a) || self.positions.contains(&run.b))
            .map(|run| run.summed_m2)
            .sum()
    }
}

/// The lines a sub-group of the second pass is solved on ([`second_pass`]): the members of `group` as they stand, the ones of
/// the sub-group free — the railway of a chain with a neighbour freed over its whole line — and every other member held where it
/// stands, a boundary with no unknowns.
fn sub_lines(group: &[usize], members: &[Member], sub: &Sub<'_>) -> Vec<Member> {
    group
        .iter()
        .enumerate()
        .filter_map(|(p, &i)| members.get(i).cloned().map(|member| (p, member)))
        .map(|(p, mut member)| {
            let inside = sub.positions.contains(&p);
            member.whole = inside && sub.whole.get(p).copied().unwrap_or(false);
            member.free &= inside;
            member
        })
        .collect()
}

/// The railways and the roads as they stand with `solution`: the lines moved so far (`state`) and the ones this group's own
/// members now have, by id. `moved_rails` is the railways the solve moved, by member index and line.
fn lines_moved(
    state: &PassState<'_>,
    group: &[usize],
    members: &[Member],
    solution: &Solution,
    moved_rails: &[(usize, &Vec<Pt>)],
) -> (BTreeMap<String, Vec<Pt>>, BTreeMap<String, Vec<Pt>>) {
    let mut rail_moves = state.kept_rails.clone();
    for (index, line) in moved_rails {
        if let Some(member) = members.get(*index) {
            rail_moves.insert(member.id.clone(), (*line).clone());
        }
    }
    let mut road_moves = state.moved_lines.clone();
    for ((&index, line), &moved_m) in group.iter().zip(&solution.lines).zip(&solution.moved_m) {
        if let Some(member) = members.get(index)
            && member.kind == Kind::Road
            && moved_m > MOVE_M
        {
            road_moves.insert(member.id.clone(), line.clone());
        }
    }
    (rail_moves, road_moves)
}

/// What a round of the second pass makes of the crossings its solve would change ([`crossing_step`]).
enum CrossingStep {
    /// No crossing changes.
    Clean,
    /// Some would: their members are held for the next round.
    Held,
    /// One still does after the last round: the sub-group keeps the lines it came with.
    GiveBack(Reverted),
}

/// The crossing rule of one round of the second pass (spec 5.2): the crossings of `held`'s lines that `solution` would make or
/// remove are written to `sites`, both members of each are held around its place in `holds`, and `round` counts on, unless
/// `round` was the last of `rounds`.
fn crossing_step(
    was: &BTreeMap<(usize, usize), usize>,
    held: &[Member],
    solution: &Solution,
    holds: &mut CrossingHolds,
    (round, rounds): (&mut usize, usize),
    sites: &mut Vec<CrossingSite>,
) -> CrossingStep {
    let changed = changes(was, held, &with_lines(held, &solution.lines));
    let Some(first) = changed.first() else {
        return CrossingStep::Clean;
    };
    let last = *round >= rounds;
    sites.extend(
        changed
            .iter()
            .map(|change| change.site(held, RevertedIn::Second, *round, !last)),
    );
    if last {
        return CrossingStep::GiveBack(first.reverted(held, RevertedIn::Second));
    }
    for change in &changed {
        holds.add(change, held);
    }
    *round += 1;
    CrossingStep::Held
}

/// Holds the chains `bad` for the next round of the second pass: `frozen` takes them and `freezes` counts it. `true` while
/// another round is allowed, at most [`FREEZE_ROUNDS`] freezes; a crossing hold never counts against this.
fn freeze_more(frozen: &mut BTreeSet<usize>, bad: BTreeSet<usize>, freezes: &mut usize) -> bool {
    frozen.extend(bad);
    *freezes += 1;
    *freezes <= FREEZE_ROUNDS
}

/// The second pass of spec 5.3 for one group of `members`: the railway of the group freed as a whole (every stretch of it, at
/// [`Params::SECOND`] and, if that is not kept, once at [`Params::RETRY`]), the track fitted again on the moved lines and the
/// move kept only when that fit has no new gap, kink or left-out stretch (ruling R53) and the group lacks less than `short_m2`.
///
/// The refit starts from what the groups before this one kept (`state`): the plain fit, every move of a railway kept so far and
/// the roads where they stand now, those of this group's own solve included. `rules` is the ground and the end closure of a
/// family.
///
/// `Ok` is the fit of the moved lines, the solve that was kept and the moves that were not used; `Err` is every move of the
/// group that was not used, with its cause. Each move that was not used names the member whose line would have been moved. A
/// move the first attempt refused and the retry kept is not one that was not used.
///
/// The crossings the sub-group starts with are counted once, for every round and attempt: a frozen round keeps the lines where
/// they are, so its crossings are these ones (spec 5.2).
fn second_pass(
    group: &[usize],
    members: &mut [Member],
    sub: &Sub<'_>,
    pass: &RailPass<'_>,
    state: &PassState<'_>,
    rules: (
        &Ground<'_>,
        &dyn Fn(Family) -> f64,
        &BTreeSet<i64>,
        &Guard<'_>,
    ),
    crossing: (&BTreeMap<String, MemberHold>, usize),
) -> (Settled, usize, Vec<CrossingSite>) {
    let (ground, closure, _, guard) = rules;
    let (carried, rounds) = crossing;
    let short_m2 = sub.before_m2;
    let lines = sub_lines(group, members, sub);
    let stretches = pass.group_stretches(group, members);
    let measures = guard.measured.of(&lines);
    let was = measures.crossings(&lines);
    // what the first pass held starts held; what this pass holds comes on top of it
    let start = CrossingHolds::carried(&lines, carried);
    let mut unknowns = 0_usize;
    let mut sites: Vec<CrossingSite> = Vec::new();
    let settled = settle(&mut |params| {
        // the chains whose move broke the track are held and the rest is solved again, so that one chain that cannot move
        // does not keep the others where they are (a group is a whole connected network, often with many railways)
        let mut frozen: BTreeSet<usize> = BTreeSet::new();
        let mut freezes = 0;
        // what a solve that would have changed a crossing held, for the next round; its rounds are counted apart from the
        // freezes, so that neither spends the other's budget
        let mut holds = start.clone();
        let mut crossing_round = 0;
        let mut refused: Refused = Vec::new();
        for _round in 0..=FREEZE_ROUNDS + rounds {
            let held: Vec<Member> = holds
                .apply(&lines)
                .into_iter()
                .enumerate()
                .map(|(p, mut member)| {
                    member.free &= !frozen.contains(&p);
                    member
                })
                .collect();
            let Ok(solution) = solve_dry(&held, guard, Some(ground), params) else {
                return Attempt::Failed;
            };
            unknowns = solution.unknowns;
            if !solution.solved {
                return Attempt::Failed;
            }
            // only a railway that really moved is a move to judge: a solve that leaves the track where it is makes the plain
            // fit stand
            let moved_rails: Vec<(usize, &Vec<Pt>)> = group
                .iter()
                .zip(&solution.lines)
                .zip(&solution.moved_m)
                .filter(|((index, _), moved_m)| **moved_m > MOVE_M && is_rail(members, **index))
                .map(|((&index, line), _)| (index, line))
                .collect();
            if moved_rails.is_empty() {
                return if frozen.is_empty() {
                    Attempt::NoMove
                } else {
                    Attempt::Broken(refused, ids_of(&lines, &frozen), sub.m2_of(&solution.left))
                };
            }
            // the step may neither make nor remove a crossing (spec 5.2): a sub-group whose move would gives its lines back
            match crossing_step(
                was,
                &held,
                &solution,
                &mut holds,
                (&mut crossing_round, rounds),
                &mut sites,
            ) {
                CrossingStep::Clean => {}
                CrossingStep::Held => continue,
                CrossingStep::GiveBack(reverted) => return Attempt::Crossing(reverted, refused),
            }
            let (rail_moves, road_moves) =
                lines_moved(state, group, members, &solution, &moved_rails);
            let refit = pass.refit(&rail_moves, &road_lines_of(pass.built, &road_moves));
            let broken = broken_by_pushes(&state.fit.lines, &refit.lines, &stretches, closure, 1);
            let after_m2 = sub.m2_of(&solution.left);
            if broken.is_empty() {
                // the move has to lessen what the group lacks, measured on the lines it made
                if after_m2 < short_m2 - 1e-9 {
                    let kept = moved_rails
                        .iter()
                        .filter_map(|(index, _)| {
                            members.get(*index).map(|member| member.id.clone())
                        })
                        .collect();
                    refused.extend(holds.refused(group, &lines, &start));
                    return Attempt::Kept(refit, solution, kept, refused, after_m2);
                }
                return Attempt::NoGain(after_m2);
            }
            let bad = chains_of(&lines, sub.chains, &broken);
            for (index, _) in &moved_rails {
                if let Some(member) = members.get(*index)
                    && broken.contains(&member.id)
                {
                    refused.push((*index, Cause::RailFitBreaks, member.id.clone()));
                }
            }
            if bad.is_subset(&frozen) {
                return Attempt::Broken(refused, ids_of(&lines, &bad), after_m2);
            }
            if !freeze_more(&mut frozen, bad, &mut freezes) {
                return Attempt::Broken(refused, ids_of(&lines, &frozen), short_m2);
            }
        }
        Attempt::Broken(refused, ids_of(&lines, &frozen), short_m2)
    });
    (settled, unknowns, sites)
}

/// The sub-groups the second pass solves (ruling of fix round 4), as positions in `lines`, in the order they are solved.
///
/// A group is a whole connected road network, so freeing all of it is a program of tens of thousands of unknowns. What a
/// railway needs to move is its neighbourhood: for each rail chain with a neighbour (`whole`, [`whole_rails`]) the chain, every
/// member paired with a member of the chain in `pairs` (a run or a room row) and every member that shares a node with one of
/// those. Chains whose sub-groups share a member are one sub-group, so that no member is an unknown of two programs. The
/// sub-groups are ordered by the least id of the railways in them.
fn sub_groups(
    lines: &[Member],
    whole: &[bool],
    chains: &[usize],
    pairs: &[(usize, usize, usize, usize)],
) -> Vec<BTreeSet<usize>> {
    let mut at_node: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (p, member) in lines.iter().enumerate() {
        for node in member.nodes.iter().filter(|node| **node != NO_NODE) {
            at_node.entry(*node).or_default().push(p);
        }
    }
    let sharing = |of: &BTreeSet<usize>| -> BTreeSet<usize> {
        of.iter()
            .filter_map(|&p| lines.get(p))
            .flat_map(|member| member.nodes.iter())
            .filter_map(|node| at_node.get(node))
            .flatten()
            .copied()
            .collect()
    };
    let mut cores: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (p, &is_whole) in whole.iter().enumerate() {
        if let (true, Some(&root)) = (is_whole, chains.get(p)) {
            cores.entry(root).or_default().insert(p);
        }
    }
    let mut subs: Vec<BTreeSet<usize>> = Vec::new();
    for core in cores.values() {
        let mut sub = core.clone();
        for &(a, _, b, _) in pairs {
            match (core.contains(&a), core.contains(&b)) {
                (true, false) => sub.insert(b),
                (false, true) => sub.insert(a),
                _ => false,
            };
        }
        let next = sharing(&sub);
        sub.extend(next);
        subs.push(sub);
    }
    // sub-groups with a member in common are one
    let mut merged: Vec<BTreeSet<usize>> = Vec::new();
    for sub in subs {
        let (touching, apart): (Vec<_>, Vec<_>) = merged
            .into_iter()
            .partition(|other| !other.is_disjoint(&sub));
        merged = apart;
        merged.push(touching.into_iter().fold(sub, |mut all, other| {
            all.extend(other);
            all
        }));
    }
    let first_rail = |sub: &BTreeSet<usize>| {
        sub.iter()
            .filter_map(|&p| lines.get(p))
            .filter(|member| member.kind == Kind::Rail)
            .map(|member| member.id.clone())
            .min()
    };
    merged.sort_by_key(first_rail);
    merged
}

/// How many times the second pass holds the chains that broke the track and solves the rest again, at most.
const FREEZE_ROUNDS: usize = 3;

/// The rail chains of `lines` (see [`whole_rails`]): for each member, the root of its chain, or its own position for a member
/// that is no railway.
fn rail_chains(lines: &[Member], plain: &BTreeSet<i64>) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..lines.len()).collect();
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, member) in lines.iter().enumerate() {
        if member.kind != Kind::Rail {
            continue;
        }
        for node in member.nodes.iter().filter(|node| plain.contains(node)) {
            at.entry(*node).or_default().push(i);
        }
    }
    for indices in at.values() {
        for pair in indices.windows(2) {
            if let [a, b] = *pair {
                join(&mut parent, a, b);
            }
        }
    }
    (0..lines.len()).map(|i| root(&parent, i)).collect()
}

/// The positions in `lines` of every rail member in a chain (`chains`, [`rail_chains`]) that has a member whose id is in `broken`.
fn chains_of(lines: &[Member], chains: &[usize], broken: &BTreeSet<String>) -> BTreeSet<usize> {
    let bad: BTreeSet<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, member)| member.kind == Kind::Rail && broken.contains(&member.id))
        .filter_map(|(p, _)| chains.get(p).copied())
        .collect();
    (0..lines.len())
        .filter(|&p| {
            lines.get(p).is_some_and(|member| member.kind == Kind::Rail)
                && chains.get(p).is_some_and(|root| bad.contains(root))
        })
        .collect()
}

/// The ids of the members of `lines` at `positions`.
fn ids_of(lines: &[Member], positions: &BTreeSet<usize>) -> Vec<String> {
    positions
        .iter()
        .filter_map(|&p| lines.get(p).map(|member| member.id.clone()))
        .collect()
}

/// What one attempt of the second pass came to ([`second_pass`]).
enum Attempt {
    /// The solve left the railway where it is: there is no move to judge.
    NoMove,
    /// The move would have made or removed a crossing (spec 5.2): the crossing it would have changed and the moves of the
    /// chains that were held in the rounds before it, which stay refused like those of `Broken`.
    Crossing(Reverted, Refused),
    /// The solve failed: the program cannot be posed.
    Failed,
    /// The fit of the moved lines breaks the track (ruling R53): the moves not used, each with the member it would have moved,
    /// the ids of the stretches that break and what the group would lack.
    Broken(Refused, Vec<String>, f64),
    /// The move breaks nothing, but the group would lack no less than it did: what it would lack.
    NoGain(f64),
    /// The move is kept: the fit of the moved lines, the solve, the ids of the railways it moved and the moves of the chains
    /// that were held because their move broke the track, and what the sub-group lacks after the move.
    Kept(RailFit, Solution, BTreeSet<String>, Refused, f64),
}

/// What [`settle`] makes of the attempts of one group: the kept move or the moves not used, and the log of the attempts.
type Settled = (
    Result<(RailFit, Solution, Refused), Refused>,
    Vec<Pass2Attempt>,
);

/// The attempts of the second pass in order — [`Params::SECOND`], then once [`Params::RETRY`] — until one is kept. The moves an
/// attempt refused stay refused unless a later attempt keeps that very railway's move: a move that is used is not one that was
/// not used.
fn settle(attempt: &mut dyn FnMut(Params) -> Attempt) -> Settled {
    let mut refused: Refused = Vec::new();
    let mut log: Vec<Pass2Attempt> = Vec::new();
    for (name, params) in [("second", Params::SECOND), ("retry", Params::RETRY)] {
        let mut note = |result: Pass2Result| {
            log.push(Pass2Attempt {
                params: name,
                result,
            });
        };
        match attempt(params) {
            Attempt::NoMove => {
                note(Pass2Result::NoMove);
                return (Err(refused), log);
            }
            Attempt::Failed => note(Pass2Result::SolveFailed),
            Attempt::Broken(found, ids, after) => {
                note(Pass2Result::Broken(ids, after));
                refused.extend(found);
            }
            Attempt::Crossing(reverted, found) => {
                note(Pass2Result::Crossing(reverted));
                refused.extend(found);
            }
            Attempt::NoGain(after) => note(Pass2Result::NoGain(after)),
            Attempt::Kept(fit, solution, kept, held, after) => {
                note(Pass2Result::Kept(after));
                refused.retain(|(_, _, id)| !kept.contains(id));
                refused.extend(held);
                return (Ok((fit, solution, refused)), log);
            }
        }
    }
    (Err(refused), log)
}

/// The runs of `after` that the moves of `refused_members` (a member index, a cause, the member's id) would have shortened, with
/// that cause: the index of the run in [`CorridorReport::after`] and the id of the member (spec 5.5, plan Task 15's causes).
fn refused_runs(
    refused_members: &[(usize, Cause, String)],
    members: &[Member],
    after: &[Run],
) -> Vec<(usize, Cause, String)> {
    let mut out: Vec<(usize, Cause, String)> = Vec::new();
    for (member, cause, id) in refused_members {
        if let Some(index) = after
            .iter()
            .position(|run| run.a == *member || run.b == *member)
        {
            out.push((index, *cause, id.clone()));
        }
    }
    // a run that is short where a platform widens the side of its track that the other member lies on is the platform's (spec 4.1,
    // ruling R43): the room it needs cannot be made on that side
    let mut extra: Vec<(usize, Cause, String)> = Vec::new();
    for (index, run) in after.iter().enumerate() {
        let platform = [(run.a, run.b), (run.b, run.a)]
            .into_iter()
            .find_map(|(own, other)| {
                let member = members.get(own)?;
                if member.kind != Kind::Rail || member.extras.is_empty() {
                    return None;
                }
                let side = facing_side(&member.line, &members.get(other)?.line, run.at);
                let along = along_line(&member.line, run.at);
                let covered = member.extras.iter().any(|extra| {
                    extra.from_m <= along
                        && along <= extra.to_m
                        && side.is_none_or(|side| side == extra.side)
                });
                covered.then(|| member.id.clone())
            });
        if let Some(id) = platform {
            extra.push((index, Cause::Platform, id));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    out.dedup();
    extra.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    extra.dedup();
    out.extend(extra);
    out
}

/// The side of `line` that `other` lies on, seen from the place of `line` nearest `at` and looking the way the line runs;
/// `None` where `other` lies on the line itself (no side to tell).
fn facing_side(line: &[Pt], other: &[Pt], at: Pt) -> Option<Side> {
    if line.len() < 2 || other.len() < 2 {
        return None;
    }
    let origin = point_along(line, along_line(line, at));
    let toward = point_along(other, along_line(other, at));
    let heading = naves_core::rail::line_heading_at(line, at);
    let dir = (heading.sin(), heading.cos());
    // the side `naves_core::corridor` measures with: the sign of `dir x (toward - origin)`, positive for the left
    let cross = dir.0 * (toward.1 - origin.1) - dir.1 * (toward.0 - origin.0);
    if cross > MOVE_M {
        Some(Side::Left)
    } else if cross < -MOVE_M {
        Some(Side::Right)
    } else {
        None
    }
}

/// The railway fitted plainly (spec 5.1, ruling R18): the fit that chooses the widened curves, on the lines `stretches` are
/// drawn on. A stretch of a trackbed carries no track and is not widened; a tunnel and a trackbed are left out of the fit.
/// `widen` is the cache of the widenings of the whole step: a stretch whose inputs did not change is not widened again.
fn fit_rails(
    stretches: &[Stretch],
    catalog: &PieceCatalog,
    spec: &RailSpec<'_>,
    road_lines: &[Vec<Pt>],
    widen: &mut WidenCache,
) -> RailFit {
    let (mut fitted, lines, widening) = place_widened_rails_with(
        catalog,
        stretches,
        &BTreeMap::new(),
        spec.small_ok,
        spec.skip_widen,
        spec.skip,
        spec.strict_nodes,
        road_lines,
        widen,
    );
    for stretch in &mut fitted {
        stretch.path = (spec.skip_widen)(stretch);
    }
    RailFit {
        stretches: fitted,
        lines,
        widening,
    }
}

/// `rails` with the lines of `fit` and the line of OpenStreetMap of every stretch it moved kept in [`Rails::osm_lines`]
/// (a crossing only the moved line makes is none, [`naves_core::roadnet`]).
fn with_fit(rails: &Rails, fit: &RailFit) -> Rails {
    let mut out = rails.clone();
    out.stretches.clone_from(&fit.stretches);
    for stretch in &out.stretches {
        if let Some(osm) = rails.stretches.iter().find(|other| other.id == stretch.id)
            && osm.points != stretch.points
        {
            out.osm_lines
                .entry(stretch.id.clone())
                .or_insert_with(|| osm.points.clone());
        }
    }
    out
}

/// The platforms of `platforms` as the `Extras` of their tracks (spec 4.1, rulings R43 and R54): each widens the side of the
/// track it lies on, over its own length, by the far edge of the platform and the path along it
/// ([`naves_core::railclear::PLATFORM_CLEAR_M`]) less what the bed already takes on that side.
fn platform_extras(members: &mut [Member], platforms: &[PlatformLine]) {
    for platform in platforms {
        let Some(member) = members
            .iter_mut()
            .find(|member| member.kind == Kind::Rail && member.id == platform.own)
        else {
            continue;
        };
        let length = polyline_length(&member.line);
        let from_m = platform.from_m.clamp(0.0, length);
        let to_m = platform.to_m.clamp(0.0, length);
        let half_m = platform.far_m + naves_core::railclear::PLATFORM_CLEAR_M - member.half_m;
        if !(to_m > from_m && half_m > 0.0) {
            continue;
        }
        member.extras.push(Extra {
            from_m,
            to_m,
            side: platform.side,
            half_m,
        });
    }
}

/// The ends of the roads that lie under another road which the step moved, with the line each of them makes of it (spec 5.3:
/// the line's placement is worked out anew from the moved lines).
///
/// A dead end that is drawn under the surface of a road beside it has nothing that would be re-placed: the road it lies under
/// moves away, and the end would stay where it was — outside that road, with the cap of the piece showing on the ground beside
/// it. So the end goes with the road it lies under, moved by that road's own displacement at the place it lies under it: the
/// place is taken along the old line and read off the new one, so an end under a road that bends goes where the bend goes.
///
/// The shift falls off along the line (see [`tapered`]): a road of OpenStreetMap is drawn with a point every few metres, and
/// moving only the end point folds the last segment back on itself when the move is longer than it. A taper that would reach
/// into a [`Hold`] makes no follow at all — the held part stays where it is drawn, and the run it is in stays reported.
///
/// Only an end that is *inside* the other road's surface ([`OVERLAY_INSIDE_M`] short of its edge — an overlay, not a junction
/// at the edge of it), that shares no OpenStreetMap node with the other road (a junction is placed by the solve, and its arms
/// go with its node) and that no node of the solution has already placed follows. `drawn` holds the lines as they were before
/// the solve, by index; `moved_lines` the moved lines by the members' ids; `nodes` the nodes the solve placed.
///
/// The target is the place on the *moved* line nearest to the end, so an end whose own road the solve moved a little is put
/// back under the road as well: the shift is the rest of the way from where the end stands now. (The same distance along the
/// moved line would put the end somewhere else where the moved road became longer or shorter than the drawn one.)
fn follow_moved_ends(
    members: &[Member],
    drawn: &[Vec<Pt>],
    moved_lines: &BTreeMap<String, Vec<Pt>>,
    nodes: &BTreeMap<i64, Pt>,
) -> Vec<(usize, Vec<Pt>)> {
    let mut out: Vec<(usize, Vec<Pt>)> = Vec::new();
    // how many members end at each node: a far end that is a junction (a node another member ends at) is not free to move
    let mut degree: BTreeMap<i64, usize> = BTreeMap::new();
    for node in members
        .iter()
        .flat_map(|member| member.nodes)
        .filter(|node| *node != NO_NODE)
    {
        *degree.entry(node).or_default() += 1;
    }
    for (i, member) in members.iter().enumerate() {
        // a trackbed stays where it is drawn: no road's move takes its end along
        if member.kind != Kind::Road || member.trackbed {
            continue;
        }
        let Some(was) = drawn.get(i) else {
            continue;
        };
        for at_start in [true, false] {
            let Some(&end) = (if at_start { was.first() } else { was.last() }) else {
                continue;
            };
            if nodes.contains_key(member.nodes.get(usize::from(!at_start)).unwrap_or(&NO_NODE)) {
                continue;
            }
            let Some(target) = under_moved(&member.nodes, end, members, drawn, moved_lines) else {
                continue;
            };
            // from where the end stands now — the solve may have moved its road a little — to where it has to be
            let Some(now) = (if at_start {
                member.line.first()
            } else {
                member.line.last()
            })
            .copied() else {
                continue;
            };
            let delta = (target.0 - now.0, target.1 - now.1);
            let move_m = delta.0.hypot(delta.1);
            if move_m <= MOVE_M {
                continue;
            }
            let length = polyline_length(was);
            let taper = taper_of(move_m, length);
            if taper <= 0.0 || taper_hits_hold(member, length, taper, at_start) {
                continue;
            }
            // a line no longer than the taper it would need has nowhere for the shift to fall off: spreading it out would
            // stretch the line over its whole length (and, where the end moves further than the line is long, turn it round),
            // so the whole line goes with the road, its direction and its length as drawn (R4) — but only where its far end is
            // free: a far end that is a junction would be torn off the arms that stay, so the end is not followed and the run
            // stays reported
            let far = member
                .nodes
                .get(usize::from(at_start))
                .copied()
                .unwrap_or(NO_NODE);
            let free = far == NO_NODE || degree.get(&far).copied().unwrap_or(0) <= 1;
            if length <= taper && !free {
                continue;
            }
            let line = if length <= taper {
                member
                    .line
                    .iter()
                    .map(|p| (p.0 + delta.0, p.1 + delta.1))
                    .collect()
            } else {
                tapered(&member.line, delta, taper, at_start)
            };
            if line.len() >= 2 {
                out.push((i, line));
            }
        }
    }
    out
}

/// The length over which the shift of a followed end falls off, in metres: four times the move, so that a point keeps three
/// quarters of its own spacing where the line runs across the move, and [`TAPER_M`] where that is longer and still fits inside
/// the line — the gentler taper. Never longer than the line itself: the end that does not follow stays where it is drawn.
fn taper_of(move_m: f64, length: f64) -> f64 {
    let wanted = (4.0 * move_m).max(if TAPER_M <= length { TAPER_M } else { 0.0 });
    wanted.min(length)
}

/// Whether the taper of a followed end would reach into a [`Hold`] of `member`: the `taper` metres in from the end that
/// follows, which stay as drawn.
fn taper_hits_hold(member: &Member, length: f64, taper: f64, at_start: bool) -> bool {
    let (from_m, to_m) = if at_start {
        (0.0, taper)
    } else {
        (length - taper, length)
    };
    member
        .holds
        .iter()
        .any(|hold| hold.from_m < to_m && from_m < hold.to_m)
}

/// `line` with the end `delta` away from where it is drawn, the shift falling off linearly over the last (or first) `taper`
/// metres: the point where the taper begins is inserted, so that no segment has to take the whole shift and fold the line back
/// on itself.
fn tapered(line: &[Pt], delta: Pt, taper: f64, at_start: bool) -> Vec<Pt> {
    let length = polyline_length(line);
    if !taper.is_finite() || taper <= 0.0 || !length.is_finite() || length <= 0.0 {
        return line.to_vec();
    }
    // where the taper begins, measured from the start of the line, and the share of `delta` a place along the line takes
    let anchor = if at_start { taper } else { length - taper };
    let share = |along: f64| -> f64 {
        let into = if at_start {
            anchor - along
        } else {
            along - anchor
        };
        (into / taper).clamp(0.0, 1.0)
    };
    let mut out: Vec<Pt> = Vec::with_capacity(line.len() + 1);
    let mut walked = 0.0;
    let mut inserted = false;
    for (k, p) in line.iter().enumerate() {
        if let Some(before) = k.checked_sub(1).and_then(|j| line.get(j)) {
            walked += (p.0 - before.0).hypot(p.1 - before.1);
        }
        // the place the taper begins: inserted before the first drawn point past it
        if !inserted && walked > anchor {
            let at = point_along(line, anchor);
            if out
                .last()
                .is_none_or(|last: &Pt| (last.0 - at.0).hypot(last.1 - at.1) > 0.0)
            {
                out.push(at);
            }
            inserted = true;
        }
        let s = share(walked);
        out.push((p.0 + delta.0 * s, p.1 + delta.1 * s));
    }
    out
}

/// How far the furthest sample of the drawn line `was` lies from the line `now`, in metres: what a followed member's
/// `furthest_m` is. The other way round is no measure of a taper — the points of a followed end slide along the line it is
/// drawn on, so each of them lies on the line it came from.
fn furthest_of(was: &[Pt], now: &[Pt]) -> f64 {
    densify(was)
        .iter()
        .filter_map(|p| distance_to(*p, now))
        .fold(0.0, f64::max)
}

/// Where the end `end` has to stand to stay inside a road's surface that the step moved: the place on that road's moved line
/// nearest to `end`, `None` where the end is not inside a road's surface or lies at one that shares a node with it.
fn under_moved(
    nodes: &[i64; 2],
    end: Pt,
    members: &[Member],
    drawn: &[Vec<Pt>],
    moved_lines: &BTreeMap<String, Vec<Pt>>,
) -> Option<Pt> {
    for (j, other) in members.iter().enumerate() {
        if other.kind != Kind::Road
            || other
                .nodes
                .iter()
                .any(|n| *n != NO_NODE && nodes.contains(n))
        {
            continue;
        }
        let (Some(was), Some(now)) = (drawn.get(j), moved_lines.get(&other.id)) else {
            continue;
        };
        let Some(gap) = distance_to(end, was) else {
            continue;
        };
        if gap > other.half_m - OVERLAY_INSIDE_M {
            continue;
        }
        return Some(point_along(now, along_line(now, end)));
    }
    None
}

/// How far inside another road an end has to lie to count as drawn under it, in metres: a road's own surface short of its
/// edge, so that an end that meets another at its edge is a junction and not an overlay.
const OVERLAY_INSIDE_M: f64 = 0.5;

/// `graph` with the lines and nodes the step moved (see [`move_stretches`]), and its crossings where the moved nodes now
/// are.
fn move_graph(
    graph: &mut RoadGraph,
    moved_lines: &BTreeMap<String, Vec<Pt>>,
    nodes: &BTreeMap<i64, Pt>,
) {
    move_stretches(&mut graph.stretches, moved_lines, nodes);
    graph.crossings = naves_core::roadnet::crossings_of(&graph.stretches);
}

/// The lines of `stretches` moved where `moved_lines` names them, and the ends of every stretch that ends at a node that
/// moved cut to its new position (spec 5.4): the arms of a junction and the stretches that are no members go with it.
fn move_stretches(
    stretches: &mut [Stretch],
    moved_lines: &BTreeMap<String, Vec<Pt>>,
    nodes: &BTreeMap<i64, Pt>,
) {
    for stretch in stretches {
        if let Some(line) = moved_lines.get(&stretch.id) {
            stretch.points.clone_from(line);
        }
        if let Some(at) = nodes.get(&stretch.start)
            && let Some(first) = stretch.points.first_mut()
        {
            *first = *at;
        }
        if let Some(at) = nodes.get(&stretch.end)
            && let Some(last) = stretch.points.last_mut()
        {
            *last = *at;
        }
    }
}

/// The groups of the members (spec 5.2): the sets that are connected by a neighbourhood or by an OpenStreetMap node two of
/// them may move, each in the order of the members and without the sets of a single member, which have nothing to solve.
fn groups_of(members: &[Member]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..members.len()).collect();
    for (a, _, b, _) in neighbours(members) {
        join(&mut parent, a, b);
    }
    // water asks water for no room, so it is no neighbour either: two reaches that can come near each other are solved in
    // one group, so that the guard sees both
    let wide = |m: &Member| m.half_m + m.max_move_m;
    let waters: Vec<(usize, &Member)> = members
        .iter()
        .enumerate()
        .filter(|(_, m)| m.reach)
        .collect();
    let widest = waters.iter().map(|(_, m)| wide(m)).fold(0.0, f64::max);
    let boxes = Boxes::of(waters.iter().map(|(_, m)| m.line.as_slice()));
    for (k, &(i, a)) in waters.iter().enumerate() {
        // a metre more than any two reach, so that rounding leaves none out: the lines themselves are asked below
        for other in boxes.near(bounds_of(&a.line, wide(a) + widest + 1.0)) {
            let Some(&(j, b)) = waters.get(other).filter(|_| other > k) else {
                continue;
            };
            // two that are in one group already need no look
            if root(&parent, i) != root(&parent, j)
                && lines_within(&a.line, &b.line, wide(a) + wide(b))
            {
                join(&mut parent, i, j);
            }
        }
    }
    // a culvert asks no room, so it is no neighbour: it joins the group of what crosses it, for the crossings to be watched
    let boxes = Boxes::of(members.iter().map(|m| m.line.as_slice()));
    for (c, culvert) in members.iter().enumerate().filter(|(_, m)| m.culvert) {
        for i in boxes.near(bounds_of(&culvert.line, 0.0)) {
            let Some(member) = members.get(i).filter(|_| i != c) else {
                continue;
            };
            if !lines_cross_at(&member.line, &culvert.line).is_empty() {
                join(&mut parent, i, c);
            }
        }
    }
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, member) in members.iter().enumerate() {
        if !member.free {
            continue;
        }
        for node in member.nodes {
            if node != NO_NODE {
                at.entry(node).or_default().push(i);
            }
        }
    }
    for indices in at.values() {
        for pair in indices.windows(2) {
            if let [a, b] = *pair {
                join(&mut parent, a, b);
            }
        }
    }
    let roots: Vec<usize> = (0..members.len()).map(|i| root(&parent, i)).collect();
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, root) in roots.into_iter().enumerate() {
        by_root.entry(root).or_default().push(i);
    }
    by_root
        .into_values()
        .filter(|group| group.len() > 1)
        .collect()
}

/// Whether the two lines come within `near` metres of each other anywhere: at a vertex of either, or where they cross.
fn lines_within(a: &[Pt], b: &[Pt], near: f64) -> bool {
    let vertex_near = |from: &[Pt], to: &[Pt]| {
        from.iter()
            .any(|&p| distance_to(p, to).is_some_and(|d| d <= near))
    };
    vertex_near(a, b) || vertex_near(b, a) || !lines_cross_at(a, b).is_empty()
}

/// The root of the set `i` belongs to.
fn root(parent: &[usize], i: usize) -> usize {
    let mut current = i;
    while let Some(&next) = parent.get(current) {
        if next == current {
            return current;
        }
        current = next;
    }
    current
}

/// The two sets of `a` and `b` merged.
fn join(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (root(parent, a), root(parent, b));
    if ra == rb {
        return;
    }
    if let Some(slot) = parent.get_mut(ra.max(rb)) {
        *slot = ra.min(rb);
    }
}

/// Whether `stretch` is an abandoned trackbed: a path laid on its old line, no track. The fit marks it ([`fit_rails`]); the
/// input of the step (`split_rails`) carries no mark, so everything that asks reads the **fitted** stretches.
fn is_trackbed(stretch: &Stretch) -> bool {
    stretch.family.is_rail() && stretch.path
}

/// The ids of the trackbeds of `fitted` that are bridges in OpenStreetMap: no bridge is built over them
/// (`rail_bridge_not_built`), so nothing leads up to one in the step. The same test as [`members`], which leaves them out.
fn trackbed_bridges(fitted: &Rails) -> BTreeSet<String> {
    fitted
        .stretches
        .iter()
        .filter(|stretch| is_trackbed(stretch) && stretch.bridge)
        .map(|stretch| stretch.id.clone())
        .collect()
}

/// What the holds of a build are read from: the roundabouts, the places where two lines cross, and the arms that lead up
/// to a bridge or a tunnel.
struct HoldSources {
    /// The ring each stretch of a roundabout belongs to, by the ring's lowest stretch id.
    ring_of: BTreeMap<String, String>,
    /// Where two lines cross, by the id of each of the two stretches: the place and the id of the *other* line, which is
    /// what holds it there.
    crossings: BTreeMap<String, Vec<(Pt, String)>>,
    /// The part of an arm that leads up to a bridge or a tunnel, by the arm's stretch id, with the cause (`Bridge` or
    /// `Tunnel`) and the id of the bridge or tunnel it leads to.
    approaches: BTreeMap<String, Vec<(f64, f64, Cause, String)>>,
}

impl HoldSources {
    /// The holds of `built` and `rails` (spec 5.2).
    fn of(built: &RoadGraph, rails: &Rails) -> HoldSources {
        HoldSources::with(built, rails, &BTreeSet::new())
    }

    /// [`HoldSources::of`] for the corridor step itself: a trackbed that is a bridge in OpenStreetMap holds no approach,
    /// since the build lays no path over it (`rail_bridge_not_built`), so no road is told a bridge is built there. The height
    /// solves ([`bridge_holds`]) keep their approaches as they were.
    fn for_step(
        built: &RoadGraph,
        rails: &Rails,
        trackbed_bridges: &BTreeSet<String>,
    ) -> HoldSources {
        HoldSources::with(built, rails, trackbed_bridges)
    }

    fn with(built: &RoadGraph, rails: &Rails, no_approach: &BTreeSet<String>) -> HoldSources {
        // the rings hold their stretches whole: a roundabout's arc and its connections are what a piece is built for
        let mut ring_of: BTreeMap<String, String> = BTreeMap::new();
        for ring in rings(built).iter().filter(|ring| ring.roundabout) {
            let name = ring
                .stretches
                .iter()
                .filter_map(|&i| built.stretches.get(i))
                .map(|s| s.id.as_str())
                .min()
                .unwrap_or_default()
                .to_owned();
            for &i in &ring.stretches {
                if let Some(stretch) = built.stretches.get(i) {
                    ring_of.insert(stretch.id.clone(), name.clone());
                }
            }
        }
        // the places where two lines cross: the block, the barriers and the culvert stand where they stood, and a road
        // that passes under a bridge or crosses a track stays where it passes (spec 5.2: a crossing of two members is held).
        // A crossing may not be made or removed by the step.
        let joined = join_rails(built, rails);
        let mut crossings: BTreeMap<String, Vec<(Pt, String)>> = BTreeMap::new();
        // a place where two lines cross holds both of them, each named by the other
        let mut note_pair = |first: &str, second: &str, at: Pt| {
            crossings
                .entry(first.to_owned())
                .or_default()
                .push((at, second.to_owned()));
            crossings
                .entry(second.to_owned())
                .or_default()
                .push((at, first.to_owned()));
        };
        for crossing in road_rail_crossings(&joined.stretches) {
            let ids: Vec<&str> = crossing
                .stretches
                .iter()
                .filter_map(|&index| joined.stretches.get(index))
                .map(|stretch| stretch.id.as_str())
                .collect();
            if let [first, second] = ids[..] {
                note_pair(first, second, crossing.point);
            }
        }
        for crossing in over_crossings(&joined) {
            let ids: Vec<&str> = [crossing.upper, crossing.lower]
                .into_iter()
                .filter_map(|index| joined.stretches.get(index))
                .map(|stretch| stretch.id.as_str())
                .collect();
            if let [first, second] = ids[..] {
                note_pair(first, second, crossing.at);
            }
        }
        // the 25 m of line on each side of a bridge and of a tunnel: what leads up to it does not bend there either. The
        // arm may be shorter than that, so the metres carry on into the next stretch of a line that goes straight on
        let approaches = approaches_of(built, rails, no_approach);
        HoldSources {
            ring_of,
            crossings,
            approaches,
        }
    }
}

/// The holds of every member (spec 5.2): a bridge and a tunnel with [`PLAN_BRIDGE_HOLD_M`] at each end, a tunnel whole, the
/// places where a road and a railway cross with [`PLAN_CROSSING_END_M`] at each side, a roundabout, a `naves:keep=yes` way
/// that the planning does not take, a stretch inside a lot and an end at the map's edge.
///
/// Nothing else holds a member: a wall and a leaning ground are what the solve moves, and the arms of a junction go with its
/// node. A junction of two roads is no hold either — the junction piece, the overlay rule and the junction angles are worked
/// out again on the moved lines, and a road that were held 10 m either side of every road it meets could never move away
/// from the track beside it. A place where two lines cross, one over the other or at grade, is one (spec 5.2): the step may
/// not make or remove a crossing, so a road that passes under a bridge stays where it passes.
fn hold_members(
    members: &mut [Member],
    built: &RoadGraph,
    rails: &Rails,
    trackbed_bridges: &BTreeSet<String>,
    held: &Holds<'_>,
) {
    let stretches: BTreeMap<&str, &Stretch> = built
        .stretches
        .iter()
        .chain(&rails.stretches)
        .map(|stretch| (stretch.id.as_str(), stretch))
        .collect();
    let sources = HoldSources::for_step(built, rails, trackbed_bridges);
    let mut holds: BTreeMap<String, Vec<Hold>> = BTreeMap::new();
    for member in members.iter() {
        let found = holds_of(
            member,
            stretches.get(member.id.as_str()).copied(),
            &sources,
            held,
        );
        if !found.is_empty() {
            holds.insert(member.id.clone(), found);
        }
    }
    for member in members.iter_mut() {
        if let Some(found) = holds.remove(&member.id) {
            member.holds = found;
        }
    }
}

/// The holds along one `member` (spec 5.2), with the stretch it is drawn from where the graph has one.
fn holds_of(
    member: &Member,
    stretch: Option<&Stretch>,
    sources: &HoldSources,
    held: &Holds<'_>,
) -> Vec<Hold> {
    let mut found: Vec<Hold> = Vec::new();
    let length = polyline_length(&member.line);
    if let Some(stretch) = stretch {
        // a bridge and a tunnel are built where they are; a kept way and a lot's street stay as they are drawn
        let whole = |cause: Cause, by: &str| Hold {
            from_m: 0.0,
            to_m: length,
            cause,
            by: by.to_owned(),
        };
        if stretch.bridge || stretch.tunnel {
            let cause = if stretch.tunnel {
                Cause::Tunnel
            } else {
                Cause::Bridge
            };
            found.push(whole(cause, &stretch.id));
        }
        if stretch.held && !stretch.plan {
            found.push(whole(Cause::KeptByTag, &stretch.id));
        }
        if let Some(name) = sources.ring_of.get(&stretch.id) {
            found.push(whole(Cause::Roundabout, name));
        }
        if let Some(lot) = lot_holding(held.lots, member) {
            found.push(whole(Cause::Lot, lot));
        }
    }
    // the block, the barriers and the culvert of a crossing, ten metres each side of it; what holds it is the other line
    if let Some(points) = sources.crossings.get(&member.id) {
        for &(point, ref other) in points {
            let along = along_line(&member.line, point);
            found.push(Hold {
                from_m: (along - PLAN_CROSSING_END_M).max(0.0),
                to_m: (along + PLAN_CROSSING_END_M).min(length),
                cause: Cause::Crossing,
                by: other.clone(),
            });
        }
    }
    // the 25 m of line that leads up to a bridge or a tunnel, with the cause of what it leads to
    if let Some(parts) = sources.approaches.get(&member.id) {
        for &(from_m, to_m, cause, ref by) in parts {
            found.push(Hold {
                from_m,
                to_m,
                cause,
                by: by.clone(),
            });
        }
    }
    // an end at the map's edge moves nowhere: a move there changes where the line leaves the map. The hold covers the last
    // metres of the line like a bridge's approach does — a hold of no width would have to meet the walk's own length exactly
    // to catch the end sample, and `to_m` is the length the step measured, not the solve's running sum
    let edge_m = PLAN_BRIDGE_HOLD_M.min(length);
    for (at_start, end) in [
        (true, member.line.first().copied()),
        (false, member.line.last().copied()),
    ] {
        let Some(end) = end else {
            continue;
        };
        if !at_edge(held.map_m, end) {
            continue;
        }
        let (from_m, to_m) = if at_start {
            (0.0, edge_m)
        } else {
            (length - edge_m, length)
        };
        found.push(Hold {
            from_m,
            to_m,
            cause: Cause::MapEdge,
            by: "map edge".to_owned(),
        });
    }
    found
}

/// The 25 m [`PLAN_BRIDGE_HOLD_M`] of line that leads up to every bridge and tunnel on each of its two ends, by the id of
/// the arm it lies on (spec 5.2). An arm shorter than that carries the rest of the metres on, from the node it reaches into
/// the stretch that goes on there, so that a bridge keeps its whole approach however the ways were drawn.
fn approaches_of(
    built: &RoadGraph,
    rails: &Rails,
    no_approach: &BTreeSet<String>,
) -> BTreeMap<String, Vec<(f64, f64, Cause, String)>> {
    let stretches: Vec<&Stretch> = built.stretches.iter().chain(&rails.stretches).collect();
    // the arms that end at each node, by index, with whether the node is their start
    let mut at: BTreeMap<i64, Vec<(usize, bool)>> = BTreeMap::new();
    for (i, stretch) in stretches.iter().enumerate() {
        for (node, from_start) in [(stretch.start, true), (stretch.end, false)] {
            if node != NO_NODE {
                at.entry(node).or_default().push((i, from_start));
            }
        }
    }
    let mut out: BTreeMap<String, Vec<(f64, f64, Cause, String)>> = BTreeMap::new();
    for (i, stretch) in stretches.iter().enumerate() {
        if !(stretch.bridge || stretch.tunnel)
            || (stretch.bridge && no_approach.contains(&stretch.id))
        {
            continue;
        }
        let cause = if stretch.tunnel {
            Cause::Tunnel
        } else {
            Cause::Bridge
        };
        for node in [stretch.start, stretch.end] {
            if node == NO_NODE {
                continue;
            }
            let mut todo: Vec<(i64, f64, usize, usize)> = vec![(node, PLAN_BRIDGE_HOLD_M, 0, i)];
            let mut seen: BTreeSet<usize> = BTreeSet::new();
            while let Some((node, left, hops, from)) = todo.pop() {
                if left <= 0.0 || hops > APPROACH_HOPS_MAX {
                    continue;
                }
                for &(k, from_start) in at.get(&node).map(Vec::as_slice).unwrap_or_default() {
                    if k == i || k == from || !seen.insert(k) {
                        continue;
                    }
                    let Some(arm) = stretches.get(k) else {
                        continue;
                    };
                    let length = polyline_length(&arm.points);
                    let part = left.min(length);
                    let (from_m, to_m) = if from_start {
                        (0.0, part)
                    } else {
                        (length - part, length)
                    };
                    out.entry(arm.id.clone()).or_default().push((
                        from_m,
                        to_m,
                        cause,
                        stretch.id.clone(),
                    ));
                    if part < left {
                        // the arm is used up: the rest of the 25 m goes on from its far end
                        let next = if from_start { arm.end } else { arm.start };
                        if next != NO_NODE {
                            todo.push((next, left - part, hops + 1, k));
                        }
                    }
                }
            }
        }
    }
    for parts in out.values_mut() {
        parts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        parts.dedup();
    }
    out
}

/// How many stretches the 25 m of an approach may reach on past a node that has no room for them: a short stub between a
/// bridge and another junction is rare, and a walk that runs away would hold a whole line.
const APPROACH_HOPS_MAX: usize = 4;

/// The lot of `lots` that `member` lies in, by its middle: a stretch inside a lot is held (spec 5.2), its access road was
/// cut at the lot's edge before the corridor step looked at it.
fn lot_holding<'a>(lots: &'a [HeldLot<'a>], member: &Member) -> Option<&'a str> {
    let middle = middle_of(&member.line)?;
    lots.iter()
        .find(|lot| lot.holds(middle))
        .map(|lot| lot.area.id.as_str())
}

/// The middle of a line by its length, in map metres: the point half way along it.
fn middle_of(line: &[Pt]) -> Option<Pt> {
    let half = polyline_length(line) / 2.0;
    if !half.is_finite() || half <= 0.0 {
        return line.first().copied();
    }
    let mut walked = 0.0;
    let points = densify(line);
    for pair in points.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.last()) else {
            continue;
        };
        let step = (b.0 - a.0).hypot(b.1 - a.1);
        if step > 0.0 && walked + step >= half {
            let t = (half - walked) / step;
            return Some((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
        }
        walked += step;
    }
    points.last().copied()
}

/// Whether `at` lies at the edge of the map of extent `map_m`: within a sample step of one of its four sides.
fn at_edge(map_m: (Pt, Pt), at: Pt) -> bool {
    let ((min_x, min_y), (max_x, max_y)) = map_m;
    [at.0 - min_x, max_x - at.0, at.1 - min_y, max_y - at.1]
        .into_iter()
        .any(|d| d.is_finite() && d <= STEP_M)
}

#[cfg(test)]
mod tests {
    use super::*;
    use naves_core::catalog::Family;
    use naves_core::corridor::solve;
    use naves_core::features::Oneway;

    /// A road stretch of `points` with `nodes` as its two ends, a bridge or a tunnel as the flags say and nothing else.
    fn stretch(
        id: &str,
        points: Vec<Pt>,
        nodes: (i64, i64),
        bridge: bool,
        tunnel: bool,
    ) -> Stretch {
        found_track(id, Family::Asf1, points, nodes, bridge, tunnel)
    }

    /// [`stretch`] of the road `family` (or of a railway).
    fn found_track(
        id: &str,
        family: Family,
        points: Vec<Pt>,
        nodes: (i64, i64),
        bridge: bool,
        tunnel: bool,
    ) -> Stretch {
        Stretch {
            id: id.to_owned(),
            family,
            drivable: true,
            bridge,
            tunnel,
            roundabout: false,
            layer: 0,
            oneway: Oneway::No,
            points,
            start: nodes.0,
            end: nodes.1,
            bridge_kind: None,
            bridge_offset: 0.0,
            use_sidepath: false,
            paved_m: 0.0,
            unpaved_m: 0.0,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
            service: false,
            path: false,
            ways: Vec::new(),
        }
    }

    /// The graph of `stretches` with no crossings.
    fn graph(stretches: Vec<Stretch>) -> RoadGraph {
        RoadGraph {
            stretches,
            crossings: Vec::new(),
        }
    }

    /// Rails of no stretch.
    fn no_rails() -> Rails {
        Rails {
            drawn_roads: BTreeMap::new(),
            stretches: Vec::new(),
            shared: Vec::new(),
            osm_lines: BTreeMap::new(),
            interrupted: BTreeSet::new(),
        }
    }

    /// The nodes a test build's fit has to close exactly at: none.
    static NO_STRICT_NODES: BTreeSet<i64> = BTreeSet::new();

    /// The fit of the railway a test build gives: no stretch is a spur, an industrial line or a trackbed, no node has to close
    /// exactly and no track has a platform.
    fn plain_spec() -> RailSpec<'static> {
        RailSpec {
            small_ok: &|_| false,
            skip_widen: &|_| false,
            skip: &|stretch| stretch.tunnel,
            strict_nodes: &NO_STRICT_NODES,
            platforms: &[],
            crossing_rounds: CROSSING_ROUNDS,
            stop: Stop::NEVER,
        }
    }

    /// The holds of a build of no lots on a map whose edge is far away.
    fn unheld() -> Holds<'static> {
        Holds {
            lots: &[],
            map_m: ((-1.0e6, -1.0e6), (1.0e6, 1.0e6)),
            network: None,
            areas: &[],
        }
    }

    /// The hold of `member` with `cause`.
    fn hold_with(found: &[Hold], cause: Cause) -> Hold {
        found
            .iter()
            .find(|hold| hold.cause == cause)
            .cloned()
            .expect("a hold of that cause")
    }

    /// A heightmap of `size` vertices 20 m apart, flat at 500 m: no ground for the solve to weigh a move by.
    fn flat_base(size: u32) -> Heightmap {
        Heightmap {
            size,
            cell_m: 20.0,
            h: vec![500.0; usize::try_from(size).unwrap_or_default().pow(2)],
        }
    }

    #[test]
    fn a_run_of_held_members_is_reported_as_still_short() {
        // a bridge beside a railway: the bridge is held whole and the railway by the first pass, so the step has no room
        // to make — and what it leaves behind is what it found
        let built = graph(vec![stretch(
            "road:1-2",
            vec![(0.0, 0.0), (200.0, 0.0)],
            (1, 2),
            true,
            false,
        )]);
        let rails = Rails {
            stretches: vec![found_track(
                "rail:3-4",
                Family::Rail,
                vec![(0.0, 2.0), (200.0, 2.0)],
                (3, 4),
                false,
                false,
            )],
            ..no_rails()
        };
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (_, _, report, _) = run(
            &built,
            &rails,
            &[],
            &catalog,
            &flat_base(65),
            &unheld(),
            &|_| 1,
            &plain_spec(),
        );
        assert!(!report.before.is_empty(), "no run is listed");
        assert_eq!(report.after, report.before);
        assert!(report.moved.is_empty(), "{:?}", report.moved);
        // every run left has its class, and a bridge is what holds these
        assert_eq!(report.classes.len(), report.after.len());
        assert!(
            report
                .classes
                .iter()
                .all(|class| *class == RunClass::Held(Cause::Bridge)),
            "{:?}",
            report.classes
        );
    }

    // with the water stage off the drawn water lines are measured and nothing more: no road gives way to a stream, and
    // no track is cut out of its channel
    #[test]
    fn without_the_water_stage_no_road_moves_or_is_cut_for_water() {
        let mut track = found_track(
            "road:5-6",
            Family::Mud,
            vec![(0.0, 60.0), (200.0, 60.0)],
            (5, 6),
            false,
            false,
        );
        track.drivable = false;
        let built = graph(vec![
            stretch(
                "road:1-2",
                vec![(0.0, 0.0), (200.0, 0.0)],
                (1, 2),
                false,
                false,
            ),
            track,
        ]);
        // a river beside the road and one the track lies in
        let river = |way: i64, y: f64| WaterLine {
            points: vec![(0.0, y), (200.0, y)],
            kind: naves_core::features::WaterKind::River,
            way,
            width_m: Some(10.0),
            intermittent: false,
        };
        let water = [river(9, 4.0), river(10, 62.0)];
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (graph, _, report, _) = run(
            &built,
            &no_rails(),
            &water,
            &catalog,
            &flat_base(65),
            &unheld(),
            &|_| 1,
            &plain_spec(),
        );
        assert_eq!(graph, built);
        assert!(report.moved.is_empty(), "{:?}", report.moved);
        assert!(report.dropped.is_empty(), "{:?}", report.dropped);
        assert!(report.holds.is_empty(), "{:?}", report.holds);
        assert!(report.exceptions.is_empty(), "{:?}", report.exceptions);
        // what the roads lack to the water is still told
        let of_water = |run: &Run| {
            report
                .ids
                .get(run.b)
                .is_some_and(|(kind, id)| *kind == Kind::Water && id == "9#0")
        };
        assert!(report.after.iter().any(of_water), "{:?}", report.after);
        assert_eq!(report.before, report.after);
        assert_eq!(report.classes.len(), report.after.len());
    }

    // without the water stage a lake beside a road still keeps it out of the water, and a track that it lacks room to
    // for that is explained by the water
    #[test]
    fn a_road_kept_from_a_track_by_a_lake_is_a_water_exception_with_the_water_stage_off() {
        let built = graph(vec![stretch(
            "road:1-2",
            vec![(0.0, 0.0), (200.0, 0.0)],
            (1, 2),
            false,
            false,
        )]);
        let rails = Rails {
            stretches: vec![found_track(
                "rail:5-6",
                Family::Rail,
                vec![(0.0, 6.0), (200.0, 6.0)],
                (5, 6),
                false,
                false,
            )],
            ..no_rails()
        };
        let lake = |id: &str, from: f64, to: f64| Obstacle {
            id: id.to_owned(),
            outline: vec![(-20.0, from), (220.0, from), (220.0, to), (-20.0, to)],
            margin_m: 0.0,
        };
        let areas = [
            lake("water-area-0", -60.0, -3.5),
            lake("water-area-1", 9.5, 60.0),
        ];
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (_, _, report, _) = run(
            &built,
            &rails,
            &[],
            &catalog,
            &flat_base(65),
            &Holds {
                areas: &areas,
                ..unheld()
            },
            &|_| 1,
            &plain_spec(),
        );
        assert!(!report.after.is_empty(), "{report:?}");
        assert!(
            report.exceptions.iter().any(|e| e.cause == Cause::Water),
            "{:?}",
            report.exceptions
        );
    }

    /// A straight line along x from `x0` to `x1` at `y`.
    fn along_x(x0: f64, x1: f64, y: f64) -> Vec<Pt> {
        vec![(x0, y), (x1, y)]
    }

    /// A road along y = 0 that a stream 1 m below it, 20 m wide, sends 7 m and more upwards, and a lake over y >= 7 that
    /// reaches only from x = 280 to 320.
    fn road_stream_and_a_short_lake() -> (Vec<Member>, Obstacle) {
        let stream = Member::water(
            "stream",
            along_x(0.0, 600.0, -1.0),
            [NO_NODE, NO_NODE],
            naves_core::corridor::Channel::of(WaterClass::Stream, Some(20.0)),
            WaterClass::Stream,
        );
        let road = Member::road(
            "road",
            along_x(0.0, 600.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let lake = Obstacle {
            id: "water-area-0".to_owned(),
            outline: vec![
                (280.0, 7.0),
                (320.0, 7.0),
                (320.0, 200.0),
                (280.0, 200.0),
                (280.0, 7.0),
            ],
            margin_m: 0.0,
        };
        // the water does not move (the build gives the step no free water until the water stage exists)
        let stream = Member {
            free: false,
            ..stream
        };
        (vec![stream, road], lake)
    }

    #[test]
    fn only_the_part_of_a_road_that_would_go_into_the_water_is_held() {
        let (members, lake) = road_stream_and_a_short_lake();
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(std::slice::from_ref(&lake), EVERYWHERE, &log);
        let solved = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        let y_at = |x: f64| {
            solved.lines[1]
                .windows(2)
                .filter(|two| two[0].0.min(two[1].0) <= x && x <= two[0].0.max(two[1].0))
                .map(|two| two[0].1)
                .fold(f64::MIN, f64::max)
        };
        // the road moves for the stream where there is no water ...
        assert!(y_at(20.0) > 5.0, "the road is at y = {}", y_at(20.0));
        assert!(y_at(580.0) > 5.0, "the road is at y = {}", y_at(580.0));
        // ... and stays out of the lake
        assert!(
            solved.lines[1]
                .iter()
                .all(|p| !(280.0..=320.0).contains(&p.0) || p.1 < 7.0),
            "{:?}",
            solved.lines[1]
        );
        // nothing is left in the water, so no finding
        assert!(
            log.lock().unwrap().wet.is_empty(),
            "{:?}",
            log.lock().unwrap().wet
        );
    }

    #[test]
    fn a_node_a_neighbour_drags_into_the_water_is_held() {
        // road A ends at node 2, where road B starts, and a stream beside B sends B (and so the node, and A's end with it)
        // up; a pond just above the node would take the end of A: A is held whole, which holds the node (plan Task 16, part
        // B3a; the stand at (5612, 5046) was a node dragged 1.9 m by a neighbour)
        let road = |id: &str, x0: f64, x1: f64, nodes: [i64; 2]| Member {
            nodes,
            ..Member::road(id, along_x(x0, x1, 0.0), [NO_NODE, NO_NODE], 6.0, 12.0)
        };
        let stream = Member {
            free: false,
            ..Member::water(
                "stream",
                along_x(100.0, 300.0, -1.0),
                [NO_NODE, NO_NODE],
                naves_core::corridor::Channel::of(WaterClass::Stream, Some(14.0)),
                WaterClass::Stream,
            )
        };
        let members = vec![
            stream,
            road("a", 0.0, 100.0, [1, 2]),
            road("b", 100.0, 300.0, [2, 3]),
        ];
        let pond = Obstacle {
            id: "water-area-0".to_owned(),
            outline: vec![
                (90.0, 12.0),
                (110.0, 12.0),
                (110.0, 100.0),
                (90.0, 100.0),
                (90.0, 12.0),
            ],
            margin_m: 6.0,
        };
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(std::slice::from_ref(&pond), EVERYWHERE, &log);
        // the plain solve does take the node into the pond
        let plain = solve(&members, &[], None, Params::FIRST).unwrap();
        let plain_wet = water_intrusions(
            &members,
            &ends_at_nodes(&members, &plain),
            std::slice::from_ref(&pond),
        );
        assert!(!plain_wet.is_empty(), "nodes {:?}", plain.nodes);
        let solved = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        let wet = water_intrusions(&members, &ends_at_nodes(&members, &solved), &[pond]);
        assert_eq!(wet.len(), 0, "{wet:?} nodes {:?}", solved.nodes);
        assert!(log.lock().unwrap().wet.is_empty());
    }

    #[test]
    fn an_end_does_not_follow_its_road_into_the_water() {
        // a stub of 12 m whose end follows a road that moved 2 m sideways and 3 m along: the end's piece would stand in the pond
        // (the stand at (5612, 5046) was such an end)
        let stub = Member::road(
            "stub",
            vec![(0.0, 0.0), (12.0, 0.0)],
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let pond = Obstacle {
            id: "water-area-0".to_owned(),
            outline: vec![
                (20.0, -20.0),
                (60.0, -20.0),
                (60.0, 20.0),
                (20.0, 20.0),
                (20.0, -20.0),
            ],
            margin_m: 6.0,
        };
        let was = stub.line.clone();
        let dry = vec![(0.0, 0.0), (12.0, 2.0)];
        let wet = vec![(0.0, 0.0), (16.0, 2.0)];
        let areas = Areas::of(std::slice::from_ref(&pond));
        assert!(follows_dry(&stub, &was, &dry, &areas));
        assert!(!follows_dry(&stub, &was, &wet, &areas));
    }

    #[test]
    fn a_road_that_the_water_covers_wherever_it_could_go_does_not_move() {
        // a lake that covers everything the stream could send the road into: it keeps its line, and nothing is logged as
        // standing in the water
        let (mut members, mut lake) = road_stream_and_a_short_lake();
        lake.outline = vec![
            (-10.0, 3.0),
            (610.0, 3.0),
            (610.0, 200.0),
            (-10.0, 200.0),
            (-10.0, 3.0),
        ];
        // the road is drawn at y = 0, outside the lake; the stream moves it up, into the lake everywhere
        members[1].nodes = [1, 2];
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(std::slice::from_ref(&lake), EVERYWHERE, &log);
        let solved = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        // held out of the lake: the road did not move into it
        assert!(
            solved.lines[1].iter().all(|p| p.1 < 3.0),
            "{:?}",
            solved.lines[1]
        );
    }

    /// A solution that moves nothing but the lines it is given, for the tests of [`long_moves`].
    fn solution_of(lines: Vec<Vec<Pt>>) -> Solution {
        let moved_m = vec![0.0; lines.len()];
        Solution {
            lines,
            nodes: BTreeMap::new(),
            moved_m,
            left: Vec::new(),
            solved: true,
            unknowns: 0,
        }
    }

    fn place(from: f64, to: f64, short: f64) -> Place {
        Place { from, to, short }
    }

    #[test]
    fn only_the_log_of_the_solve_that_is_kept_is_told() {
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(&[], EVERYWHERE, &log);
        let thrown = vec![vec![(0.0, 0.0), (1.0, 0.0)]];
        let kept = vec![vec![(0.0, 0.0), (2.0, 0.0)]];
        let mut wet = GuardLog::default();
        wet.wet
            .insert("thrown".to_owned(), ((1.0, 1.0), Cause::Water));
        wet.long.insert("thrown".to_owned());
        guard.note(&thrown, wet, Vec::new());
        let mut also = GuardLog::default();
        also.long.insert("kept".to_owned());
        guard.note(&kept, also, Vec::new());
        guard.commit(&solution_of(kept));
        let told = log.lock().unwrap().clone();
        assert!(told.wet.is_empty(), "{told:?}");
        assert_eq!(told.long, BTreeSet::from(["kept".to_owned()]));
    }

    /// A hairpin of a road 10 m wide whose legs run up `x = 0` and `x = 9` from `y = 0` to `y = 60`, its first leg held (as a
    /// bridge holds it), and a river beside its second leg at `x = 16` that the second leg has to make room for: the shape of
    /// road 591438390 of the Berchtesgaden map, whose second leg the river 23457752 sent onto the first.
    fn hairpin_beside_a_river() -> Vec<Member> {
        let mut line = vec![(0.0, 0.0), (0.0, 30.0)];
        for k in 0..=6 {
            let a = std::f64::consts::PI * (1.0 - f64::from(k) / 6.0);
            line.push((4.5 + 4.5 * a.cos(), 60.0 + 4.5 * a.sin()));
        }
        line.extend([(9.0, 30.0), (9.0, 0.0)]);
        let road = Member {
            holds: vec![Hold {
                from_m: 0.0,
                to_m: 55.0,
                cause: Cause::Bridge,
                by: "bridge".to_owned(),
            }],
            ..Member::road("road", line, [NO_NODE, NO_NODE], 10.0, 10.0)
        };
        let river = Member {
            free: false,
            ..Member::water(
                "river",
                vec![(16.0, -40.0), (16.0, 120.0)],
                [NO_NODE, NO_NODE],
                naves_core::corridor::Channel::of(WaterClass::River, None),
                WaterClass::River,
            )
        };
        vec![river, road]
    }

    #[test]
    fn a_hairpin_whose_legs_the_solve_pushes_together_does_not_knot() {
        let members = hairpin_beside_a_river();
        // the plain solve ties the hairpin's tip into a knot, which no piece follows (plan Task 16, part B3a)
        let plain = solve(&members, &[], None, Params::FIRST).unwrap();
        assert!(
            !folds(&members, &plain.lines).is_empty(),
            "{:?}",
            plain.lines[1]
        );
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(&[], EVERYWHERE, &log);
        let solved = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        assert_eq!(
            folds(&members, &solved.lines),
            Vec::new(),
            "{:?}",
            solved.lines[1]
        );
    }

    #[test]
    fn a_knot_left_after_the_last_round_is_told_once_for_the_kept_solve() {
        // with no round left to hold it, the knot of the hairpin stays: the solve that is kept tells it once, with its place
        // and its turn
        let members = hairpin_beside_a_river();
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(&[], EVERYWHERE, &log);
        let knotted = solve_dry_rounds(&members, &guard, None, Params::FIRST, 0).unwrap();
        assert!(log.lock().unwrap().knots.is_empty(), "told before commit");
        guard.commit(&knotted);
        let told = log.lock().unwrap().clone();
        assert_eq!(told.knots.len(), 1, "{told:?}");
        let (id, knot) = told.knots.iter().next().unwrap();
        assert_eq!(id, "road");
        assert!(knot.at.1 > 55.0 && knot.turn_deg > 225.0, "{knot:?}");
        // the report carries it to the build's finding
        let report = CorridorReport {
            knots: told
                .knots
                .iter()
                .map(|(id, knot)| (id.clone(), *knot))
                .collect(),
            ..CorridorReport::default()
        };
        assert_eq!(report.knots.len(), 1);
    }

    #[test]
    fn a_knot_of_a_trial_that_is_thrown_away_is_not_told() {
        // the same knot in a trial whose solve the step does not keep: the kept solve (with its rounds) has no knot, and
        // nothing is told
        let members = hairpin_beside_a_river();
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(&[], EVERYWHERE, &log);
        let trial = solve_dry_rounds(&members, &guard, None, Params::FIRST, 0).unwrap();
        let kept = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        assert_ne!(trial.lines, kept.lines);
        guard.commit(&kept);
        let told = log.lock().unwrap().clone();
        assert!(told.knots.is_empty(), "{told:?}");
    }

    #[test]
    fn what_a_discarded_solve_found_is_not_told_for_the_kept_one() {
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(&[], EVERYWHERE, &log);
        let kept = vec![vec![(0.0, 0.0), (2.0, 0.0)]];
        guard.note(&kept, GuardLog::default(), Vec::new());
        let window = Hold {
            from_m: 0.0,
            to_m: 2.0,
            cause: Cause::Water,
            by: "water area".to_owned(),
        };
        let mut earlier = GuardLog::default();
        earlier
            .wet
            .insert("water".to_owned(), ((1.0, 1.0), Cause::Water));
        earlier.knots.insert(
            "knot".to_owned(),
            Fold {
                at: (1.0, 1.0),
                turn_deg: 250.0,
            },
        );
        earlier.held.insert("road".to_owned(), vec![window.clone()]);
        earlier.long.insert("long".to_owned());
        guard.inherit(&kept, &(earlier, Vec::new()));
        guard.commit(&solution_of(kept));
        let told = log.lock().unwrap().clone();
        assert!(told.wet.is_empty() && told.knots.is_empty(), "{told:?}");
        // the holds were part of the kept solve's input, so they are told
        assert_eq!(told.held["road"], [window]);
        assert_eq!(told.long, BTreeSet::from(["long".to_owned()]));
    }

    #[test]
    fn a_place_a_line_has_left_since_it_was_found_is_not_told() {
        let road = Member::road(
            "road",
            along_x(0.0, 100.0, 3.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let members = [road];
        assert!(still_there(&members, "road", (50.0, 3.2)));
        assert!(!still_there(&members, "road", (50.0, 0.0)));
        assert!(!still_there(&members, "gone", (50.0, 3.0)));
    }

    #[test]
    fn a_hold_is_not_told_where_the_line_did_move() {
        let mut road = Member::road(
            "road",
            along_x(0.0, 400.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let other = Member::road(
            "other",
            along_x(0.0, 400.0, 5.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let drawn = vec![road.line.clone(), other.line.clone()];
        // the road lies as drawn up to 200 m and 3 m aside from there on
        road.line = vec![
            (0.0, 0.0),
            (100.0, 0.0),
            (200.0, 0.0),
            (210.0, -3.0),
            (400.0, -3.0),
        ];
        let members = [road, other];
        let held = Hold {
            from_m: 100.0,
            to_m: 300.0,
            cause: Cause::Water,
            by: "water area".to_owned(),
        };
        let blocked = BTreeMap::from([("road".to_owned(), vec![held])]);
        let run = Run {
            a: 0,
            b: 1,
            at: (150.0, 0.0),
            length_m: 200.0,
            from_m: 100.0,
            to_m: 300.0,
            gap_m: -1.0,
            short_m: 1.0,
            summed_m2: 200.0,
        };
        let flat = |_: Pt| 0.0;
        let parts = Explain {
            members: &members,
            drawn: &drawn,
            areas: &[],
            ground: &Ground(&flat),
            blocked: &blocked,
        }
        .parts(std::slice::from_ref(&run));
        let water: Vec<(f64, f64)> = parts
            .iter()
            .filter(|part| part.3 == Cause::Water)
            .map(|part| (part.1, part.2))
            .collect();
        assert_eq!(water.len(), 1, "{parts:?}");
        assert!(water[0].1 < 210.0, "{water:?}");
    }

    /// The causes of a run of a road drawn 5 m beside another one (at `y = 5`) that the step moved to `y`, with `limit`
    /// as the furthest it may move.
    fn causes_of_a_move(y: f64, limit: f64) -> Vec<Cause> {
        let road = Member {
            max_move_m: limit,
            ..Member::road(
                "road",
                along_x(0.0, 400.0, 0.0),
                [NO_NODE, NO_NODE],
                6.0,
                12.0,
            )
        };
        let other = Member {
            free: false,
            ..Member::road(
                "other",
                along_x(0.0, 400.0, 5.0),
                [NO_NODE, NO_NODE],
                6.0,
                12.0,
            )
        };
        let drawn = vec![road.line.clone(), other.line.clone()];
        let members = [
            Member {
                line: along_x(0.0, 400.0, y),
                ..road
            },
            other,
        ];
        let run = Run {
            a: 0,
            b: 1,
            at: (200.0, y),
            length_m: 40.0,
            from_m: 180.0,
            to_m: 220.0,
            gap_m: -1.0,
            short_m: 1.0,
            summed_m2: 40.0,
        };
        let flat = |_: Pt| 0.0;
        let mut causes: Vec<Cause> = Explain {
            members: &members,
            drawn: &drawn,
            areas: &[],
            ground: &Ground(&flat),
            blocked: &BTreeMap::new(),
        }
        .parts(std::slice::from_ref(&run))
        .iter()
        .map(|part| part.3)
        .collect();
        causes.dedup();
        causes
    }

    #[test]
    fn a_move_as_far_as_it_may_is_a_cause_only_away_from_the_partner() {
        assert_eq!(causes_of_a_move(-4.0, 4.0), [Cause::AtLimit]);
        assert_eq!(causes_of_a_move(4.0, 4.0), []);
    }

    #[test]
    fn a_move_as_long_as_a_detour_may_be_is_a_cause_only_away_from_the_partner() {
        assert_eq!(causes_of_a_move(-7.0, 20.0), [Cause::Detour]);
        assert_eq!(causes_of_a_move(7.0, 20.0), []);
    }

    /// The parts of a run from 100 to 160 m that a crossing hold explains: a road of 400 m at `y = 0` that leaves a held
    /// stretch at 100 m no faster than a bend of 12 m radius does, up to 3 m away from another road at `y = 5`.
    fn bend_parts(
        flat_m: f64,
        road_holds: Vec<Hold>,
        arm: Option<Member>,
    ) -> Vec<(f64, f64, String)> {
        // the first `flat_m` metres stay; the bend begins there
        let line = (0..=300)
            .map(|x| {
                let d = (f64::from(x) - flat_m).max(0.0);
                (100.0 + f64::from(x), -(d * d / 24.0).min(3.0))
            })
            .collect();
        bend_parts_of(line, road_holds, arm)
    }

    /// The crossing parts of the run of [`bend_parts`] for a road that the step made into `line`.
    fn bend_parts_of(
        line: Vec<Pt>,
        road_holds: Vec<Hold>,
        arm: Option<Member>,
    ) -> Vec<(f64, f64, String)> {
        let road = Member {
            holds: road_holds,
            ..Member::road("road", along_x(100.0, 400.0, 0.0), [7, NO_NODE], 6.0, 12.0)
        };
        let other = Member {
            free: false,
            ..Member::road(
                "other",
                along_x(100.0, 400.0, 5.0),
                [NO_NODE, NO_NODE],
                6.0,
                12.0,
            )
        };
        let mut drawn = vec![road.line.clone(), other.line.clone()];
        let mut members = vec![Member { line, ..road }, other];
        if let Some(arm) = arm {
            drawn.push(arm.line.clone());
            members.push(arm);
        }
        let run = Run {
            a: 0,
            b: 1,
            at: (130.0, 0.0),
            length_m: 60.0,
            from_m: 0.0,
            to_m: 60.0,
            gap_m: -1.0,
            short_m: 1.0,
            summed_m2: 60.0,
        };
        let flat = |_: Pt| 0.0;
        Explain {
            members: &members,
            drawn: &drawn,
            areas: &[],
            ground: &Ground(&flat),
            blocked: &BTreeMap::new(),
        }
        .parts(std::slice::from_ref(&run))
        .into_iter()
        .filter(|part| part.3 == Cause::Crossing)
        .map(|part| (part.1, part.2, part.4))
        .collect()
    }

    fn crossing_hold(from_m: f64, to_m: f64) -> Hold {
        Hold {
            from_m,
            to_m,
            cause: Cause::Crossing,
            by: "bridge".to_owned(),
        }
    }

    #[test]
    fn a_hold_is_named_as_far_as_the_bend_beside_it_keeps_the_line() {
        // the road of this test starts at x = 100, so its metres are from there
        let parts = bend_parts(4.0, vec![crossing_hold(0.0, 4.0)], None);
        assert_eq!(parts.len(), 1, "{parts:?}");
        let (from, to, by) = &parts[0];
        // the line reaches its 3 m nine metres behind the hold: that far it is the hold's doing and no further
        assert!(*from < 7.0 && *to > 10.0 && *to < 20.0, "{parts:?}");
        assert_eq!(by, "bridge");
    }

    #[test]
    fn a_member_s_own_hold_is_named_on_the_line_it_was_drawn_on() {
        // the line is longer than drawn before the hold's place: a run's metres are not the drawn line's there
        let road = Member {
            holds: vec![crossing_hold(100.0, 120.0)],
            ..Member::road(
                "road",
                along_x(0.0, 400.0, 0.0),
                [NO_NODE, NO_NODE],
                6.0,
                12.0,
            )
        };
        let other = Member {
            free: false,
            ..Member::road(
                "other",
                along_x(0.0, 400.0, 5.0),
                [NO_NODE, NO_NODE],
                6.0,
                12.0,
            )
        };
        let drawn = vec![road.line.clone(), other.line.clone()];
        let line = vec![
            (0.0, 0.0),
            (20.0, 0.0),
            (40.0, -20.0),
            (60.0, 0.0),
            (400.0, 0.0),
        ];
        let members = [Member { line, ..road }, other];
        // the run is measured along the moved line, whose metres at the hold are 16.6 more than the drawn line's
        let run = Run {
            a: 0,
            b: 1,
            at: (110.0, 0.0),
            length_m: 20.0,
            from_m: 116.6,
            to_m: 136.6,
            gap_m: -1.0,
            short_m: 1.0,
            summed_m2: 20.0,
        };
        let flat = |_: Pt| 0.0;
        let parts = Explain {
            members: &members,
            drawn: &drawn,
            areas: &[],
            ground: &Ground(&flat),
            blocked: &BTreeMap::new(),
        }
        .parts(std::slice::from_ref(&run));
        assert!(
            parts
                .iter()
                .any(|part| part.3 == Cause::Crossing && part.2 - part.1 > 15.0),
            "{parts:?}"
        );
    }

    /// The sampling moves a line at the edge of a hold only: inside a window a line that moved 1.1 m is not held.
    #[test]
    fn a_window_in_whose_middle_the_line_moved_holds_nothing_there() {
        let line: Vec<Pt> = along_x(100.0, 400.0, -1.1);
        assert_eq!(
            bend_parts_of(line, vec![crossing_hold(0.0, 200.0)], None),
            []
        );
        let line: Vec<Pt> = along_x(100.0, 400.0, -0.4);
        assert_ne!(
            bend_parts_of(line, vec![crossing_hold(0.0, 200.0)], None),
            []
        );
    }

    #[test]
    fn a_hold_whose_edge_the_sampling_moved_still_holds_beside_it() {
        // the solve holds samples 4 m apart: at the edge of a hold the line has moved by up to 4^2 / 2R
        let parts = bend_parts_from(0.7);
        assert!(parts.iter().any(|part| part.1 > 8.0), "{parts:?}");
        // more than the sampling explains: the hold holds nothing beside it
        let parts = bend_parts_from(2.0);
        assert!(parts.iter().all(|part| part.1 < 4.0), "{parts:?}");
    }

    /// The parts a hold of 0 to 4 m explains on a road that has moved `edge` metres at the hold's end.
    fn bend_parts_from(edge: f64) -> Vec<(f64, f64, String)> {
        bend_parts_of(
            (0..=300)
                .map(|x| {
                    let d = (f64::from(x) - 4.0).max(0.0);
                    let at_edge = edge * (f64::from(x) / 4.0).min(1.0);
                    (100.0 + f64::from(x), -(at_edge + d * d / 24.0).min(3.0))
                })
                .collect(),
            vec![crossing_hold(0.0, 4.0)],
            None,
        )
    }

    /// A road whose end at the node has moved 0.7 m, what the sampling explains at the edge of a hold and nowhere else: the
    /// arm's hold at the node holds nothing on it.
    #[test]
    fn an_end_that_moved_is_not_held_by_an_arm_of_its_node() {
        let arm = || Member {
            holds: vec![crossing_hold(0.0, 100.0)],
            ..Member::road("arm", along_x(0.0, 100.0, 0.0), [NO_NODE, 7], 6.0, 12.0)
        };
        let line = |end: f64| -> Vec<Pt> {
            (0..=300)
                .map(|x| {
                    let d = f64::from(x);
                    (100.0 + d, -(end + d * d / 24.0).min(3.0))
                })
                .collect()
        };
        assert_ne!(bend_parts_of(line(0.0), Vec::new(), Some(arm())), []);
        assert_eq!(bend_parts_of(line(0.7), Vec::new(), Some(arm())), []);
    }

    #[test]
    fn a_hold_of_an_arm_is_named_behind_the_node_it_holds() {
        let arm = Member {
            holds: vec![crossing_hold(0.0, 100.0)],
            ..Member::road("arm", along_x(0.0, 100.0, 0.0), [NO_NODE, 7], 6.0, 12.0)
        };
        let parts = bend_parts(0.0, Vec::new(), Some(arm));
        assert_eq!(parts.len(), 1, "{parts:?}");
        assert!(parts[0].1 > 5.0 && parts[0].1 < 20.0, "{parts:?}");
        assert_eq!(bend_parts(0.0, Vec::new(), None), []);
    }

    /// A stream reach of the flow network along `line`.
    fn reach_along(id: &str, line: &[Pt], nodes: [i64; 2]) -> Member {
        Member {
            reach: true,
            ..Member::water(
                id,
                line.to_vec(),
                nodes,
                naves_core::corridor::Channel::of(WaterClass::Stream, None),
                WaterClass::Stream,
            )
        }
    }

    #[test]
    fn reaches_that_can_move_into_each_other_are_one_group() {
        let along = reach_along("a", &[(0.0, 0.0), (1000.0, 0.0)], [1, 2]);
        // beside it over the whole length; with only the other's vertex near its middle; and across it, no vertex near
        for line in [
            [(0.0, 8.0), (1000.0, 8.0)],
            [(500.0, 8.0), (500.0, 300.0)],
            [(500.0, -300.0), (500.0, 300.0)],
        ] {
            let other = reach_along("b", &line, [3, 4]);
            assert_eq!(
                groups_of(&[along.clone(), other.clone()]),
                [vec![0, 1]],
                "{line:?}"
            );
            assert_eq!(groups_of(&[other, along.clone()]), [vec![0, 1]], "{line:?}");
        }
        let far = reach_along("b", &[(500.0, 80.0), (500.0, 300.0)], [3, 4]);
        assert_eq!(groups_of(&[along, far]), Vec::<Vec<usize>>::new());
    }

    /// The groups of many reaches are the ones a look at every pair of them gives.
    #[test]
    fn the_groups_of_many_reaches_leave_no_pair_out() {
        let reaches: Vec<Member> = (0..80_i32)
            .map(|k| {
                let (x, y) = (f64::from(k * 97 % 700), f64::from(k * 61 % 600));
                let line = [(x, y), (x + 40.0, y + f64::from(k % 7) * 9.0)];
                reach_along(&k.to_string(), &line, [NO_NODE, NO_NODE])
            })
            .collect();
        let mut parent: Vec<usize> = (0..reaches.len()).collect();
        for (i, a) in reaches.iter().enumerate() {
            for (j, b) in reaches.iter().enumerate().skip(i + 1) {
                let near = a.half_m + a.max_move_m + b.half_m + b.max_move_m;
                if lines_within(&a.line, &b.line, near) {
                    join(&mut parent, i, j);
                }
            }
        }
        let mut every: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..reaches.len() {
            every.entry(root(&parent, i)).or_default().push(i);
        }
        let every: Vec<Vec<usize>> = every.into_values().filter(|g| g.len() > 1).collect();
        assert!(every.len() > 3, "{every:?}");
        assert_eq!(groups_of(&reaches), every);
    }

    /// What was measured is used again as long as the lines are the same, and never for other lines.
    #[test]
    fn the_measures_of_a_group_are_kept_while_its_lines_are() {
        let road = |y: f64| {
            let line = along_x(0.0, 200.0, y);
            Member::road(&y.to_string(), line, [NO_NODE, NO_NODE], 6.0, 12.0)
        };
        let kept = Measured::default();
        let mut members = [road(0.0), road(4.0)];
        let first = kept.of(&members);
        assert_ne!(first.conflicts(&members, None), []);
        // a hold changes no line
        members[0].free = false;
        assert!(Arc::ptr_eq(&first, &kept.of(&members)));
        members[1] = road(60.0);
        let moved = kept.of(&members);
        assert!(!Arc::ptr_eq(&first, &moved));
        assert_eq!(moved.conflicts(&members, None), []);
        assert_eq!(moved.neighbours(&members), neighbours(&members));
    }

    #[test]
    fn a_culvert_is_in_the_group_of_what_crosses_it() {
        let mut culvert = reach_along("culvert", &[(0.0, 0.0), (100.0, 0.0)], [1, 2]);
        culvert.culvert = true;
        culvert.free = false;
        let road = Member::road(
            "road",
            vec![(50.0, -40.0), (50.0, 40.0)],
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        assert_eq!(groups_of(&[road, culvert]), [vec![0, 1]]);
    }

    #[test]
    fn a_road_is_bounded_by_what_is_short_near_each_place() {
        let road = Member::road(
            "road",
            along_x(0.0, 400.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let held_road = Member {
            free: false,
            ..road.clone()
        };
        let members = [road, held_road];
        let places = vec![vec![place(20.0, 30.0, 5.6)], Vec::new()];
        let mut held = members.to_vec();
        bound_moves(&mut held, &members, &places);
        assert!((held[0].limit_at(25.0) - (5.6 + MOVE_SLACK_M)).abs() < 1e-9);
        assert!((held[0].limit_at(300.0) - MOVE_SLACK_M).abs() < 1e-9);
        assert!(
            held[1].limits.is_empty(),
            "a held road has no move to bound"
        );
    }

    #[test]
    fn a_solve_after_another_keeps_what_the_guard_held() {
        let members = hairpin_beside_a_river();
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(&[], EVERYWHERE, &log);
        let solved = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        let (_, held) = guard.state_of(&solved.lines).unwrap();
        assert!(
            held[1].whole || !held[1].windows.is_empty(),
            "the knot was held: {held:?}"
        );
        let again = held_again(&members, &held);
        assert_eq!(again[1].free, !held[1].whole);
        assert!(held[1].windows.iter().all(|w| again[1].holds.contains(w)));
        // and the log of the solve before goes with the next one
        let mut before = GuardLog::default();
        before.long.insert("road".to_owned());
        guard.inherit(&solved.lines, &(before, Vec::new()));
        guard.commit(&solved);
        assert!(log.lock().unwrap().long.contains("road"));
    }

    #[test]
    fn what_the_guard_held_is_carried_through_every_round() {
        let road = Member::road(
            "road",
            along_x(0.0, 100.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let window = Hold {
            from_m: 10.0,
            to_m: 34.0,
            cause: Cause::Water,
            by: "water area".to_owned(),
        };
        let mut log = GuardLog::default();
        log.held.insert("road".to_owned(), vec![window.clone()]);
        let mut carry = Carry {
            before: Some((
                log,
                vec![Held {
                    whole: false,
                    windows: vec![window.clone()],
                }],
            )),
        };
        let told = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard {
            reaches: true,
            ..Guard::new(&[], EVERYWHERE, &told)
        };
        for round in 0..3 {
            carry
                .solve(&guard, std::slice::from_ref(&road), None)
                .unwrap();
            let (log, held) = carry.before.as_ref().unwrap();
            assert_eq!(
                held[0].windows,
                std::slice::from_ref(&window),
                "round {round}"
            );
            assert_eq!(
                log.held["road"],
                std::slice::from_ref(&window),
                "round {round}"
            );
        }
    }

    #[test]
    fn the_rounds_of_a_solve_with_reaches_start_with_what_it_held() {
        let members = hairpin_beside_a_river();
        let log = std::sync::Mutex::new(GuardLog::default());
        let plain = Guard::new(&[], EVERYWHERE, &log);
        let guard = Guard {
            reaches: true,
            ..Guard::new(&[], EVERYWHERE, &log)
        };
        let first = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        let mut carry = Carry::after(Some(&guard), &first);
        let (_, held) = carry.before.clone().unwrap();
        assert!(held[1].whole || !held[1].windows.is_empty(), "{held:?}");
        let again = carry.solve(&guard, &members, None).unwrap();
        assert_eq!(folds(&members, &again.lines), Vec::new());
        assert!(carry.before.is_some());
        // without reaches the rounds start from nothing
        solve_dry(&members, &plain, None, Params::FIRST).unwrap();
        assert!(Carry::after(Some(&plain), &first).before.is_none());
    }

    #[test]
    fn a_stream_held_from_another_is_told_as_that_and_not_as_a_water_area() {
        // a road that does not move pushes stream `a` up; `b` runs 6.5 m beyond it
        let stream = |id: &str, y: f64, nodes| Member {
            reach: true,
            ..Member::water(
                id,
                along_x(0.0, 200.0, y),
                nodes,
                naves_core::corridor::Channel::of(WaterClass::Stream, None),
                WaterClass::Stream,
            )
        };
        let road = Member {
            free: false,
            ..Member::road(
                "road",
                along_x(0.0, 200.0, 0.0),
                [NO_NODE, NO_NODE],
                6.0,
                12.0,
            )
        };
        let members = vec![road, stream("a", 3.0, [1, 2]), stream("b", 9.5, [3, 4])];
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard {
            reaches: true,
            ..Guard::new(&[], EVERYWHERE, &log)
        };
        let solved = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        guard.commit(&solved);
        let told = log.lock().unwrap().clone();
        let holds = told.held.get("a").unwrap_or_else(|| panic!("{told:?}"));
        assert!(
            holds
                .iter()
                .all(|hold| hold.cause == Cause::OtherWater && hold.by == "b"),
            "{holds:?}"
        );
    }

    #[test]
    fn what_the_guard_held_is_told_with_its_cause() {
        let members = hairpin_beside_a_river();
        let log = std::sync::Mutex::new(GuardLog::default());
        let guard = Guard::new(&[], EVERYWHERE, &log);
        let solved = solve_dry(&members, &guard, None, Params::FIRST).unwrap();
        guard.commit(&solved);
        let told = log.lock().unwrap().held.clone();
        assert!(
            told["road"].iter().all(|hold| hold.cause == Cause::Knot),
            "{told:?}"
        );
    }

    #[test]
    fn a_cause_is_found_at_every_run_it_covers_and_over_its_part() {
        // two streams of runs along one road: what holds it between 100 and 200 m explains that part of each run over it
        let road = Member::road(
            "road",
            along_x(0.0, 400.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let other = Member::road(
            "other",
            along_x(0.0, 400.0, 5.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let members = [road, other];
        let drawn: Vec<Vec<Pt>> = members.iter().map(|m| m.line.clone()).collect();
        let held = Hold {
            from_m: 100.0,
            to_m: 200.0,
            cause: Cause::Water,
            by: "water area".to_owned(),
        };
        let blocked = BTreeMap::from([("road".to_owned(), vec![held])]);
        let run = |from_m: f64, to_m: f64| Run {
            a: 0,
            b: 1,
            at: (from_m, 0.0),
            length_m: to_m - from_m,
            from_m,
            to_m,
            gap_m: -1.0,
            short_m: 1.0,
            summed_m2: to_m - from_m,
        };
        let flat = |_: Pt| 0.0;
        let parts = Explain {
            members: &members,
            drawn: &drawn,
            areas: &[],
            ground: &Ground(&flat),
            blocked: &blocked,
        }
        .parts(&[run(60.0, 140.0), run(180.0, 260.0), run(300.0, 360.0)]);
        let water: Vec<(usize, f64, f64)> = parts
            .iter()
            .filter(|part| part.3 == Cause::Water)
            .map(|part| (part.0, part.1, part.2))
            .collect();
        assert_eq!(water.len(), 2, "{parts:?}");
        assert!(
            (water[0].1 - 100.0).abs() <= 2.0 && (water[0].2 - 140.0).abs() < 1e-9,
            "{water:?}"
        );
        assert!(
            (water[1].1 - 180.0).abs() < 1e-9 && (water[1].2 - 200.0).abs() <= 2.0,
            "{water:?}"
        );
    }

    #[test]
    fn a_water_area_is_named_where_it_leaves_no_room_to_give_way() {
        let road = Member::road(
            "road",
            along_x(0.0, 400.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let other = Member::road(
            "other",
            along_x(0.0, 400.0, 6.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let members = [road, other];
        let drawn: Vec<Vec<Pt>> = members.iter().map(|m| m.line.clone()).collect();
        let area = |outline: &[Pt]| Obstacle {
            id: "lake".to_owned(),
            outline: outline.to_vec(),
            margin_m: 0.0,
        };
        let run = Run {
            a: 0,
            b: 1,
            at: (200.0, 0.0),
            length_m: 40.0,
            from_m: 180.0,
            to_m: 220.0,
            gap_m: -1.0,
            short_m: 1.0,
            summed_m2: 40.0,
        };
        let flat = |_: Pt| 0.0;
        let named = |outline: &[Pt]| {
            let areas = [area(outline)];
            Explain {
                members: &members,
                drawn: &drawn,
                areas: &areas,
                ground: &Ground(&flat),
                blocked: &BTreeMap::new(),
            }
            .parts(std::slice::from_ref(&run))
            .iter()
            .any(|part| part.3 == Cause::WaterArea && part.4 == "lake")
        };
        let box_of = |y0: f64, y1: f64| {
            [
                (100.0, y0),
                (300.0, y0),
                (300.0, y1),
                (100.0, y1),
                (100.0, y0),
            ]
        };
        // a pond between the two lines leaves each its room on the other side
        assert!(!named(&box_of(2.5, 3.5)));
        // on the far side of a line it does not
        assert!(named(&box_of(-20.0, -4.0)));
        // a road inside the area has nowhere to go, and one the area wraps round has none either, though the nearest
        // shore is on the other line's side
        assert!(named(&box_of(-20.0, 20.0)));
        assert!(named(&[
            (100.0, 3.0),
            (300.0, 3.0),
            (300.0, 20.0),
            (310.0, 20.0),
            (310.0, -20.0),
            (100.0, -20.0),
            (100.0, -4.5),
            (300.0, -4.5),
            (300.0, -5.0),
            (90.0, -5.0),
            (90.0, 30.0),
            (100.0, 30.0),
            (100.0, 3.0),
        ]));
    }

    #[test]
    fn water_that_ends_at_a_moved_node_ends_there() {
        let stream = Member::water(
            "stream",
            along_x(0.0, 100.0, 0.0),
            [1, 2],
            naves_core::corridor::Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        );
        let moved = BTreeMap::from([("stream".to_owned(), along_x(0.0, 100.0, 3.0))]);
        let nodes = BTreeMap::from([(1, (1.0, 4.0)), (9, (50.0, 50.0))]);
        let (lines, ends) = water_moves(&[stream], &moved, &nodes);
        assert_eq!(
            lines,
            [("stream".to_owned(), vec![(1.0, 4.0), (100.0, 3.0)])]
        );
        assert_eq!(ends, [(1, (1.0, 4.0))]);
    }

    #[test]
    fn a_road_moved_as_far_as_it_may_is_at_its_limit() {
        let road = Member::road(
            "road",
            along_x(0.0, 100.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let most = road.max_move_m;
        let members = [
            road.clone(),
            Member {
                id: "other".to_owned(),
                ..road
            },
        ];
        let moved = |sideways_m: f64| Moved {
            kind: Kind::Road,
            id: "road".to_owned(),
            furthest_m: sideways_m,
            sideways_m,
            length_m: 100.0,
        };
        let left = [Run {
            a: 0,
            b: 1,
            at: (50.0, 0.0),
            length_m: 10.0,
            from_m: 45.0,
            to_m: 55.0,
            gap_m: -1.0,
            short_m: 1.0,
            summed_m2: 10.0,
        }];
        let mut refused = Vec::new();
        at_limit(&mut refused, &members, &[moved(most - 1.0)], &left);
        assert_eq!(refused, []);
        at_limit(&mut refused, &members, &[moved(most)], &left);
        assert_eq!(refused, [(0, Cause::AtLimit, "road".to_owned())]);
    }

    #[test]
    fn a_crossing_of_water_holds_the_road_and_the_water() {
        let network = FlowNetwork {
            reaches: vec![Reach {
                id: "60#0".to_owned(),
                class: WaterClass::Stream,
                points: along_x(0.0, 100.0, 0.0),
                channel: naves_core::corridor::Channel::of(WaterClass::Stream, None),
                nodes: [10, 11],
                in_area: false,
                downstream: None,
                steps: Vec::new(),
                culverts: Vec::new(),
                cut: false,
            }],
            lakes: Vec::new(),
            confluences: Vec::new(),
        };
        let mut members = vec![
            Member::water(
                "60#0",
                along_x(0.0, 100.0, 0.0),
                [10, 11],
                naves_core::corridor::Channel::of(WaterClass::Stream, None),
                WaterClass::Stream,
            ),
            Member::road(
                "road",
                vec![(50.0, -50.0), (50.0, 50.0)],
                [NO_NODE, NO_NODE],
                6.0,
                12.0,
            ),
        ];
        water_holds(&mut members, &network);
        for member in &members {
            assert!(
                member
                    .holds
                    .iter()
                    .any(|h| h.cause == Cause::Crossing && h.from_m < 50.0 && h.to_m > 50.0),
                "{}: {:?}",
                member.id,
                member.holds
            );
        }
    }

    #[test]
    fn a_detour_where_nothing_is_short_is_refused() {
        // road 90238829 of the Berchtesgaden map was moved 20 m over 136 m for a shortfall of 5.6 m over a few metres: a detour.
        // The road is 400 m long, the shortfall sits at 20 to 30 m, the move takes the road 20 m away from its drawn line over
        // the stretch from 150 to 290 m, further than the reach of the shortfall
        let road = Member::road(
            "road",
            along_x(0.0, 400.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let places = vec![vec![place(20.0, 30.0, 5.6)]];
        let detour = vec![
            (0.0, 0.0),
            (100.0, 0.0),
            (150.0, 20.0),
            (290.0, 20.0),
            (340.0, 0.0),
            (400.0, 0.0),
        ];
        let held = vec![road.clone()];
        assert_eq!(
            long_moves(&held, &solution_of(vec![detour]), &places),
            vec![0]
        );
        // the move that removes the shortfall, with its slack, is fine
        let local = vec![
            (0.0, 0.0),
            (10.0, 0.0),
            (25.0, 5.6 + MOVE_SLACK_M),
            (40.0, 0.0),
            (400.0, 0.0),
        ];
        assert_eq!(
            long_moves(&held, &solution_of(vec![local]), &places),
            Vec::<usize>::new()
        );
        // a road that is held was moved for nothing
        let mut fixed = held.clone();
        fixed[0].free = false;
        assert_eq!(
            long_moves(
                &fixed,
                &solution_of(vec![along_x(0.0, 400.0, 20.0)]),
                &places
            ),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn a_road_short_over_its_whole_length_may_move_all_of_it() {
        let road = Member::road(
            "road",
            along_x(0.0, 300.0, 0.0),
            [NO_NODE, NO_NODE],
            6.0,
            12.0,
        );
        let places = vec![vec![place(0.0, 300.0, 12.0)]];
        assert_eq!(
            long_moves(
                std::slice::from_ref(&road),
                &solution_of(vec![along_x(0.0, 300.0, 12.0)]),
                &places
            ),
            Vec::<usize>::new()
        );
        assert_eq!(
            long_moves(
                &[road],
                &solution_of(vec![along_x(0.0, 300.0, 16.0)]),
                &places
            ),
            vec![0]
        );
    }

    #[test]
    fn an_arm_carried_by_its_junction_is_not_refused() {
        // two roads meet at node 7; the first is short of room by 8 m near it, the arm has no shortfall of its own and is
        // carried 8 m with the node. An arm moved 8 m with nothing short anywhere near the node is refused
        let trunk = Member::road("trunk", along_x(0.0, 200.0, 0.0), [1, 7], 6.0, 12.0);
        let arm = Member::road("arm", vec![(200.0, 0.0), (200.0, 100.0)], [7, 2], 6.0, 12.0);
        let places = vec![vec![place(150.0, 200.0, 8.0)], Vec::new()];
        let held = vec![trunk, arm];
        let carried = vec![along_x(0.0, 200.0, 0.0), vec![(200.0, 8.0), (200.0, 100.0)]];
        assert_eq!(
            long_moves(&held, &solution_of(carried.clone()), &places),
            Vec::<usize>::new()
        );
        // the same move with no shortfall at the node: the arm is long
        let nothing = vec![Vec::new(), Vec::new()];
        assert_eq!(long_moves(&held, &solution_of(carried), &nothing), vec![1]);
    }

    #[test]
    fn a_road_moved_for_a_railway_stays_out_of_a_water_area() {
        // a road with a railway 2 m beside it: the road gives way, away from the railway, and a lake on the other side of it
        // is where it must not go (plan Task 16, part B3a)
        let built = graph(vec![stretch(
            "road:1-2",
            vec![(0.0, 0.0), (400.0, 0.0)],
            (1, 2),
            false,
            false,
        )]);
        let rails = Rails {
            stretches: vec![found_track(
                "rail:3-4",
                Family::Rail,
                vec![(0.0, -2.0), (400.0, -2.0)],
                (3, 4),
                false,
                false,
            )],
            ..no_rails()
        };
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let lake = Obstacle {
            id: "water-area-0".to_owned(),
            outline: vec![
                (-50.0, 9.0),
                (450.0, 9.0),
                (450.0, 300.0),
                (-50.0, 300.0),
                (-50.0, 9.0),
            ],
            margin_m: 0.0,
        };
        let road_after = |areas: &[Obstacle]| {
            let (out, _, report, _) = run(
                &built,
                &rails,
                &[],
                &catalog,
                &flat_base(65),
                &Holds { areas, ..unheld() },
                &|_| 1,
                &plain_spec(),
            );
            let furthest = out
                .stretches
                .iter()
                .flat_map(|stretch| stretch.points.iter().map(|p| p.1))
                .fold(f64::MIN, f64::max);
            (furthest, report.moved.len())
        };
        let (without, moved) = road_after(&[]);
        assert!(moved > 0, "nothing moved");
        assert!(
            without > 9.0,
            "the road has no reason to enter the lake: y = {without}"
        );
        let (with, _) = road_after(std::slice::from_ref(&lake));
        assert!(
            with < 9.0,
            "the road is at y = {with} in the lake (it went to {without} without)"
        );
    }

    #[test]
    fn a_bridge_the_step_names_holds_no_approach_but_the_height_solves_keep_it() {
        // the step is told which bridges are trackbeds (`trackbed_bridges`, read from the fitted stretches: the build's own test
        // is `corridor_trackbed::an_abandoned_bridge_leads_nothing_up_to_it_in_the_step`); the height solves keep every approach
        let built = graph(vec![stretch(
            "road:10-11",
            vec![(0.0, 0.0), (100.0, 0.0)],
            (10, 11),
            false,
            false,
        )]);
        let rails = Rails {
            stretches: vec![found_track(
                "rail:20-10",
                Family::Rail,
                vec![(0.0, 0.0), (0.0, 40.0)],
                (10, 20),
                true,
                false,
            )],
            ..no_rails()
        };
        let none = BTreeSet::new();
        let named: BTreeSet<String> = ["rail:20-10".to_owned()].into();
        assert!(
            HoldSources::for_step(&built, &rails, &none)
                .approaches
                .contains_key("road:10-11")
        );
        assert!(
            !HoldSources::for_step(&built, &rails, &named)
                .approaches
                .contains_key("road:10-11")
        );
        assert!(
            HoldSources::of(&built, &rails)
                .approaches
                .contains_key("road:10-11")
        );
    }

    #[test]
    fn a_crossing_hold_names_the_other_line() {
        // a road and a railway cross at grade at (50, 0), sharing no node: each holds the other where it crosses
        let built = graph(vec![stretch(
            "road:10-11",
            vec![(0.0, 0.0), (100.0, 0.0)],
            (10, 11),
            false,
            false,
        )]);
        let rails = Rails {
            stretches: vec![found_track(
                "rail:20-21",
                Family::Rail,
                vec![(50.0, -50.0), (50.0, 50.0)],
                (20, 21),
                false,
                false,
            )],
            ..no_rails()
        };
        let sources = HoldSources::of(&built, &rails);
        let line = vec![(0.0, 0.0), (100.0, 0.0)];
        let road = Member::road("road:10-11", line.clone(), [10, 11], 6.0, 100.0);
        let found = holds_of(&road, built.stretches.first(), &sources, &unheld());
        let crossing = hold_with(&found, Cause::Crossing);
        assert_eq!(crossing.by, "rail:20-21");
        assert_eq!(
            (crossing.from_m, crossing.to_m),
            (
                PLAN_CROSSING_END_M.mul_add(-1.0, 50.0),
                PLAN_CROSSING_END_M + 50.0
            )
        );
        // and the railway's hold names the road
        let rail = Member::rail(
            "rail:20-21",
            vec![(50.0, -50.0), (50.0, 50.0)],
            [20, 21],
            3.0,
            100.0,
        );
        let found = holds_of(&rail, rails.stretches.first(), &sources, &unheld());
        assert_eq!(hold_with(&found, Cause::Crossing).by, "road:10-11");
    }

    #[test]
    fn a_tunnel_holds_the_arm_that_leads_up_to_it_as_a_tunnel() {
        // a tunnel from (0, 0) to (100, 0) and 40 m of road that goes on from its far end
        let built = graph(vec![
            stretch(
                "road:1-2",
                vec![(0.0, 0.0), (100.0, 0.0)],
                (1, 2),
                false,
                true,
            ),
            stretch(
                "road:2-3",
                vec![(100.0, 0.0), (100.0, 40.0)],
                (2, 3),
                false,
                false,
            ),
        ]);
        let sources = HoldSources::of(&built, &no_rails());
        let arm = Member::road(
            "road:2-3",
            vec![(100.0, 0.0), (100.0, 40.0)],
            [2, 3],
            6.0,
            100.0,
        );
        let found = holds_of(&arm, built.stretches.get(1), &sources, &unheld());
        let approach = hold_with(&found, Cause::Tunnel);
        assert_eq!((approach.from_m, approach.to_m), (0.0, PLAN_BRIDGE_HOLD_M));
        assert_eq!(approach.by, "road:1-2");
    }

    #[test]
    fn an_approach_goes_on_past_a_node_that_leaves_it_no_room() {
        // a bridge from (0, 0) to (100, 0), a stub of 10 m that goes on from its far end and 40 m beyond that
        let built = graph(vec![
            stretch(
                "road:1-2",
                vec![(0.0, 0.0), (100.0, 0.0)],
                (1, 2),
                true,
                false,
            ),
            stretch(
                "road:2-3",
                vec![(100.0, 0.0), (100.0, 10.0)],
                (2, 3),
                false,
                false,
            ),
            stretch(
                "road:3-4",
                vec![(100.0, 10.0), (100.0, 50.0)],
                (3, 4),
                false,
                false,
            ),
        ]);
        let sources = HoldSources::of(&built, &no_rails());
        let stub = Member::road(
            "road:2-3",
            vec![(100.0, 0.0), (100.0, 10.0)],
            [2, 3],
            6.0,
            100.0,
        );
        let found = holds_of(&stub, built.stretches.get(1), &sources, &unheld());
        let approach = hold_with(&found, Cause::Bridge);
        assert_eq!((approach.from_m, approach.to_m), (0.0, 10.0));
        // the 15 m the stub had no room for are held on the stretch it leads to
        let next = Member::road(
            "road:3-4",
            vec![(100.0, 10.0), (100.0, 50.0)],
            [3, 4],
            6.0,
            100.0,
        );
        let found = holds_of(&next, built.stretches.get(2), &sources, &unheld());
        let approach = hold_with(&found, Cause::Bridge);
        assert_eq!((approach.from_m, approach.to_m), (0.0, 15.0));
        assert_eq!(approach.by, "road:1-2");
    }

    #[test]
    fn a_stub_shorter_than_its_taper_goes_with_the_road_as_a_whole() {
        // a track (way 53 of the fixture) that ends under the road beside it: 6 m of stub, and the road it ends under moves
        // 12 m away. The shift cannot fall off inside 6 m of line without turning the stub round, so the whole stub goes
        // with the road: it keeps the direction it is drawn in, and its end stays on the moved road (R4)
        let stub = Member::road(
            "stub",
            vec![(0.0, 0.0), (0.0, 6.0)],
            [7, NO_NODE],
            6.0,
            100.0,
        );
        let road = Member::road("road", vec![(-50.0, 6.0), (50.0, 6.0)], [1, 2], 6.0, 100.0);
        let drawn = vec![stub.line.clone(), road.line.clone()];
        let moved = BTreeMap::from([("road".to_owned(), vec![(-50.0, 18.0), (50.0, 18.0)])]);
        let out = follow_moved_ends(&[stub.clone(), road], &drawn, &moved, &BTreeMap::new());
        let (index, line) = out.first().expect("the stub follows the road");
        assert_eq!(*index, 0);
        // the whole line is the drawn one, 12 m along: the same length, the same direction
        assert_eq!(line.len(), 2, "{line:?}");
        let (first, last) = (line.first().copied(), line.last().copied());
        let (drawn_first, drawn_last) = (stub.line.first().copied(), stub.line.last().copied());
        let (Some(first), Some(last), Some(drawn_first), Some(drawn_last)) =
            (first, last, drawn_first, drawn_last)
        else {
            panic!("the stub has two points");
        };
        assert!(
            (last.0 - first.0 - (drawn_last.0 - drawn_first.0)).abs() <= 1e-9
                && (last.1 - first.1 - (drawn_last.1 - drawn_first.1)).abs() <= 1e-9,
            "the stub changed direction: {first:?} to {last:?}"
        );
        // and its end is on the moved road, which its cap is cut under
        assert!(
            naves_core::railclear::distance_to(last, &moved["road"]).is_some_and(|d| d <= 1e-9),
            "the end stands at {last:?}, off the moved road"
        );
    }

    /// A held road beside a single track of one stretch, `a`, that runs the road's whole 600 m. The track is the one that has to
    /// move, and nothing joins it to another stretch: the move cannot be refused for a join that stays behind.
    fn track_beside_a_held_road() -> (RoadGraph, Rails) {
        let mut road = stretch(
            "road:10-11",
            vec![(3.0, 0.0), (3.0, 600.0)],
            (10, 11),
            false,
            false,
        );
        road.family = Family::Grav;
        road.held = true;
        let rails = Rails {
            stretches: vec![found_track(
                "a:1-2",
                Family::Rail,
                vec![(0.0, 0.0), (0.0, 600.0)],
                (1, 2),
                false,
                false,
            )],
            ..no_rails()
        };
        (graph(vec![road]), rails)
    }

    #[test]
    fn a_rail_move_that_breaks_the_track_is_not_used() {
        // the moved line of the track (an S away from the road, the ends free) is a line the synthetic track set cannot follow:
        // the fit of it leaves the stretch out, so the move is refused (R53) and the plain fit stands. The stretch is the only
        // one of its line, so what breaks is the fit of the moved line itself
        let (built, rails) = track_beside_a_held_road();
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let (_, out_rails, report, carry) = run(
            &built,
            &rails,
            &[],
            &catalog,
            &flat_base(64),
            &unheld(),
            &|_| 1,
            &plain_spec(),
        );
        let plain = fit_rails(
            &rails.stretches,
            &catalog,
            &plain_spec(),
            &[],
            &mut WidenCache::new(),
        );
        let fit = carry.rail_fit.expect("the step fitted the track");
        assert_eq!(fit.lines, plain.lines, "the track is not the plain fit's");
        assert_eq!(fit.stretches, plain.stretches);
        assert!(
            carry
                .refused
                .iter()
                .any(|(_, cause, id)| *cause == Cause::RailFitBreaks && id == "a:1-2"),
            "{:?}",
            carry.refused
        );
        assert!(
            report.moved.iter().all(|moved| moved.kind != Kind::Rail),
            "{:?}",
            report.moved
        );
        assert_eq!(out_rails.stretches, plain.stretches);
    }

    /// The step over a track along x = 0 and a road 3 m beside it, with a water network of no water: the road as it came in,
    /// as it went out, and the railways. `drawn` is the line of OpenStreetMap of the track, where that is another.
    fn road_beside_a_track(drawn: Option<Vec<Pt>>) -> (Vec<Pt>, Vec<Pt>, Rails) {
        let line = vec![(3.0, 0.0), (3.0, 600.0)];
        let built = graph(vec![stretch(
            "road:10-11",
            line.clone(),
            (10, 11),
            false,
            false,
        )]);
        let mut rails = track_beside_a_held_road().1;
        if let Some(drawn) = drawn {
            rails.osm_lines.insert("a:1-2".to_owned(), drawn);
        }
        let network = FlowNetwork {
            reaches: Vec::new(),
            lakes: Vec::new(),
            confluences: Vec::new(),
        };
        let (moved, out_rails, _, _) = run(
            &built,
            &rails,
            &[],
            &naves_core::catalog::testing::synthetic_catalog(),
            &flat_base(64),
            &Holds {
                network: Some(&network),
                ..unheld()
            },
            &|_| 1,
            &plain_spec(),
        );
        let road = moved.stretches.first().expect("the road").points.clone();
        (line, road, out_rails)
    }

    #[test]
    fn a_road_the_step_moves_keeps_its_drawn_line_for_the_level_crossings() {
        let (line, road, rails) = road_beside_a_track(None);
        assert!(
            road.iter().any(|p| (p.0 - 3.0).abs() > 1.0),
            "the road does not move: {road:?}"
        );
        assert_eq!(rails.drawn_roads.get("road:10-11"), Some(&line));
    }

    #[test]
    fn the_step_takes_no_road_across_the_track_of_the_map() {
        // OpenStreetMap draws the middle of the track 3 m beyond the road, where the widening took it to the other side:
        // the road, which has to give way to the widened track by more than that, would go across the line of the map twice
        let drawn = vec![(15.0, 0.0), (6.0, 150.0), (6.0, 450.0), (15.0, 600.0)];
        let (line, free, _) = road_beside_a_track(None);
        let before = lines_cross_at(&line, &drawn).len();
        assert_ne!(
            lines_cross_at(&free, &drawn).len(),
            before,
            "a road that is not watched keeps its side: the case shows nothing"
        );
        let (_, road, _) = road_beside_a_track(Some(drawn.clone()));
        assert_eq!(lines_cross_at(&road, &drawn).len(), before, "{road:?}");
    }

    #[test]
    fn a_move_the_retry_keeps_is_not_reported_as_refused() {
        // the first attempt breaks the track of "a", the retry moves it and breaks nothing: the move is used, so it is not
        // one that was not used. A move the retry does not keep stays refused
        let solution = Solution {
            lines: Vec::new(),
            nodes: BTreeMap::new(),
            moved_m: Vec::new(),
            left: Vec::new(),
            solved: true,
            unknowns: 0,
        };
        let mut calls: Vec<Params> = Vec::new();
        let (kept, log) = settle(&mut |params| {
            calls.push(params);
            if params == Params::SECOND {
                Attempt::Broken(
                    vec![
                        (0, Cause::RailFitBreaks, "a".to_owned()),
                        (1, Cause::RailFitBreaks, "b".to_owned()),
                    ],
                    vec!["a".to_owned(), "b".to_owned()],
                    1.0,
                )
            } else {
                Attempt::Kept(
                    RailFit::default(),
                    solution.clone(),
                    BTreeSet::from(["a".to_owned()]),
                    Vec::new(),
                    0.0,
                )
            }
        });
        assert_eq!(calls, vec![Params::SECOND, Params::RETRY]);
        let (_, _, refused) = kept.expect("the retry kept the move");
        assert_eq!(refused, vec![(1, Cause::RailFitBreaks, "b".to_owned())]);
        // the log says what each attempt came to
        assert_eq!(
            log,
            vec![
                Pass2Attempt {
                    params: "second",
                    result: Pass2Result::Broken(vec!["a".to_owned(), "b".to_owned()], 1.0)
                },
                Pass2Attempt {
                    params: "retry",
                    result: Pass2Result::Kept(0.0)
                },
            ]
        );
        // and when no attempt is kept, every refusal stands
        let (none, log) = settle(&mut |params| {
            Attempt::Broken(
                vec![(
                    0,
                    Cause::RailFitBreaks,
                    format!("a{}", params.rail_radius_factor),
                )],
                Vec::new(),
                2.0,
            )
        });
        assert_eq!(none.expect_err("nothing is kept").len(), 2);
        assert_eq!(log.len(), 2);
    }

    #[test]
    fn a_member_moved_in_both_passes_is_listed_once_from_its_drawn_line() {
        // a road moved 1 m by the first pass and 3 m more by the second (4 m from where it is drawn): one entry, measured from
        // the drawn line and not from the line the first pass left
        let drawn_line = vec![(0.0, 0.0), (0.0, 20.0)];
        let mut members = vec![Member::road("road", drawn_line.clone(), [1, 2], 6.0, 100.0)];
        let drawn = vec![drawn_line];
        let solution = |x: f64, moved_m: f64| Solution {
            lines: vec![vec![(x, 0.0), (x, 20.0)]],
            nodes: BTreeMap::new(),
            moved_m: vec![moved_m],
            left: Vec::new(),
            solved: true,
            unknowns: 0,
        };
        let (mut moved_lines, mut moved, mut nodes) =
            (BTreeMap::new(), Vec::new(), BTreeMap::new());
        for solved in [solution(1.0, 1.0), solution(4.0, 3.0)] {
            apply(
                &[0],
                &solved,
                &mut members,
                &drawn,
                Record {
                    moved_lines: &mut moved_lines,
                    moved: &mut moved,
                    nodes: &mut nodes,
                },
            );
        }
        assert_eq!(moved.len(), 1, "{moved:?}");
        let entry = moved.first().expect("one entry");
        assert!((entry.furthest_m - 4.0).abs() < 0.05, "{entry:?}");
        assert!((entry.length_m - 20.0).abs() < STEP_M + 1e-9, "{entry:?}");
        assert_eq!(
            moved_lines.get("road"),
            Some(&vec![(4.0, 0.0), (4.0, 20.0)])
        );
    }

    #[test]
    fn the_road_lines_of_a_refit_are_the_moved_ones() {
        let mut tunnel = stretch("tunnel", vec![(0.0, 0.0), (0.0, 9.0)], (3, 4), false, true);
        tunnel.tunnel = true;
        let built = graph(vec![
            stretch("a", vec![(0.0, 0.0), (10.0, 0.0)], (1, 2), false, false),
            stretch("b", vec![(0.0, 5.0), (10.0, 5.0)], (5, 6), false, false),
            tunnel,
        ]);
        let moved = BTreeMap::from([("a".to_owned(), vec![(0.0, 3.0), (10.0, 3.0)])]);
        assert_eq!(
            road_lines_of(&built, &moved),
            vec![vec![(0.0, 3.0), (10.0, 3.0)], vec![(0.0, 5.0), (10.0, 5.0)]]
        );
    }

    #[test]
    fn a_short_road_between_two_junctions_is_not_shifted_as_a_whole() {
        // the same 6 m link as the stub above, but its far end is a node a third road ends at too: shifting the whole link
        // would tear it off that junction, so it stays where it is drawn and the run it lies in stays reported
        let link = Member::road("link", vec![(0.0, 0.0), (0.0, 6.0)], [8, 7], 6.0, 100.0);
        let arm = Member::road("arm", vec![(0.0, -40.0), (0.0, 0.0)], [8, 9], 6.0, 100.0);
        let road = Member::road("road", vec![(-50.0, 6.0), (50.0, 6.0)], [1, 2], 6.0, 100.0);
        let drawn = vec![link.line.clone(), arm.line.clone(), road.line.clone()];
        let moved = BTreeMap::from([("road".to_owned(), vec![(-50.0, 18.0), (50.0, 18.0)])]);
        let out = follow_moved_ends(&[link, arm, road], &drawn, &moved, &BTreeMap::new());
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn a_platform_is_the_cause_only_on_the_side_that_needs_the_room() {
        // a platform widens the left side of the track over its middle 40 m: a run with a member on the left there is the
        // platform's, one with a member on the right is not
        let mut track = Member::rail("track", vec![(0.0, 0.0), (0.0, 100.0)], [1, 2], 5.0, 100.0);
        track.extras.push(Extra {
            from_m: 30.0,
            to_m: 70.0,
            side: Side::Left,
            half_m: 10.0,
        });
        let left = Member::road("left", vec![(-5.0, 0.0), (-5.0, 100.0)], [3, 4], 6.0, 100.0);
        let right = Member::road("right", vec![(5.0, 0.0), (5.0, 100.0)], [5, 6], 6.0, 100.0);
        let members = vec![track, left, right];
        let run = |b: usize| Run {
            a: 0,
            b,
            at: (0.0, 50.0),
            length_m: 10.0,
            from_m: 45.0,
            to_m: 55.0,
            gap_m: 1.0,
            short_m: 1.0,
            summed_m2: 10.0,
        };
        let after = vec![run(1), run(2)];
        let found = refused_runs(&[], &members, &after);
        assert_eq!(found, vec![(0, Cause::Platform, "track".to_owned())]);
    }

    #[test]
    fn a_refit_that_breaks_the_track_is_not_taken() {
        // a track that fits, and the same stretch drawn with a right-angle corner that no piece can turn: the fit of the
        // second line leaves the stretch out, so the first fit stands; the other way round the better fit is taken
        let catalog = naves_core::catalog::testing::synthetic_catalog();
        let closure = |_: Family| 0.02;
        let good = Rails {
            stretches: vec![found_track(
                "a:1-2",
                Family::Rail,
                vec![(0.0, 0.0), (0.0, 300.0)],
                (1, 2),
                false,
                false,
            )],
            ..no_rails()
        };
        let mut bad = good.clone();
        bad.stretches[0].points = vec![(0.0, 0.0), (0.0, 150.0), (150.0, 150.0)];
        let fit_good = fit_rails(
            &good.stretches,
            &catalog,
            &plain_spec(),
            &[],
            &mut WidenCache::new(),
        );
        let fit_bad = fit_rails(
            &bad.stretches,
            &catalog,
            &plain_spec(),
            &[],
            &mut WidenCache::new(),
        );
        let kept = accept_refit(fit_good.clone(), fit_bad.clone(), &good.stretches, &closure);
        assert_eq!(kept, fit_good, "the broken refit was taken");
        let taken = accept_refit(fit_bad, fit_good.clone(), &good.stretches, &closure);
        assert_eq!(taken, fit_good);
    }

    #[test]
    fn the_outcome_of_a_group_names_what_the_second_pass_came_to() {
        let group =
            |skipped: Option<Pass2Skip>, attempts: Vec<(&'static str, Pass2Result)>| Pass2Group {
                rails: vec!["a".to_owned()],
                members: 2,
                short_m2: Some(50.0),
                skipped,
                subs: vec![Pass2Sub {
                    rails: vec!["a".to_owned()],
                    members: 2,
                    unknowns: 10,
                    before_m2: 50.0,
                    attempts: attempts
                        .into_iter()
                        .map(|(params, result)| Pass2Attempt { params, result })
                        .collect(),
                }],
            };
        let broken = Pass2Result::Broken(vec!["a".to_owned()], 3.0);
        assert_eq!(
            group(Some(Pass2Skip::Enough), Vec::new()).outcome(),
            Pass2Outcome::Skipped
        );
        assert_eq!(
            group(None, vec![("second", Pass2Result::Kept(1.0))]).outcome(),
            Pass2Outcome::Kept
        );
        assert_eq!(
            group(
                None,
                vec![
                    ("second", broken.clone()),
                    ("retry", Pass2Result::Kept(1.0))
                ]
            )
            .outcome(),
            Pass2Outcome::RetryKept
        );
        assert_eq!(
            group(
                None,
                vec![("second", broken), ("retry", Pass2Result::NoGain(60.0))]
            )
            .outcome(),
            Pass2Outcome::RefusedBreak
        );
        assert_eq!(
            group(
                None,
                vec![
                    ("second", Pass2Result::NoGain(60.0)),
                    ("retry", Pass2Result::SolveFailed)
                ]
            )
            .outcome(),
            Pass2Outcome::RefusedNoGain
        );
        assert_eq!(
            group(None, vec![("second", Pass2Result::NoMove)]).outcome(),
            Pass2Outcome::Failed
        );
    }

    #[test]
    fn a_solve_that_failed_is_tried_again_at_the_retry() {
        // a program the solver gives up on (the iteration limit of a large group) is no railway that stays where it is: the
        // retry, with its gentler rows, is still made
        let solution = Solution {
            lines: Vec::new(),
            nodes: BTreeMap::new(),
            moved_m: Vec::new(),
            left: Vec::new(),
            solved: true,
            unknowns: 0,
        };
        let (kept, log) = settle(&mut |params| {
            if params == Params::SECOND {
                Attempt::Failed
            } else {
                Attempt::Kept(
                    RailFit::default(),
                    solution.clone(),
                    BTreeSet::new(),
                    Vec::new(),
                    0.0,
                )
            }
        });
        assert!(kept.is_ok());
        assert_eq!(
            log.first().map(|a| &a.result),
            Some(&Pass2Result::SolveFailed)
        );
        assert_eq!(log.len(), 2);
    }

    #[test]
    fn only_the_chain_that_broke_the_track_is_held() {
        // two railways in one group, each of two stretches joined at a plain node, and a road: the break of one stretch holds
        // its chain and nothing else
        let rail = |id: &str, nodes: [i64; 2]| {
            Member::rail(id, vec![(0.0, 0.0), (0.0, 10.0)], nodes, 5.0, 100.0)
        };
        let lines = vec![
            rail("a1", [1, 2]),
            rail("a2", [2, 3]),
            rail("b1", [11, 12]),
            rail("b2", [12, 13]),
            Member::road("road", vec![(5.0, 0.0), (5.0, 10.0)], [21, 22], 6.0, 100.0),
        ];
        let plain = BTreeSet::from([2, 12]);
        let chains = rail_chains(&lines, &plain);
        let broken = BTreeSet::from(["b2".to_owned()]);
        assert_eq!(chains_of(&lines, &chains, &broken), BTreeSet::from([2, 3]));
        let broken = BTreeSet::from(["road".to_owned()]);
        assert!(chains_of(&lines, &chains, &broken).is_empty());
    }

    #[test]
    fn a_road_moved_by_the_first_pass_has_only_the_rest_of_its_limit_left_for_the_second() {
        // drawn along y = 10, the first pass left it at y = 25: of its 20 m, 5 m are left (task 16 B3d, I3)
        let mut road = Member::road(
            "road",
            vec![(0.0, 25.0), (200.0, 25.0)],
            [10, 11],
            6.0,
            100.0,
        );
        road.max_move_m = 20.0;
        let drawn = vec![(0.0, 10.0), (200.0, 10.0)];
        assert!(
            (left_to_move(&road, &drawn) - 5.0).abs() < 1e-6,
            "{}",
            left_to_move(&road, &drawn)
        );
        // moved further than its limit already: nothing is left, not a negative move
        let far = Member {
            line: vec![(0.0, 40.0), (200.0, 40.0)],
            ..road.clone()
        };
        assert!(left_to_move(&far, &drawn).abs() < 1e-9);
        // a road the first pass did not move has its whole limit
        assert!((left_to_move(&road, &road.line) - 20.0).abs() < 1e-6);
    }

    /// A rail `rail` (nodes 1 and 2) of 60 m along y = 0 with the roads of the sub-group tests.
    fn sub_group_lines(roads: &[(&str, Vec<Pt>, [i64; 2])]) -> Vec<Member> {
        let mut lines = vec![Member::rail(
            "rail",
            vec![(0.0, 0.0), (60.0, 0.0)],
            [1, 2],
            5.0,
            100.0,
        )];
        for (id, line, nodes) in roads {
            lines.push(Member::road(id, line.clone(), *nodes, 6.0, 100.0));
        }
        lines
    }

    fn sub_groups_of(lines: &[Member]) -> Vec<BTreeSet<usize>> {
        let plain = BTreeSet::new();
        let pairs = naves_core::corridor::neighbours(lines);
        let whole = whole_rails(lines, &plain, &pairs);
        let chains = rail_chains(lines, &plain);
        sub_groups(lines, &whole, &chains, &pairs)
    }

    #[test]
    fn a_far_road_joined_through_a_chain_of_roads_is_no_unknown_of_the_second_pass() {
        let lines = sub_group_lines(&[
            // beside the rail
            ("next", vec![(0.0, 6.0), (200.0, 6.0)], [10, 11]),
            // shares a node with the road beside it
            ("joined", vec![(200.0, 6.0), (200.0, 300.0)], [11, 12]),
            // shares a node only with that one
            ("far", vec![(200.0, 300.0), (400.0, 300.0)], [12, 13]),
            // shares nothing
            ("alone", vec![(1000.0, 1000.0), (1100.0, 1000.0)], [20, 21]),
        ]);
        assert_eq!(sub_groups_of(&lines), vec![BTreeSet::from([0, 1, 2])]);
    }

    /// A move given back for a crossing at `at`, between the members `a` and `b`, by the second pass.
    fn reverted(at: Pt) -> Reverted {
        Reverted {
            pass: RevertedIn::Second,
            at,
            members: ("a".to_owned(), "b".to_owned()),
        }
    }

    #[test]
    fn a_sub_group_that_kept_a_move_gave_nothing_back() {
        // the retry is kept, so the move is one the step used: the crossing of the first attempt is no move given back and the
        // build is not told of one (I1)
        let attempts = vec![
            Pass2Attempt {
                params: "second",
                result: Pass2Result::Crossing(reverted((1.0, 2.0))),
            },
            Pass2Attempt {
                params: "retry",
                result: Pass2Result::Kept(1.0),
            },
        ];
        assert_eq!(reverted_by_sub(&attempts), None);
    }

    #[test]
    fn a_sub_group_whose_every_attempt_crossed_gave_its_move_back() {
        let gave_back = reverted((1.0, 2.0));
        let attempts = vec![
            Pass2Attempt {
                params: "second",
                result: Pass2Result::Crossing(gave_back.clone()),
            },
            Pass2Attempt {
                params: "retry",
                result: Pass2Result::NoGain(60.0),
            },
        ];
        assert_eq!(reverted_by_sub(&attempts), Some(gave_back));
    }

    #[test]
    fn a_crossing_keeps_the_moves_the_earlier_rounds_held() {
        // an attempt whose earlier round held a chain that broke the track and then finds a crossing: the chain stays a move
        // that was not used, as it would be for a break (M3)
        let held = (0_usize, Cause::RailFitBreaks, "a1".to_owned());
        let (settled, log) = settle(&mut |params| {
            if params == Params::SECOND {
                Attempt::Crossing(reverted((1.0, 2.0)), vec![held.clone()])
            } else {
                Attempt::NoGain(60.0)
            }
        });
        assert_eq!(settled.err(), Some(vec![held]));
        assert!(
            matches!(
                log.first().map(|attempt| &attempt.result),
                Some(Pass2Result::Crossing(_))
            ),
            "{log:?}"
        );
    }

    #[test]
    fn a_crossing_that_a_move_would_change_names_its_two_members() {
        // a road crosses the rail and is moved 200 m east: the crossing is gone, and what the step tells names the rail and
        // that road, the lesser id first, and the place it used to cross at (M5)
        let rail = || Member::rail("r", vec![(0.0, 0.0), (100.0, 0.0)], [1, 2], 5.0, 100.0);
        let road =
            |x: f64| Member::road("b-road", vec![(x, -20.0), (x, 20.0)], [10, 11], 6.0, 100.0);
        let lines = vec![rail(), road(50.0)];
        let after = vec![rail(), road(250.0)];
        let was = crossings(&lines);
        let change = changes(&was, &lines, &after)
            .into_iter()
            .next()
            .expect("a crossing is gone");
        let changed = change.reverted(&lines, RevertedIn::First);
        assert_eq!(changed.members, ("b-road".to_owned(), "r".to_owned()));
        assert_eq!(changed.pass, RevertedIn::First);
        assert!(
            (changed.at.0 - 50.0).abs() < 1e-9 && changed.at.1.abs() < 1e-9,
            "{changed:?}"
        );
    }

    #[test]
    fn rails_whose_neighbourhoods_meet_are_one_sub_group_and_the_others_are_apart_in_order() {
        let rail = |id: &str, y: f64, nodes: [i64; 2]| {
            Member::rail(id, vec![(0.0, y), (60.0, y)], nodes, 5.0, 100.0)
        };
        let road = |id: &str, y: f64, nodes: [i64; 2]| {
            Member::road(id, vec![(0.0, y), (60.0, y)], nodes, 6.0, 100.0)
        };
        // z (given first) and b share the road between them; "a" is far to the north with a road of its own
        let lines = vec![
            rail("z", 0.0, [1, 2]),
            road("between", 6.0, [10, 11]),
            rail("b", 12.0, [3, 4]),
            rail("a", 5000.0, [5, 6]),
            road("a-road", 5006.0, [12, 13]),
        ];
        assert_eq!(
            sub_groups_of(&lines),
            vec![BTreeSet::from([3, 4]), BTreeSet::from([0, 1, 2])]
        );
    }

    #[test]
    fn a_road_moved_across_the_track_of_the_map_changes_a_crossing() {
        // the widening swings the track 8 m north between x = 40 and 160, over a road 4 m north of the drawn track: two
        // crossings with the widened line, none with the map's. A move that takes the road south of the drawn track keeps
        // two crossings with the widened line and must still count as a change
        let drawn = vec![(0.0, 0.0), (200.0, 0.0)];
        let widened = vec![
            (0.0, 0.0),
            (40.0, 0.0),
            (60.0, 8.0),
            (140.0, 8.0),
            (160.0, 0.0),
            (200.0, 0.0),
        ];
        let mut rail = Member::rail("r", widened, [1, 2], 5.0, 100.0);
        rail.drawn = Some(drawn);
        let road = |line: Vec<Pt>| Member::road("road", line, [10, 11], 6.0, 100.0);
        let lines = vec![rail.clone(), road(vec![(0.0, 4.0), (200.0, 4.0)])];
        let after = vec![
            rail,
            road(vec![
                (0.0, 4.0),
                (80.0, 4.0),
                (90.0, -3.0),
                (110.0, -3.0),
                (120.0, 4.0),
                (200.0, 4.0),
            ]),
        ];
        let was = crossings(&lines);
        assert_eq!(crossings(&after), was, "the widened line sees no change");
        let change = changes(&was, &lines, &after)
            .into_iter()
            .next()
            .expect("the road crosses the drawn track");
        assert_eq!(
            change.reverted(&lines, RevertedIn::First).members,
            ("r".to_owned(), "road".to_owned())
        );
        assert!((0.0..1e-9).contains(&change.at.1.abs()), "{change:?}");
    }

    /// A group of a track, a road (`a`) and a road (`b`) beside it, a road `c` across the end of `a`'s line, and the solve a first
    /// pass would give: `a` leaning across `c`, `b` moved clear of the track.
    fn crossing_group() -> (Vec<Member>, Solution) {
        let rail = Member::rail("rail", vec![(0.0, 0.0), (200.0, 0.0)], [1, 2], 5.0, 100.0);
        let road =
            |id: &str, line: Vec<Pt>, nodes: [i64; 2]| Member::road(id, line, nodes, 6.0, 100.0);
        let lines = vec![
            rail,
            road("a", vec![(0.0, 3.0), (100.0, 3.0)], [10, 11]),
            road("b", vec![(0.0, -3.0), (100.0, -3.0)], [12, 13]),
            road("c", vec![(140.0, -30.0), (140.0, 30.0)], [14, 15]),
        ];
        let moved = vec![
            lines[0].line.clone(),
            vec![(0.0, 3.0), (180.0, 3.0)],
            vec![(0.0, -9.0), (100.0, -9.0)],
            lines[3].line.clone(),
        ];
        let solution = Solution {
            lines: moved,
            nodes: BTreeMap::new(),
            moved_m: vec![0.0, 80.0, 6.0, 0.0],
            left: Vec::new(),
            solved: true,
            unknowns: 0,
        };
        (lines, solution)
    }

    #[test]
    fn only_the_pair_whose_crossing_would_change_is_held_and_the_rest_still_moves() {
        let (lines, first) = crossing_group();
        let ground = |_: Pt| 0.0;
        let ground = Ground(&ground);
        let mut sites = Vec::new();
        let mut resolve = |held: &[Member]| solve(held, &[], Some(&ground), Params::FIRST).ok();
        let settled = hold_for_crossings(&lines, &first, CROSSING_ROUNDS, &mut resolve, &mut sites)
            .expect("the group is not given back");
        let kept = settled.solve.expect("the group is solved again");
        // a and c are held at the lines they came with; b, which has nothing to do with the crossing, still moves
        assert_eq!(kept.lines.get(1), lines.get(1).map(|member| &member.line));
        assert_eq!(kept.lines.get(3), lines.get(3).map(|member| &member.line));
        assert!(
            kept.moved_m.get(2).is_some_and(|moved| *moved > MOVE_M),
            "{:?}",
            kept.moved_m
        );
        let held: Vec<_> = sites
            .iter()
            .map(|site| (site.round, site.held, &site.members))
            .collect();
        assert_eq!(
            held,
            vec![(0, true, &("a".to_owned(), "c".to_owned()))],
            "{sites:?}"
        );
        // what was held is told as moves not used, with the crossing cause
        let told = settled
            .holds
            .refused(&[0, 1, 2, 3], &lines, &CrossingHolds::default());
        assert_eq!(
            told,
            vec![
                (1, Cause::Crossing, "a".to_owned()),
                (3, Cause::Crossing, "c".to_owned())
            ]
        );
    }

    #[test]
    fn a_long_road_whose_crossing_changes_is_held_only_around_the_site() {
        // a road of 400 m beside the track, leaning across a short road in the middle: the 20 m around the crossing stay where
        // the road was drawn and the rest of it still moves away from the track
        let rail = Member::rail("rail", vec![(0.0, 0.0), (400.0, 0.0)], [1, 2], 5.0, 100.0);
        let road =
            |id: &str, line: Vec<Pt>, nodes: [i64; 2]| Member::road(id, line, nodes, 6.0, 100.0);
        let lines = vec![
            rail,
            road("a", vec![(0.0, 3.0), (400.0, 3.0)], [10, 11]),
            road("c", vec![(200.0, 10.0), (200.0, 40.0)], [14, 15]),
        ];
        let first = Solution {
            lines: vec![
                lines[0].line.clone(),
                vec![(0.0, 3.0), (190.0, 3.0), (205.0, 25.0), (400.0, 3.0)],
                lines[2].line.clone(),
            ],
            nodes: BTreeMap::new(),
            moved_m: vec![0.0, 22.0, 0.0],
            left: Vec::new(),
            solved: true,
            unknowns: 0,
        };
        let ground = |_: Pt| 0.0;
        let ground = Ground(&ground);
        let mut sites = Vec::new();
        let mut resolve = |held: &[Member]| solve(held, &[], Some(&ground), Params::FIRST).ok();
        let kept = hold_for_crossings(&lines, &first, CROSSING_ROUNDS, &mut resolve, &mut sites)
            .expect("the group is not given back")
            .solve
            .expect("solved again");
        let line = kept.lines.get(1).expect("the road");
        let y_at = |x: f64| {
            line.iter()
                .min_by(|p, q| (p.0 - x).abs().total_cmp(&(q.0 - x).abs()))
                .map(|p| p.1)
                .expect("a point")
        };
        assert!((y_at(200.0) - 3.0).abs() < 1e-6, "{line:?}");
        assert!(
            (y_at(60.0) - 3.0).abs() > 0.5,
            "the rest of the road did not move: {line:?}"
        );
    }

    #[test]
    fn a_group_is_given_back_only_when_a_crossing_still_changes_after_the_last_round() {
        let (lines, first) = crossing_group();
        // a solve that keeps leaning a across c however much is held: a stand-in for a crossing no hold can mend
        let mut solves = 0;
        let leaning = first.clone();
        let mut resolve = |_: &[Member]| {
            solves += 1;
            Some(leaning.clone())
        };
        let mut sites = Vec::new();
        let given_back = hold_for_crossings(&lines, &first, 4, &mut resolve, &mut sites)
            .err()
            .expect("the crossing is still changed");
        assert_eq!(given_back.members, ("a".to_owned(), "c".to_owned()));
        assert_eq!(solves, 4);
        assert_eq!(sites.len(), 5);
        assert!(sites.iter().take(4).all(|site| site.held));
        assert!(sites.last().is_some_and(|site| !site.held));
    }

    #[test]
    fn a_solve_that_gave_up_gives_the_group_back() {
        let (lines, first) = crossing_group();
        let mut resolve = |_: &[Member]| {
            Some(Solution {
                solved: false,
                ..first.clone()
            })
        };
        let mut sites = Vec::new();
        let given_back =
            hold_for_crossings(&lines, &first, CROSSING_ROUNDS, &mut resolve, &mut sites)
                .err()
                .expect("the group is given back");
        assert_eq!(given_back.members, ("a".to_owned(), "c".to_owned()));
        assert_eq!(sites.len(), 1);
    }

    #[test]
    fn the_second_pass_gives_a_sub_group_back_after_the_last_crossing_round_and_records_the_site() {
        let (lines, first) = crossing_group();
        let was = crossings(&lines);
        let mut holds = CrossingHolds::default();
        let mut sites = Vec::new();
        let mut round = 0;
        for _ in 0..2 {
            let step = crossing_step(
                &was,
                &lines,
                &first,
                &mut holds,
                (&mut round, 2),
                &mut sites,
            );
            assert!(matches!(step, CrossingStep::Held));
        }
        let step = crossing_step(
            &was,
            &lines,
            &first,
            &mut holds,
            (&mut round, 2),
            &mut sites,
        );
        assert!(matches!(step, CrossingStep::GiveBack(_)));
        assert_eq!(sites.len(), 3);
        assert!(
            sites
                .last()
                .is_some_and(|site| !site.held && site.round == 2)
        );
    }

    #[test]
    fn freezing_stops_after_the_freeze_rounds_however_many_crossing_rounds_are_left() {
        let mut frozen = BTreeSet::new();
        let mut freezes = 0;
        for k in 0..FREEZE_ROUNDS {
            assert!(freeze_more(&mut frozen, BTreeSet::from([k]), &mut freezes));
        }
        assert!(!freeze_more(
            &mut frozen,
            BTreeSet::from([99]),
            &mut freezes
        ));
        assert_eq!(freezes, FREEZE_ROUNDS + 1);
    }

    /// A run of the two members `a` and `b` at `at`, `length_m` metres long.
    fn run_of(a: usize, b: usize, at: Pt, length_m: f64) -> Run {
        Run {
            a,
            b,
            at,
            length_m,
            from_m: 0.0,
            to_m: length_m,
            gap_m: -1.0,
            short_m: 2.5,
            summed_m2: 2.5 * length_m,
        }
    }

    /// A map no fixture leaves.
    const EVERYWHERE: (Pt, Pt) = ((-1e9, -1e9), (1e9, 1e9));

    /// A report of a railway (index 0) and a road (index 1) with the exceptions `exceptions`.
    fn report_with(exceptions: Vec<Exception>) -> CorridorReport {
        CorridorReport {
            ids: vec![
                (Kind::Rail, "100:1-2".to_owned()),
                (Kind::Road, "101:3-4".to_owned()),
            ],
            exceptions,
            ..CorridorReport::default()
        }
    }

    #[test]
    fn an_exception_is_matched_by_its_run_and_not_only_by_its_pair() {
        // one pair, two runs: the one inside the bridge at (100, 0) is explained, the one 300 m along is not
        let held = Exception {
            run: run_of(0, 1, (100.0, 0.0), 25.0),
            cause: Cause::Bridge,
            held_by: "bridge/1".to_owned(),
            from_at: (75.0, 0.0),
            to_at: (100.0, 0.0),
        };
        let report = report_with(vec![held]);
        // the run it explains
        assert!(
            report
                .explains("100:1-2", "101:3-4", (110.0, 0.0), 30.0)
                .is_some(),
            "the run inside the bridge is explained"
        );
        // the same pair, another run far along: no exception
        assert!(
            report
                .explains("100:1-2", "101:3-4", (400.0, 0.0), 60.0)
                .is_none(),
            "a run 300 m along has no cause"
        );
        // and the pair is matched in either order
        assert!(
            report
                .explains("101:3-4", "100:1-2", (100.0, 0.0), 25.0)
                .is_some()
        );
        // another pair is none
        assert!(
            report
                .explains("100:1-2", "102:5-6", (100.0, 0.0), 25.0)
                .is_none()
        );
    }

    #[test]
    fn the_nearest_exception_of_a_pair_is_the_one_that_explains_the_run() {
        // two runs of one pair, both with a cause: the clearance run takes the one at its own place
        let near = Exception {
            run: run_of(0, 1, (100.0, 0.0), 25.0),
            cause: Cause::Bridge,
            held_by: "bridge/1".to_owned(),
            from_at: (75.0, 0.0),
            to_at: (100.0, 0.0),
        };
        let far = Exception {
            run: run_of(0, 1, (400.0, 0.0), 60.0),
            cause: Cause::KeptByTag,
            held_by: "101:3-4".to_owned(),
            from_at: (400.0, 0.0),
            to_at: (460.0, 0.0),
        };
        let report = report_with(vec![near, far]);
        let at = |x: f64, length_m: f64| report.explains("100:1-2", "101:3-4", (x, 0.0), length_m);
        assert_eq!(at(104.0, 25.0).map(|e| e.cause), Some(Cause::Bridge));
        assert_eq!(at(404.0, 60.0).map(|e| e.cause), Some(Cause::KeptByTag));
        // and one that lies between them belongs to neither
        assert!(at(250.0, 40.0).is_none(), "no cause at 250 m");
    }

    #[test]
    fn a_move_without_a_cut_leaves_the_crossings_where_the_nodes_are() {
        // two roads meet at node 5; the step moves node 5 and one road's line: the crossing is where the node now is,
        // with the same two stretches
        let mut graph = RoadGraph {
            stretches: vec![
                stretch("1:4-5", vec![(0.0, 0.0), (50.0, 0.0)], (4, 5), false, false),
                stretch(
                    "2:5-6",
                    vec![(50.0, 0.0), (100.0, 0.0)],
                    (5, 6),
                    false,
                    false,
                ),
            ],
            crossings: Vec::new(),
        };
        graph.crossings = naves_core::roadnet::crossings_of(&graph.stretches);
        let moved_lines = BTreeMap::from([(
            "1:4-5".to_string(),
            vec![(0.0, 0.0), (25.0, 4.0), (50.0, 6.0)],
        )]);
        let nodes = BTreeMap::from([(5, (50.0, 6.0))]);
        move_graph(&mut graph, &moved_lines, &nodes);
        assert_eq!(
            graph.crossings,
            naves_core::roadnet::crossings_of(&graph.stretches)
        );
        let crossing = graph.crossings.iter().find(|c| c.node == 5);
        assert_eq!(crossing.map(|c| c.point), Some((50.0, 6.0)));
        assert_eq!(crossing.map(|c| c.stretches.clone()), Some(vec![0, 1]));
    }
}
