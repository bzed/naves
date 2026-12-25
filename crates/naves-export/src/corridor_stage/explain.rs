// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Why the runs that are still short after the step are short, where water takes part: each cause is found at the places
//! of each run, not at its worst point and not for one run of a member only.

use std::collections::{BTreeMap, BTreeSet};

use naves_core::boxes::{Boxes, bounds_of};
use naves_core::corridor::{Cause, Ground, Hold, Kind, Member, Obstacle, Run, STEP_M, conflicts};
use naves_core::rail::{along_line, point_along};
use naves_core::railclear::distance_to;
use naves_core::roadnet::{NO_NODE, lines_cross_at};

use super::{
    GuardLog, MemberHold, NODE_REACH_M, Place, Pt, TAPER_M, allowed_move_m, along_nearest,
    facing_side, node_shortfalls, polyline_length, shortfall_places,
};

/// Whether the line of `member`, drawn as `drawn`, still lies as drawn at `along` metres of it. The solve holds samples
/// [`STEP_M`] apart, so at the edge of a hold (`at_edge`, [`near_edge`]) the line may bend away by what its tightest bend
/// allows over one step.
fn lies_as_drawn(member: &Member, drawn: &[Pt], along: f64, at_edge: bool) -> bool {
    let edge = if at_edge && member.min_radius_m > 0.0 {
        STEP_M * STEP_M / (2.0 * member.min_radius_m)
    } else {
        0.0
    };
    distance_to(point_along(drawn, along), &member.line).unwrap_or(0.0) <= BOUND_M + edge
}

/// Whether `along` lies within [`STEP_M`] of an end of the hold from `from_m` to `to_m` that is inside the line of `length`
/// metres: an end of the line is a node or a dead end, where the solve has a sample and nothing is in between.
fn near_edge((from_m, to_m): (f64, f64), along: f64, length: f64) -> bool {
    [from_m, to_m]
        .into_iter()
        .any(|edge| edge > 1e-6 && edge < length - 1e-6 && (along - edge).abs() <= STEP_M)
}

/// The holds the guard added to `members`, which `held` now are, by id: the windows, and the whole line of a member that no
/// longer moves, with the cause `whole_by` gives for it.
pub(super) fn held_causes(
    held: &[Member],
    members: &[Member],
    whole_by: &BTreeMap<usize, (Cause, String)>,
) -> BTreeMap<String, Vec<Hold>> {
    let mut out = BTreeMap::new();
    for (i, (after, before)) in held.iter().zip(members).enumerate() {
        let mut holds: Vec<Hold> = after
            .holds
            .iter()
            .skip(before.holds.len())
            .cloned()
            .collect();
        if before.free
            && !after.free
            && let Some((cause, by)) = whole_by.get(&i)
        {
            holds.push(whole(&after.line, *cause, by));
        }
        if !holds.is_empty() {
            out.insert(after.id.clone(), holds);
        }
    }
    out
}

fn whole(line: &[Pt], cause: Cause, by: &str) -> Hold {
    Hold {
        from_m: 0.0,
        to_m: polyline_length(line),
        cause,
        by: by.to_owned(),
    }
}

/// What the step held of each member, by id, along the line it was drawn on: what the guard held, what the crossing rule
/// held, and, over the whole line, the other moves the step did not use.
pub(super) fn blocked_of(
    guard_log: &std::sync::Mutex<GuardLog>,
    carried: &BTreeMap<String, MemberHold>,
    refused: &[(usize, Cause, String)],
    members: &[Member],
    drawn: &[Vec<Pt>],
) -> BTreeMap<String, Vec<Hold>> {
    let mut out = guard_log
        .lock()
        .map(|log| log.held.clone())
        .unwrap_or_default();
    let line_of: BTreeMap<&str, &Vec<Pt>> = members
        .iter()
        .zip(drawn)
        .map(|(member, line)| (member.id.as_str(), line))
        .collect();
    let stayed = |id: &str| {
        members
            .iter()
            .zip(drawn)
            .any(|(member, line)| member.id == id && member.line == *line)
    };
    for (id, hold) in carried {
        let holds = out.entry(id.clone()).or_default();
        holds.extend(hold.windows.iter().cloned());
        if hold.whole
            && stayed(id)
            && let Some(line) = line_of.get(id.as_str())
        {
            holds.push(whole(line, Cause::Crossing, "a crossing"));
        }
    }
    for (index, cause, id) in refused {
        // the crossing rule's holds are told where they are, above; one that moved and was kept is none
        if *cause == Cause::Crossing && (carried.contains_key(id) || !stayed(id)) {
            continue;
        }
        if let Some(line) = drawn.get(*index) {
            out.entry(id.clone())
                .or_default()
                .push(whole(line, *cause, id));
        }
    }
    out
}

