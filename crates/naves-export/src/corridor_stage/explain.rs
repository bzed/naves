// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Why the runs that are still short after the step are short, where water takes part: each cause is found at the places
//! of each run, not at its worst point and not for one run of a member only.

use std::collections::{BTreeMap, BTreeSet};

use naves_core::corridor::{Cause, Fold, Ground, Hold, Kind, Member, Obstacle, Run};
use naves_core::rail::{along_line, point_along};
use naves_core::railclear::distance_to;
use naves_core::roadnet::lines_cross_at;

use super::{
    GuardLog, MemberHold, Place, Pt, TAPER_M, allowed_move_m, along_nearest, box_of, facing_side,
    node_shortfalls, polyline_length, shortfall_places,
};

/// What the guard's rounds found of the members of one solve, by their place in it.
#[derive(Debug, Default)]
pub(super) struct Why {
    wet: BTreeSet<usize>,
    knots: BTreeSet<usize>,
    detours: BTreeSet<usize>,
}

impl Why {
    /// Adds what one round found.
    pub(super) fn note(
        &mut self,
        wet: &[(usize, Vec<Pt>)],
        knots: &[(usize, Vec<Fold>)],
        detours: &[usize],
    ) {
        self.wet.extend(wet.iter().map(|(i, _)| *i));
        self.knots.extend(knots.iter().map(|(i, _)| *i));
        self.detours.extend(detours);
    }

    /// The holds the guard added to `members`, which `held` now are, by id: the windows, and the whole line of a member
    /// that no longer moves.
    pub(super) fn holds(&self, held: &[Member], members: &[Member]) -> BTreeMap<String, Vec<Hold>> {
        let mut out = BTreeMap::new();
        for (i, (after, before)) in held.iter().zip(members).enumerate() {
            let tied = self.knots.contains(&i) && !self.wet.contains(&i);
            let (cause, by) = if tied {
                (Cause::Knot, "a knot")
            } else {
                (Cause::Water, "water area")
            };
            let mut holds: Vec<Hold> = after
                .holds
                .iter()
                .skip(before.holds.len())
                .map(|hold| Hold {
                    cause,
                    by: by.to_owned(),
                    ..hold.clone()
                })
                .collect();
            if before.free && !after.free {
                let (cause, by) = if self.detours.contains(&i) {
                    (Cause::Detour, "a detour")
                } else {
                    (cause, by)
                };
                holds.push(whole(&after.line, cause, by));
            }
            if !holds.is_empty() {
                out.insert(after.id.clone(), holds);
            }
        }
        out
    }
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

/// What a bound on a road's move is worked out from.
struct Bounds {
    places: Vec<Vec<Place>>,
    at_nodes: BTreeMap<i64, f64>,
}

impl Explain<'_> {
    /// The causes of the runs of `after`, as [`naves_core::corridor::exceptions_with`] takes them.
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
        let places = shortfall_places(&drawn, Some(self.ground));
        let bounds = Bounds {
            at_nodes: node_shortfalls(&drawn, &places),
            places,
        };
        let boxes: Vec<_> = self.areas.iter().map(|a| box_of(&a.outline)).collect();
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
                    self.causes_at(own, other, at, run.short_m, &bounds, &boxes, &mut found);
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

    /// Adds what holds the member `own` at the place of its line nearest `at`, where it is `short` of `other`.
    #[expect(
        clippy::too_many_arguments,
        reason = "one place of one run: what it is, and what is worked out once for all of them"
    )]
    fn causes_at(
        &self,
        own: usize,
        other: usize,
        at: Pt,
        short: f64,
        bounds: &Bounds,
        boxes: &[(f64, f64, f64, f64)],
        found: &mut BTreeSet<(Cause, String)>,
    ) {
        let (Some(member), Some(drawn)) = (self.members.get(own), self.drawn.get(own)) else {
            return;
        };
        let here = point_along(&member.line, along_line(&member.line, at));
        let Some(t) = along_nearest(drawn, here) else {
            return;
        };
        // a hold is the cause only where the line lies as drawn: one of a solve before a later pass moved it holds nothing
        let stayed = distance_to(point_along(drawn, t), &member.line).unwrap_or(0.0) <= BOUND_M;
        for hold in self.blocked.get(&member.id).into_iter().flatten() {
            if stayed && hold.from_m <= t && t <= hold.to_m {
                found.insert((hold.cause, hold.by.clone()));
            }
        }
        if member.free && matches!(member.kind, Kind::Road | Kind::Water) {
            let moved = distance_to(point_along(drawn, t), &member.line).unwrap_or(0.0);
            if moved >= member.max_move_m - BOUND_M && moved > 0.0 {
                found.insert((Cause::AtLimit, member.id.clone()));
            } else if member.kind == Kind::Road
                && let Some(places) = bounds.places.get(own)
                && moved > BOUND_M
                && near_a_place(t, places)
                && moved
                    >= allowed_move_m(member, polyline_length(drawn), t, places, &bounds.at_nodes)
                        - BOUND_M
            {
                found.insert((Cause::Detour, member.id.clone()));
            }
        }
        if member.kind == Kind::Water {
            return;
        }
        let Some(partner) = self.members.get(other) else {
            return;
        };
        for (area, b) in self.areas.iter().zip(boxes) {
            let reach = member.half_m + member.margin_m + area.margin_m + short + 1.0;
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
