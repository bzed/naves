// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A minor road that lies in a railway's bed is cut out (spec 5.5, the maintainer's decision).
//!
//! Where the room cannot be made and the line that is short is a path, a track or a service road — a [`Family::Mud`] or
//! [`Family::Grav`] surface, a `highway=service` way or one that no vehicle has to drive ([`droppable_stretch`]) — the
//! step does not report it, it cuts it out: the part of it that still lies with its surface inside a railway's bed or a
//! channel, over [`crate::netclean::SIDEPATH_MIN_RUN_M`] or more, is removed from the graph.
//!
//! Two things are never dropped: a surface OpenStreetMap tags as asphalt (an asphalt road is moved, never dropped, and an
//! asphalt road under a track is no bed either) and a line that is held where it lies in the bed (a bridge, a lot, a
//! `naves:keep=yes` way, a crossing, the map's edge): the step reports such a run with its cause instead
//! ([`crate::corridor::exceptions`]).
//!
//! Each cut end is a dead end of the graph and gets an end cap when the roads are placed, and the cap reaches beyond the
//! line by the length of its family's cap. So the cut is made that far back: the run itself ends where the surface leaves
//! the bed, and the two parts are shortened until the cap, too, keeps its room from the bed — the bed's own half width
//! plus the clearance of its kind ([`cap_room`]) — so that a cap that fades out towards the track never touches it.
//!
//! Each cut is tested on its own, in a fixed order, against the graph with the cuts before it that stayed: a cut is not
//! made where it would split the road network ([`crate::netclean::components`] would grow), and that one run is kept and
//! reported as [`KeptInBed`] with [`Cause::WouldSplitNetwork`]. One such bed does not hold up the cuts elsewhere.

use std::collections::BTreeMap;

use crate::catalog::Family;
use crate::corridor::{Cause, Dropped, KeptInBed, Kind, Member, Pt, Run, WATER_MARGIN_M};
use crate::netclean::{SIDEPATH_MIN_RUN_M, components};
use crate::rail::{along_line, point_along};
use crate::railclear::{RAIL_ROAD_CLEARANCE_M, STEP_M, distance_to};
use crate::roadnet::{RoadGraph, Stretch, first_free_node, polyline_length, slice_points};

/// Whether the corridor step may cut a stretch out where it lies in a railway's bed (spec 5.5, the maintainer's
/// decision): a track (a [`Family::Mud`] or [`Family::Grav`] surface), a `highway=service` road, or one no vehicle has to
/// drive — never one whose surface OpenStreetMap tags as asphalt, which is moved like any other road.
#[must_use]
pub fn droppable_stretch(stretch: &Stretch) -> bool {
    if stretch.family.is_rail() || stretch.paved_m > 0.0 {
        return false;
    }
    matches!(stretch.family, Family::Mud | Family::Grav) || stretch.service || !stretch.drivable
}