/// The step between the places of a run that are looked at, in metres.
const LOOK_M: f64 = 4.0;

/// How near its bound a move counts as having reached it, in metres.
const BOUND_M: f64 = 0.5;

/// What the causes of the runs are found from.
pub(super) struct Explain<'a> {
    /// The members with the lines the step made.
    pub(super) members: &'a [Member],
    /// The lines they were drawn with.
    pub(super) drawn: &'a [Vec<Pt>],
    /// The water drawn as an area.
    pub(super) areas: &'a [Obstacle],
    /// The ground, as the step measures with it.
    pub(super) ground: &'a Ground<'a>,
    /// What the step held, by id ([`blocked_of`]).
    pub(super) blocked: &'a BTreeMap<String, Vec<Hold>>,
}

/// What is worked out once for all the places looked at.
struct Known {
    /// What a bound on a road's move is worked out from.
    places: Vec<Vec<Place>>,
    at_nodes: BTreeMap<i64, f64>,
    /// The ends at each node: the member, and whether the node is its last point.
    arms: BTreeMap<i64, Vec<(usize, bool)>>,
    /// The boxes of the areas, and the widest margin of one.
    areas: Boxes,
    margin_m: f64,
}

impl Explain<'_> {
    /// The causes of the runs of `after`, as [`naves_core::corridor::exceptions_with`] takes them. This is the cause path
    /// with water; without it the causes come from [`naves_core::corridor::exceptions`] in
    /// [`super::run`], which reads the members' holds itself.
    pub(super) fn parts(&self, after: &[Run]) -> Vec<(usize, f64, f64, Cause, String)> {
        let drawn: Vec<Member> = self
            .members
            .iter()
            .zip(self.drawn)
            .map(|(member, line)| Member {
                line: line.clone(),
                ..member.clone()
            })
            .collect();
        let places = shortfall_places(&drawn, &conflicts(&drawn, &[], Some(self.ground)));
        let mut arms: BTreeMap<i64, Vec<(usize, bool)>> = BTreeMap::new();
        for (i, member) in self.members.iter().enumerate() {
            for (node, last) in member.nodes.into_iter().zip([false, true]) {
                if node != NO_NODE {
                    arms.entry(node).or_default().push((i, last));
                }
            }
        }
        let known = Known {
            at_nodes: node_shortfalls(&drawn, &places),
            places,
            arms,
            areas: Boxes::of(self.areas.iter().map(|a| a.outline.as_slice())),
            margin_m: self.areas.iter().map(|a| a.margin_m).fold(0.0, f64::max),
        };
        let mut out = Vec::new();
        for (index, run) in after.iter().enumerate() {
            let Some(along) = self.members.get(run.a) else {
                continue;
            };
            let (lo, hi) = (run.from_m.min(run.to_m), run.from_m.max(run.to_m));
            let steps = ((hi - lo) / LOOK_M).ceil().max(1.0);
            // the parts found so far that may still grow, by what covers them
            let mut open: BTreeMap<(Cause, String), (f64, f64)> = BTreeMap::new();
            let mut t = 0.0;
            while t <= steps {
                let s = lo + (hi - lo) * t / steps;
                t += 1.0;
                let at = point_along(&along.line, s);
                let mut found = BTreeSet::new();
                for (own, other) in [(run.a, run.b), (run.b, run.a)] {
                    self.causes_at(own, other, at, run.short_m, &known, &mut found);
                }
                // the guard's hold at a lake is the lake's doing: the lake is named, not the hold
                if found.iter().any(|(cause, _)| *cause == Cause::WaterArea) {
                    found.retain(|(cause, _)| *cause != Cause::Water);
                }
                let step = (hi - lo) / steps / 2.0;
                let (from, to) = ((s - step).max(lo), (s + step).min(hi));
                for cause in found {
                    match open.get_mut(&cause) {
                        Some(part) if part.1 >= from - 1e-6 => part.1 = to,
                        Some(part) => {
                            out.push((index, part.0, part.1, cause.0, cause.1.clone()));
                            *part = (from, to);
                        }
                        None => {
                            open.insert(cause, (from, to));
                        }
                    }
                }
            }
            out.extend(
                open.into_iter()
                    .map(|((cause, by), (from, to))| (index, from, to, cause, by)),
            );
        }
        out
    }

    /// Adds the holds that keep the member `own`, moved `moved` metres at `t` along its drawn line, from moving further
    /// there: a line leaves a place that stays no faster than its tightest bend, `d^2 / 2R` at `d` metres from it (the
    /// solve's own bound). Such a place is a hold of the member, and an end whose node did not move because another arm of
    /// the node is held there.
    fn bound_by_bend(
        &self,
        own: usize,
        arms: &BTreeMap<i64, Vec<(usize, bool)>>,
        t: f64,
        moved: f64,
        found: &mut BTreeSet<(Cause, String)>,
    ) {
        let (Some(member), Some(drawn)) = (self.members.get(own), self.drawn.get(own)) else {
            return;
        };
        if !(member.min_radius_m > 0.0 && member.min_radius_m.is_finite()) {
            return;
        }
        let length = polyline_length(drawn);
        // a node is a sample of the solve; only the end of a hold between two samples lets the line bend
        let stays = |along: f64, hold: (f64, f64)| {
            lies_as_drawn(member, drawn, along, near_edge(hold, along, length))
        };
        // each place that stays: where it is along the line, from and to, and what holds it
        let mut stay: Vec<(f64, f64, Cause, &str)> = self
            .holds_of(member)
            // a hold of the whole line keeps every metre, which the direct causes tell
            .filter(|h| h.to_m - h.from_m < length - 1.0)
            .map(|h| (h.from_m, h.to_m, h.cause, h.by.as_str()))
            .collect();
        for (end, node) in member.nodes.iter().enumerate() {
            let at = if end == 0 { 0.0 } else { length };
            // whether the end itself stays is asked below, with the holds of the arms: an end of the line is no edge of a hold
            if *node == NO_NODE {
                continue;
            }
            for &(other, last) in arms.get(node).into_iter().flatten() {
                let Some((arm, line)) = self.members.get(other).zip(self.drawn.get(other)) else {
                    continue;
                };
                if arm.id == member.id || arm.kind != member.kind {
                    continue;
                }
                let there = if last { polyline_length(line) } else { 0.0 };
                stay.extend(
                    self.holds_of(arm)
                        .filter(|h| {
                            h.from_m <= there + NODE_REACH_M && there - NODE_REACH_M <= h.to_m
                        })
                        .map(|h| (at, at, h.cause, h.by.as_str())),
                );
            }
        }
        for (from, to, cause, by) in stay {
            let near = t.clamp(from, to);
            let d = (t - near).abs();
            // inside the hold the direct cause tells it; a hold the line has moved in keeps nothing
            if d > 0.0
                && stays(near, (from, to))
                && moved >= d * d / (2.0 * member.min_radius_m) - BOUND_M
            {
                found.insert((cause, by.to_owned()));
            }
        }
    }

    /// The holds of `member`: its own, and the ones the step added.
    fn holds_of<'b>(&'b self, member: &'b Member) -> impl Iterator<Item = &'b Hold> {
        member
            .holds
            .iter()
            .chain(self.blocked.get(&member.id).into_iter().flatten())
    }

    /// Adds what holds the member `own` at the place of its line nearest `at`, where it is `short` of `other`.
    fn causes_at(
        &self,
        own: usize,
        other: usize,
        at: Pt,
        short: f64,
        known: &Known,
        found: &mut BTreeSet<(Cause, String)>,
    ) {
        let (Some(member), Some(drawn)) = (self.members.get(own), self.drawn.get(own)) else {
            return;
        };
        let here = point_along(&member.line, along_line(&member.line, at));
        let Some(t) = along_nearest(drawn, here) else {
            return;
        };
        // a hold is the cause only where the line lies as drawn: one of a solve before a later pass moved it holds nothing.
        // The member's own holds are named here too: the lines a run is measured on are the moved ones, whose metres are
        // not the drawn line's that a hold is told in
        let length = polyline_length(drawn);
        for hold in self.holds_of(member) {
            if hold.from_m <= t
                && t <= hold.to_m
                && lies_as_drawn(
                    member,
                    drawn,
                    t,
                    near_edge((hold.from_m, hold.to_m), t, length),
                )
            {
                found.insert((hold.cause, hold.by.clone()));
            }
        }
        // only a move away from the partner is one that a bound of the move cut short
        let was = point_along(drawn, t);
        let towards = self.drawn.get(other).is_some_and(|partner| {
            along_nearest(partner, was)
                .map(|at| point_along(partner, at))
                .is_some_and(|p| {
                    (here.0 - was.0) * (was.0 - p.0) + (here.1 - was.1) * (was.1 - p.1) <= 0.0
                })
        });
        let moved = if towards {
            0.0
        } else {
            distance_to(was, &member.line).unwrap_or(0.0)
        };
        if member.free && matches!(member.kind, Kind::Road | Kind::Water) {
            if moved >= member.max_move_m - BOUND_M && moved > 0.0 {
                found.insert((Cause::AtLimit, member.id.clone()));
            } else if member.kind == Kind::Road
                && let Some(places) = known.places.get(own)
                && moved > BOUND_M
                && near_a_place(t, places)
                && moved
                    >= allowed_move_m(member, polyline_length(drawn), t, places, &known.at_nodes)
                        - BOUND_M
            {
                found.insert((Cause::Detour, member.id.clone()));
            }
        }
        if member.free {
            self.bound_by_bend(own, &known.arms, t, moved, found);
        }
        if member.kind == Kind::Water {
            return;
        }
        let Some(partner) = self.members.get(other) else {
            return;
        };
        let reach = member.half_m + member.margin_m + short + 1.0;
        for k in known.areas.near(bounds_of(&[here], reach + known.margin_m)) {
            let Some(area) = self.areas.get(k) else {
                continue;
            };
            let reach = member.half_m + member.margin_m + area.margin_m + short + 1.0;
            let b = bounds_of(&area.outline, 0.0);
            if here.0 < b.0 - reach
                || here.0 > b.2 + reach
                || here.1 < b.1 - reach
                || here.1 > b.3 + reach
            {
                continue;
            }
            if no_way_from(member, here, &partner.line, &area.outline, reach) {
                found.insert((Cause::WaterArea, area.id.clone()));
            }
        }
    }
}