/// Cuts every droppable stretch out where its surface lies in the bed or channel of a rail or water member over
/// [`SIDEPATH_MIN_RUN_M`] or more (spec 5.5). The half width of a road member does not count: an asphalt road under a
/// track is no bed.
///
/// `cap_len_m` gives the length of a family's end cap, from the catalog: the cut is made that far back from the bed so
/// that the cap keeps the room as well, and a line too short for that loses that part too.
///
/// `left` is what the step still lacks after it moved what it could ([`Run`]s over `members`, whose lines are the ones
/// the step made). A run is dropped only when the line that is short is a member the step may drop, it is not held where
/// the run is, and cutting it out does not leave the network in more pieces than it had.
#[must_use]
pub fn drop_in_beds(
    graph: &RoadGraph,
    members: &[Member],
    left: &[Run],
    cap_len_m: &dyn Fn(Family) -> f64,
) -> (RoadGraph, Vec<Dropped>, Vec<KeptInBed>) {
    // the cut of each droppable member that earns one, by its position in `members`
    let mut cuts: BTreeMap<usize, Cut> = BTreeMap::new();
    for run in left {
        let Some((index, road, bed)) = pair_of(members, run) else {
            continue;
        };
        let Some(stretch) = graph.stretches.iter().find(|stretch| stretch.id == road.id) else {
            continue;
        };
        // a line that is held where it lies in the bed does not move, so it is not the step's to cut: the run is reported
        // with its cause instead
        let along = along_line(&road.line, run.at);
        if road
            .holds
            .iter()
            .any(|hold| hold.from_m <= along && along <= hold.to_m)
        {
            continue;
        }
        let Some((from, to)) = in_bed(&road.line, &bed.line, bed.half_m + road.half_m) else {
            continue;
        };
        if to - from < SIDEPATH_MIN_RUN_M {
            continue;
        }
        let room = cap_room(bed, road, cap_len_m(stretch.family));
        let length = polyline_length(&road.line);
        let before = cut_at(&road.line, &bed.line, from, 0.0, room);
        let after = cut_at(&road.line, &bed.line, to, length, room);
        // the caps take the whole line: there is nothing left of it to keep, so it is not cut out at all — a road that
        // cannot be got out of the bed stays and is reported with its cause
        if before < STEP_M && length - after < STEP_M {
            continue;
        }
        let cut = Cut {
            stretch: stretch.id.clone(),
            line: road.line.clone(),
            bed: bed.id.clone(),
            from,
            to,
            before,
            after,
            length,
        };
        match cuts.get_mut(&index) {
            Some(there) => there.widen(&cut),
            None => {
                cuts.insert(index, cut);
            }
        }
    }
    if cuts.is_empty() {
        return (graph.clone(), Vec::new(), Vec::new());
    }
    // each cut is tried on its own, in the order of `cuts` (a `BTreeMap`: by the member's position, so always the same),
    // against the graph with the cuts before it that stayed: a cut that takes the network apart is kept and reported, and
    // does not hold up the cuts elsewhere
    let mut out = graph.clone();
    let mut dropped: Vec<Dropped> = Vec::new();
    let mut kept: Vec<KeptInBed> = Vec::new();
    let components_before = components(graph);
    for (index, cut) in &cuts {
        let one: BTreeMap<usize, Cut> = BTreeMap::from([(*index, cut.clone())]);
        let (candidate, mut cut_dropped) = cut_out(&out, &one);
        if components(&candidate) > components_before {
            let Some(member) = members.get(*index) else {
                continue;
            };
            kept.push(KeptInBed {
                id: member.id.clone(),
                beside: cut.bed.clone(),
                at: point_along(&member.line, f64::midpoint(cut.from, cut.to)),
                why: Cause::WouldSplitNetwork,
            });
            continue;
        }
        out = candidate;
        dropped.append(&mut cut_dropped);
    }
    kept.sort_by(|a, b| a.id.cmp(&b.id).then(a.beside.cmp(&b.beside)));
    dropped.sort_by(|a, b| {
        a.id.cmp(&b.id)
            .then(a.beside.cmp(&b.beside))
            .then(a.from.total_cmp(&b.from))
    });
    (out, dropped, kept)
}

/// One stretch that is cut out of a railway's bed: where its surface is in the bed, and where its two parts are cut back
/// to so that the end caps keep the room as well.
#[derive(Debug, Clone)]
struct Cut {
    /// The id of the stretch that is cut.
    stretch: String,
    /// Its line as the step made it.
    line: Vec<Pt>,
    /// The id of the member whose bed it lies in.
    bed: String,
    /// Where its surface enters the bed, in metres from its start.
    from: f64,
    /// Where its surface leaves it.
    to: f64,
    /// Where the first part ends, in metres from the start: at most `from`, and far enough back for its cap.
    before: f64,
    /// Where the second part starts: at least `to`, and far enough on for its cap.
    after: f64,
    /// The length of the line.
    length: f64,
}

impl Cut {
    /// This cut widened by `other`, for a second bed the same stretch lies in: the parts keep the room for both.
    fn widen(&mut self, other: &Cut) {
        self.from = self.from.min(other.from);
        self.to = self.to.max(other.to);
        self.before = self.before.min(other.before);
        self.after = self.after.max(other.after);
    }
}

/// The position, the droppable member and the member whose bed it lies in, if `run` is one of a droppable road and a rail
/// or water member that overlap.
fn pair_of<'a>(members: &'a [Member], run: &Run) -> Option<(usize, &'a Member, &'a Member)> {
    // the member's surface is in the bed: the two overlap
    if run.gap_m > 0.0 {
        return None;
    }
    let (a, b) = (members.get(run.a)?, members.get(run.b)?);
    match (a.kind, b.kind) {
        (Kind::Road, Kind::Rail | Kind::Water) if a.droppable => Some((run.a, a, b)),
        (Kind::Rail | Kind::Water, Kind::Road) if b.droppable => Some((run.b, b, a)),
        _ => None,
    }
}

/// The part of `line` that lies within `inside` of `bed`, in metres from the start of `line`: the first and the last
/// sample of it that is that close. `None` where no sample is.
fn in_bed(line: &[Pt], bed: &[Pt], inside: f64) -> Option<(f64, f64)> {
    let length = polyline_length(line);
    let mut found: Option<(f64, f64)> = None;
    let mut along = 0.0;
    while along <= length {
        if close_enough(point_along(line, along), bed, inside) {
            let first = found.map_or(along, |(first, _)| first);
            found = Some((first, along));
        }
        along += STEP_M;
    }
    // the last point of the line is a sample of its own, so that a line shorter than a step has one too
    if close_enough(point_along(line, length), bed, inside) {
        let first = found.map_or(length, |(first, _)| first);
        found = Some((first, length));
    }
    found
}

/// Whether `at` lies within `inside` of `line`: a line without a point is never near.
fn close_enough(at: Pt, line: &[Pt], inside: f64) -> bool {
    distance_to(at, line).is_some_and(|distance| distance <= inside)
}

/// How far from the centre line of `bed` the end cap of a cut road has to reach, in metres: the bed's own half width,
/// the clearance of the bed's kind, the half width of the cut road and the length of an end cap of its family. Measured
/// from the bed's edge and not from its centre line, so that a channel — whose half width is half the top of its banks —
/// leaves the cap outside the water, and not only a rail bed (whose half width is the bed of the track).
///
/// The clearance of the bed's kind is [`RAIL_ROAD_CLEARANCE_M`] for a railway (the room a road keeps from the track) and
/// [`WATER_MARGIN_M`] for a channel (the flat strip of its bank berm); a railway also keeps its clearance from the track's
/// centre line outright, whichever of the two puts the cap further out.
fn cap_room(bed: &Member, road: &Member, cap_len: f64) -> f64 {
    let clearance = match bed.kind {
        Kind::Rail => RAIL_ROAD_CLEARANCE_M,
        _ => WATER_MARGIN_M,
    };
    let from_edge = bed.half_m + clearance + road.half_m + cap_len;
    if bed.kind == Kind::Rail {
        from_edge.max(RAIL_ROAD_CLEARANCE_M)
    } else {
        from_edge
    }
}

/// Where the line has to end so that its end cap, reaching `room` further towards the bed, keeps the room: from `at` out
/// towards `limit`, the first sample that is more than `room` from the bed, else `limit` itself.
fn cut_at(line: &[Pt], bed: &[Pt], at: f64, limit: f64, room: f64) -> f64 {
    let outward = limit > at;
    let mut along = at;
    while close_enough(point_along(line, along), bed, room) {
        let next = if outward {
            along + STEP_M
        } else {
            along - STEP_M
        };
        if (outward && next >= limit) || (!outward && next <= limit) {
            return limit;
        }
        along = next;
    }
    along
}

/// `graph` with every cut applied: the stretch is replaced by the parts its cuts leave, each a dead end at the cut with a
/// node of its own. A part shorter than a step is left out.
fn cut_out(graph: &RoadGraph, cuts: &BTreeMap<usize, Cut>) -> (RoadGraph, Vec<Dropped>) {
    let mut next_node = first_free_node(graph);
    let mut stretches: Vec<Stretch> = Vec::with_capacity(graph.stretches.len() + cuts.len());
    let mut dropped: Vec<Dropped> = Vec::with_capacity(cuts.len());
    for stretch in &graph.stretches {
        let Some(cut) = cuts.values().find(|cut| cut.stretch == stretch.id) else {
            stretches.push(stretch.clone());
            continue;
        };
        dropped.push(Dropped {
            id: stretch.id.clone(),
            beside: cut.bed.clone(),
            from: cut.from,
            to: cut.to,
            length_m: cut.to - cut.from,
        });
        let parts = [(0.0, cut.before, true), (cut.after, cut.length, false)];
        for (index, (from, to, at_start)) in parts.into_iter().enumerate() {
            if to - from < STEP_M {
                continue;
            }
            let (start, end) = if at_start {
                (stretch.start, next_node)
            } else {
                (next_node, stretch.end)
            };
            next_node = next_node.saturating_add(1);
            stretches.push(
                Stretch {
                    id: format!("{}/part{index}", stretch.id),
                    points: slice_points(&cut.line, from, to),
                    start,
                    end,
                    ..stretch.clone()
                }
                .rescaled(cut.length),
            );
        }
    }
    stretches.sort_by(|a, b| a.id.cmp(&b.id));
    (
        RoadGraph {
            stretches,
            ..graph.clone()
        },
        dropped,
    )
}