/// Whether the area of `outline` leaves `member` no way to give way at `here` to the line of `partner`: it stands in the
/// area, or the area lies within `reach` of it on the side away from the partner, or all round it.
fn no_way_from(member: &Member, here: Pt, partner: &[Pt], outline: &[Pt], reach: f64) -> bool {
    // inside: a ray from the place crosses the outline an odd number of times
    let out = (here.0 + FAR_M, here.1);
    if lines_cross_at(&[here, out], outline).len() % 2 == 1 {
        return true;
    }
    if let Some(from) = along_nearest(partner, here).map(|t| point_along(partner, t)) {
        let gap = (here.0 - from.0).hypot(here.1 - from.1);
        if gap > 0.0 {
            let away = (
                here.0 + (here.0 - from.0) / gap * reach,
                here.1 + (here.1 - from.1) / gap * reach,
            );
            if !lines_cross_at(&[here, away], outline).is_empty() {
                return true;
            }
        }
    }
    if distance_to(here, outline).is_none_or(|d| d > reach) {
        return false;
    }
    // near it, such as at a corner: unless it lies on the partner's own side
    let area_side = facing_side(&member.line, outline, here);
    area_side.is_none() || area_side != facing_side(&member.line, partner, here)
}

/// Further than any map is wide, in metres.
const FAR_M: f64 = 1.0e7;

/// Whether anything is short within [`TAPER_M`] of `along`.
fn near_a_place(along: f64, places: &[Place]) -> bool {
    places
        .iter()
        .any(|place| place.from - TAPER_M <= along && along <= place.to + TAPER_M)
}
