// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Measuring where members are closer to each other than the room they need (spec 5.2 and 5.5), which is what the corridor
//! step turns into moves and, where the room cannot be made, into findings.
//!
//! A member is walked in samples every [`STEP_M`] metres ([`Walk`]). At each sample the members and obstacles near it are
//! found in an R*-tree over their segments, so that a line is compared with the lines around it and not with every other line
//! of the map. Where two members are neighbours, the room they need is [`room`] — the larger of the two figures the pair gives,
//! because [`room`] sets the slope of its first member (spec 4.2, the plan's ruling) — and what is short of it is a
//! [`Run`]. Two places are no neighbourhood: a **crossing**, where two lines meet at an angle — the crossing zone of rulings
//! R59 and R61 (as long as the crossing angle needs) is skipped, so a road that crosses a track is not measured as if it ran
//! along it, and a road that crosses and then runs along is measured from where the zone ends — and a **meet**, an end that two
//! members share (the same node id, the same place, or — a second contact — an end that stands within the pair's room of the
//! other's line), where the two lines only touch: the arms of a junction are held by its node and are not measured against
//! each other (spec 5.4). A meet zone follows the arms outwards from the node instead of
//! being a circle around it, and ends where each arm has the room it needs there; where the arms are still closer than their
//! room that far out it stops at [`MEET_REACH_MAX_M`], and past that the arms are measured as lines that run beside each
//! other.
//!
//! Two stretches of **track** are no corridor pair at all, neither a run nor a neighbourhood: the rail stage owns the spacing
//! of track (its turnouts, and a double track is one member, spec 4.1), so a station's tracks drawn as separate ways — or a
//! passing loop beside a line — would otherwise ask for a full bed and its ditch between them, which no one can build and
//! which is not this measurement's to ask (spec 5.4).
//!
//! An obstacle (a lake, a pond, a river drawn as an area) has no line that bends and no surface of its own: the room to its
//! outline is the member's half width, its margin and the obstacle's margin, and a run against it is named
//! `members.len() + its index`.
//!
//! The measurement never panics on odd geometry: a line with one point, two points at the same place, a member shorter than
//! the step and a ground that is not a number all come out as no run or as a finite one.

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use rstar::{AABB, PointDistance, RTree, RTreeObject};

use super::{
    Cause, CrossingZone, Kind, Member, Obstacle, Pt, SLOPE_ROOM_REACH_M, STEP_M, Side, room,
};
use crate::boxes::{Boxes, bounds_of};
use crate::railclear::{
    Neighbour, SHORT_TOLERANCE_M, densify, distance_to, nearest, nearest_place, nearest_segment,
    zone_reach,
};
use crate::roadnet::{NO_NODE, lines_cross_at};

/// How far beyond its room the line of another member still counts as a neighbour of a sample, in metres (spec 5.2). It
/// is also how far apart two runs of one member may lie for the one to be the other side of the other's squeeze
/// ([`super::exceptions`]).
pub(crate) const NEIGHBOUR_REACH_M: f64 = 20.0;

/// How close two lines must come for the pair to be looked at for crossings, in metres: two lines cross only where they
/// meet, and the samples of a member are [`STEP_M`] apart.
const CROSSING_FIND_M: f64 = 2.0 * STEP_M;

/// How near a meeting place has to be to the end of a line to be an end-on contact and no crossing, in metres.
pub const END_CONTACT_M: f64 = 0.5;

/// How close the ends of two members must be to meet in the same place, in metres: a centimetre, so that an end that was
/// snapped onto another (and an OpenStreetMap node that is off by a bit) is still a meet and no measurement.
const MEET_M: f64 = 0.01;

/// How far from the node a meet zone may reach along the arms of a junction, in metres: a 5° fork reaches a 9 m room after
/// about 103 m, so 120 m holds every fork whose arms are held by their node and leaves the ones that go their own way to the
/// measurement.
const MEET_REACH_MAX_M: f64 = 120.0;

/// A run where two members are closer than their room: a part of `a` along which the room to `b` is short.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// The index of the member the run is measured along, into the members `conflicts` was given.
    pub a: usize,
    /// The index of the member or obstacle `a` is short of, into the members `conflicts` was given or, for an obstacle,
    /// `members.len() + its index`. `a < b`.
    pub b: usize,
    /// The worst sample of the run, on `a`, in map metres.
    pub at: Pt,
    /// The length of the run along `a`, in metres: the samples it holds, each with half the way to the one before it and
    /// half to the one after it.
    pub length_m: f64,
    /// Where the run starts along the line of `a`, in metres from its start: what a hold's own extent is compared with, so
    /// that a cause explains the part of the run it covers and no more.
    pub from_m: f64,
    /// Where the run ends along the line of `a`, in metres from its start.
    pub to_m: f64,
    /// The distance from the edge of `a` to the edge of `b` at the worst sample, in metres; below 0: they overlap.
    pub gap_m: f64,
    /// How far the room is short at the worst sample, in metres.
    pub short_m: f64,
    /// How much room the run lacks in all, in square metres: the shortfall of each sample times the length of line it
    /// stands for, summed in the order of the samples.
    pub summed_m2: f64,
}

/// How long a part of a run has to be to be a part at all, in metres: below it the edges of two causes coincide.
const PART_MIN_M: f64 = 1e-6;

/// A part of a run as [`Run::split`] gives it: where it starts and ends along the line the run is measured along, in
/// metres, and the least cause covering it with the id of what holds it; `None` where no cause covers it.
pub(crate) type RunPart = (f64, f64, Option<(Cause, String)>);

/// What a cause covers of a run, in the metres of the line it is measured along: from, to, the cause and what holds it.
pub(crate) type Covered = (f64, f64, Cause, String);

impl Run {
    /// Where this run and the stretch `from_m` to `to_m` of the line it is measured along meet, if they do at all.
    pub(super) fn overlap(&self, from_m: f64, to_m: f64) -> Option<(f64, f64)> {
        let (lo, hi) = (self.from_m.min(self.to_m), self.from_m.max(self.to_m));
        let start = lo.max(from_m.min(to_m));
        let end = hi.min(from_m.max(to_m));
        (end - start > PART_MIN_M).then_some((start, end))
    }

    /// [`Run::overlap`] for a stretch of `other`, whose own line `from_m` and `to_m` are measured along, read onto the
    /// line of `a` this run is measured along: both ends of the stretch are put on `a` at the place nearest to them.
    pub(super) fn overlap_read_on(
        &self,
        a: &Member,
        other: &Member,
        from_m: f64,
        to_m: f64,
    ) -> Option<(f64, f64)> {
        let first = crate::rail::along_line(&a.line, crate::rail::point_along(&other.line, from_m));
        let second = crate::rail::along_line(&a.line, crate::rail::point_along(&other.line, to_m));
        self.overlap(first.min(second), first.max(second))
    }

    /// The parts of this run in their order, each with the least of the causes that cover it, `None` where none does.
    ///
    /// `causes` holds the parts of the line the causes cover, in the metres of the line this run is measured along, each
    /// with its cause and the id of what holds it. The run is cut at every edge of them; a part of the run that no cause
    /// covers is one the step cannot explain. Two parts that meet with the same cause are one.
    pub(super) fn split(&self, causes: &[Covered]) -> Vec<RunPart> {
        let (lo, hi) = (self.from_m.min(self.to_m), self.from_m.max(self.to_m));
        if hi - lo <= PART_MIN_M {
            return Vec::new();
        }
        let mut edges: Vec<f64> = vec![lo, hi];
        for (from, to, ..) in causes {
            for edge in [*from, *to] {
                if lo < edge && edge < hi {
                    edges.push(edge);
                }
            }
        }
        edges.sort_by(f64::total_cmp);
        edges.dedup_by(|x, y| (*x - *y).abs() <= PART_MIN_M);
        let mut parts: Vec<RunPart> = Vec::new();
        for pair in edges.windows(2) {
            let [from, to] = *pair else { continue };
            let middle = f64::midpoint(from, to);
            let least = causes
                .iter()
                .filter(|(start, end, ..)| *start <= middle && middle <= *end)
                .map(|(_, _, cause, by)| (*cause, by.clone()))
                .min();
            match parts.last_mut() {
                Some(part) if part.2 == least => part.1 = to,
                _ => parts.push((from, to, least)),
            }
        }
        // a sliver shorter than the measurement's own step is no part of its own: it goes with the part beside it, whose
        // cause it does not change, since the samples of a run stand a step apart and the ends of a run overshoot it
        let mut merged: Vec<RunPart> = Vec::new();
        for part in parts {
            match merged.last_mut() {
                Some(part_before) if part.1 - part.0 < STEP_M => part_before.1 = part.1,
                _ => merged.push(part),
            }
        }
        if merged.len() > 1
            && let Some(first) = merged.first()
            && first.1 - first.0 < STEP_M
        {
            let short = merged.remove(0);
            if let Some(next) = merged.first_mut() {
                next.0 = short.0;
            }
        }
        merged
    }
}

/// The surface height of the map at a point, in metres: what the slope between two members is measured with (spec 4.2).
///
/// `Sync` because the members of a group are solved in parallel (plan Task 11).
pub struct Ground<'a>(pub &'a (dyn Fn(Pt) -> f64 + Sync));

/// Where the members and the obstacles are short of each other, in the order of `a` and then `b`.
///
/// `ground` is the surface of the map, without which the room between two members is the room on level ground (spec 4.2);
/// it is asked for the height at the sample and at the nearest point of the other member. A member that has no neighbour
/// and no obstacle near it gives no run.
#[must_use]
pub fn conflicts(
    members: &[Member],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
) -> Vec<Run> {
    let walks = walks_of(members);
    let index = Index::of(members, obstacles);
    let reach = reach_m(members, obstacles);
    let boxes: Vec<Option<(Pt, Pt)>> = obstacles
        .iter()
        .map(|o| outline_bounds(&o.outline))
        .collect();
    let all = Measured {
        members,
        walks: &walks,
        obstacles,
        boxes: &boxes,
        index: &index,
        reach,
        ground,
    };
    // each member is walked on its own, and the runs come together in the order of the members
    (0..members.len())
        .into_par_iter()
        .flat_map_iter(|i| all.runs_of(i))
        .collect()
}

/// What [`conflicts`] measures each member against.
struct Measured<'a> {
    members: &'a [Member],
    walks: &'a [Walk],
    obstacles: &'a [Obstacle],
    boxes: &'a [Option<(Pt, Pt)>],
    index: &'a Index,
    reach: f64,
    ground: Option<&'a Ground<'a>>,
}

impl Measured<'_> {
    /// The runs of the member `i` against the members after it and the obstacles, in their order.
    fn runs_of(&self, i: usize) -> Vec<Run> {
        let Self {
            members,
            obstacles,
            ground,
            ..
        } = *self;
        let (Some(member), Some(walk)) = (members.get(i), self.walks.get(i)) else {
            return Vec::new();
        };
        let mut zones: BTreeMap<usize, Vec<Zone>> = BTreeMap::new();
        let mut per_pair: BTreeMap<usize, Vec<Run>> = BTreeMap::new();
        // the pairs that are short at the sample being walked, and the run each of them grows
        let mut open: BTreeMap<usize, Running> = BTreeMap::new();
        for sample in &walk.samples {
            let mut short_here: Vec<usize> = Vec::new();
            // a held sample (a bridge, a ford) lies inside an area obstacle by design: it is measured against members only
            let held = member
                .holds
                .iter()
                .any(|hold| hold.from_m <= sample.along_m && sample.along_m <= hold.to_m);
            let mut found_here = self.index.nearest_each(sample.at, self.reach);
            // an area is the water itself or the berm beside it: the water keeps no room from it
            if member.kind == Kind::Water {
                found_here.retain(|(owner, ..)| !matches!(owner, Owner::Obstacle(_)));
            }
            if !held && member.kind != Kind::Water {
                // an outline further away than the reach that the sample is inside of: the R-tree radius does not find it
                for (o, (obstacle, bounds)) in obstacles.iter().zip(self.boxes).enumerate() {
                    if !in_box(*bounds, sample.at) {
                        continue;
                    }
                    let known = found_here
                        .iter()
                        .any(|(owner, ..)| *owner == Owner::Obstacle(o));
                    if known {
                        continue;
                    }
                    if !inside_outline(&obstacle.outline, sample.at) {
                        continue;
                    }
                    if let Some((foot, d)) = nearest(sample.at, &obstacle.outline) {
                        found_here.push((Owner::Obstacle(o), foot, d, 0.0));
                    }
                }
            }
            for (owner, foot, d, along) in found_here {
                let found = match owner {
                    Owner::Member(j) if j > i => {
                        let (Some(other), Some(other_walk)) = (members.get(j), self.walks.get(j))
                        else {
                            continue;
                        };
                        // two stretches of track are no corridor pair (spec 4.1): see the module doc
                        if member.kind == Kind::Rail && other.kind == Kind::Rail {
                            continue;
                        }
                        // a crossing and a meet are no neighbourhoods (spec 5.2, 5.4): their zones are skipped
                        let zone = zones.entry(j).or_insert_with(|| {
                            zones_between(member, walk, other, other_walk, ground)
                        });
                        if zone.iter().any(|z| z.holds_a(sample.at)) {
                            continue;
                        }
                        between(member, sample, other, along, foot, d, ground)
                            .map(|(short_m, gap_m)| (j, short_m, gap_m))
                    }
                    Owner::Member(_) => continue,
                    Owner::Obstacle(_) if held => continue,
                    Owner::Obstacle(o) => obstacles.get(o).and_then(|obstacle| {
                        behind(member, sample, obstacle, foot, d)
                            .map(|(short_m, gap_m)| (members.len() + o, short_m, gap_m))
                    }),
                };
                let Some((b, short_m, gap_m)) = found else {
                    continue;
                };
                short_here.push(b);
                open.entry(b).or_default().add(
                    short_m,
                    sample.at,
                    gap_m,
                    sample.length_m,
                    sample.along_m,
                );
            }
            // a sample that is not short ends the run of its pair
            let ended: Vec<usize> = open
                .keys()
                .copied()
                .filter(|b| !short_here.contains(b))
                .collect();
            for b in ended {
                if let Some(running) = open.remove(&b) {
                    per_pair.entry(b).or_default().push(running.finish(i, b));
                }
            }
        }
        for (b, running) in std::mem::take(&mut open) {
            per_pair.entry(b).or_default().push(running.finish(i, b));
        }
        per_pair.into_values().flatten().collect()
    }
}

/// The pairs of samples that are neighbours (spec 5.2), for the solve: the index of a member, the sample along it, the
/// index of the member that is its neighbour there and the nearest sample of that one, so `(a, k, b, m)` is the sample `k`
/// of member `a` and the sample `m` of member `b`, with `a < b`.
///
/// The two samples are neighbours where the other's centre line is within its room and twenty metres, and not inside a
/// crossing zone or a meet zone. The room is the one on level ground: a neighbourhood is decided on the lines, before the
/// solve knows where the two will stand. Two stretches of track are no neighbourhood either (see the module doc).
///
/// Every sample of both members is walked, so that a sample the pair of its neighbour's nearest one misses — two members
/// whose samples fall between each other's — is a pair of its own: the solve asks the room at every free sample, and a
/// sample without a pair would be one it pulls home while its neighbours stay out. The list is sorted and without
/// duplicates, so that the same group gives the same rows in the same order.
#[must_use]
pub fn neighbours(members: &[Member]) -> Vec<(usize, usize, usize, usize)> {
    let walks = walks_of(members);
    let index = Index::of(members, &[]);
    let reach = reach_m(members, &[]) + NEIGHBOUR_REACH_M;
    // the samples that are near enough, member by member
    let near: Vec<Vec<NearSample>> = members
        .par_iter()
        .enumerate()
        .map(|(i, member)| near_samples(i, member, members, &walks, &index, reach))
        .collect();
    // a zone reaches along the member the pair was given first, so it is always built for the lower index, once for both
    let pairs: BTreeSet<(usize, usize)> = near
        .iter()
        .enumerate()
        .flat_map(|(i, found)| found.iter().map(move |n| (i.min(n.other), i.max(n.other))))
        .collect();
    let pairs: Vec<(usize, usize)> = pairs.into_iter().collect();
    let zones: BTreeMap<(usize, usize), Vec<Zone>> = pairs
        .into_par_iter()
        .filter_map(|(i, j)| {
            let (first, second) = (members.get(i)?, members.get(j)?);
            let zones = zones_between(first, walks.get(i)?, second, walks.get(j)?, None);
            Some(((i, j), zones))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .collect();
    let mut out: Vec<(usize, usize, usize, usize)> = near
        .par_iter()
        .enumerate()
        .flat_map_iter(|(i, found)| {
            let (walks, zones) = (&walks, &zones);
            found.iter().filter_map(move |near| {
                let j = near.other;
                let zone = zones.get(&(i.min(j), i.max(j)))?;
                let sample = walks.get(i)?.samples.get(near.sample)?;
                if zone.iter().any(|z| z.holds_a(sample.at)) {
                    return None;
                }
                let (m, there) = nearest_sample(walks.get(j)?, near.foot)?;
                // the other member's sample at a meet or a crossing is no neighbour either
                if zone.iter().any(|z| z.holds_b(there.at)) {
                    return None;
                }
                Some(if i < j {
                    (i, near.sample, j, m)
                } else {
                    (j, m, i, near.sample)
                })
            })
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A sample of a member that another member is near to ([`near_samples`]).
struct NearSample {
    /// The index of the sample along the member.
    sample: usize,
    /// The index of the other member.
    other: usize,
    /// The nearest point of the other member's line.
    foot: Pt,
}

/// The samples of the member `i` within the room and [`NEIGHBOUR_REACH_M`] of another member that asks room of it.
fn near_samples(
    i: usize,
    member: &Member,
    members: &[Member],
    walks: &[Walk],
    index: &Index,
    reach: f64,
) -> Vec<NearSample> {
    let mut out = Vec::new();
    let samples = walks.get(i).map_or(&[][..], |walk| &walk.samples);
    for (k, sample) in samples.iter().enumerate() {
        for (owner, foot, d, along) in index.nearest_each(sample.at, reach) {
            let Owner::Member(j) = owner else {
                continue;
            };
            let Some(other) = members.get(j).filter(|_| j != i) else {
                continue;
            };
            // two stretches of track are no corridor pair (spec 4.1): see the module doc
            if member.kind == Kind::Rail && other.kind == Kind::Rail {
                continue;
            }
            // a trackbed asks room of roads only (spec 5.2)
            if !super::asks_room(member, other) {
                continue;
            }
            let left = left_of(sample.dir, sample.at, foot);
            let need = room(member, sample.along_m, other, along, left, 0.0).max(room(
                other,
                along,
                member,
                sample.along_m,
                !left,
                0.0,
            ));
            if d <= need + NEIGHBOUR_REACH_M {
                out.push(NearSample {
                    sample: k,
                    other: j,
                    foot,
                });
            }
        }
    }
    out
}

/// How often the lines of two members cross, for every pair of them that does: a junction where two stretches meet is no
/// crossing (a place where a stretch only ends is a meet and not a pass-through), so a road network does not count its own
/// junctions.
#[must_use]
pub fn crossings(members: &[Member]) -> BTreeMap<(usize, usize), usize> {
    let walks = walks_of(members);
    let index = Index::of(members, &[]);
    walks
        .par_iter()
        .enumerate()
        .flat_map_iter(|(i, walk)| {
            let mut others: BTreeSet<usize> = BTreeSet::new();
            for sample in &walk.samples {
                for (owner, ..) in index.nearest_each(sample.at, CROSSING_FIND_M) {
                    if let Owner::Member(j) = owner
                        && j > i
                    {
                        others.insert(j);
                    }
                }
            }
            let a = members.get(i);
            others.into_iter().filter_map(move |j| {
                let count = crossings_of(&a?.line, &members.get(j)?.line);
                (count > 0).then_some(((i, j), count))
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .collect()
}

/// How often the lines `a` and `b` cross: the places where they pass through each other, and the contacts where an end of one
/// lies on the other. A contact is an end within [`END_CONTACT_M`] of the other line, wherever on it (not at an end of it too:
/// two lines that meet end to end are a junction). The distance, not the intersection, decides: a moved line is densified and
/// its end moves by rounding, so whether its end still touches the other line would flip the count, and a contact that stays
/// within [`END_CONTACT_M`] is the same contact. A place that is within [`END_CONTACT_M`] of an end of either line is a contact,
/// not a pass-through, and is counted once.
fn crossings_of(a: &[Pt], b: &[Pt]) -> usize {
    let passes = lines_cross_at(a, b)
        .into_iter()
        .filter(|q| !(near_an_end(a, *q) || near_an_end(b, *q)))
        .count();
    passes + ends_on(a, b) + ends_on(b, a)
}

/// How many of the two ends of `a` lie within [`END_CONTACT_M`] of `b` and not near an end of `b`.
fn ends_on(a: &[Pt], b: &[Pt]) -> usize {
    let mut ends: Vec<Pt> = a.first().copied().into_iter().collect();
    if let (Some(first), Some(last)) = (a.first(), a.last())
        && dist(*first, *last) > END_CONTACT_M
    {
        ends.push(*last);
    }
    ends.into_iter()
        .filter(|&end| {
            distance_to(end, b).is_some_and(|d| d <= END_CONTACT_M) && !near_an_end(b, end)
        })
        .count()
}

/// Whether `q` is within [`END_CONTACT_M`] of the first or the last point of `line`.
fn near_an_end(line: &[Pt], q: Pt) -> bool {
    line.first().zip(line.last()).is_some_and(|(first, last)| {
        dist(*first, q) <= END_CONTACT_M || dist(*last, q) <= END_CONTACT_M
    })
}

/// The distance between two points, in metres.
fn dist(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// One sample of a member's line (spec 5.2): where it is, how far along the line that is, which way the line runs there and
/// how much of the line the sample stands for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sample {
    /// The place of the sample, in map metres.
    pub(super) at: Pt,
    /// The length along the member's line at the sample, in metres: what an [`super::Extra`] is found by.
    pub(super) along_m: f64,
    /// The direction the line runs at the sample, as a unit vector; `(0, 0)` where the line has no length there.
    pub(super) dir: Pt,
    /// The length of line the sample stands for, in metres: half the way to the sample before it and half to the one after.
    length_m: f64,
}

/// A member's line as the measurement walks it: a sample every [`STEP_M`] metres.
#[derive(Debug, Default)]
pub(super) struct Walk {
    pub(super) samples: Vec<Sample>,
}

/// The samples of every member's line.
fn walks_of(members: &[Member]) -> Vec<Walk> {
    members.par_iter().map(|m| Walk::of(&m.line)).collect()
}

impl Walk {
    /// The samples of `line`, one every [`STEP_M`] metres (`line` densified, the given points kept).
    pub(super) fn of(line: &[Pt]) -> Walk {
        let points = densify(line);
        let steps: Vec<f64> = points
            .windows(2)
            .map(|w| match w {
                [a, b] => dist(*a, *b),
                _ => 0.0,
            })
            .collect();
        let mut samples: Vec<Sample> = Vec::with_capacity(points.len());
        let mut along = 0.0;
        for (k, at) in points.iter().enumerate() {
            let before = k
                .checked_sub(1)
                .and_then(|j| steps.get(j))
                .copied()
                .unwrap_or(0.0);
            let after = steps.get(k).copied().unwrap_or(0.0);
            along += before;
            samples.push(Sample {
                at: *at,
                along_m: along,
                dir: direction_at(&points, k),
                length_m: f64::midpoint(before, after),
            });
        }
        Walk { samples }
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

/// Which side of a line `to` lies on, seen from a sample at `from` along the direction `dir`; `true` for its left.
pub(super) fn left_of(dir: Pt, from: Pt, to: Pt) -> bool {
    dir.0 * (to.1 - from.1) - dir.1 * (to.0 - from.0) > 0.0
}

/// The side of each member that faces the other: `(a's, b's)`, with `b_is_left_of_a` as [`left_of`] gives it.
fn sides(b_is_left_of_a: bool) -> (Side, Side) {
    if b_is_left_of_a {
        (Side::Left, Side::Right)
    } else {
        (Side::Right, Side::Left)
    }
}

/// The shortfall of a sample of `member` against `other`, whose nearest point to it is `foot`, `d` metres away, and the gap
/// from edge to edge at that sample; `None` where the sample has its room.
fn between(
    member: &Member,
    sample: &Sample,
    other: &Member,
    along_other: f64,
    foot: Pt,
    d: f64,
    ground: Option<&Ground<'_>>,
) -> Option<(f64, f64)> {
    let left = left_of(sample.dir, sample.at, foot);
    let (side_a, side_b) = sides(left);
    let dz = match ground {
        Some(g) => (g.0)(sample.at) - (g.0)(foot),
        None => 0.0,
    };
    // the room sets the slope of its first member, so a pair is held to the larger of the two figures (the plan's ruling)
    let need = room(member, sample.along_m, other, along_other, left, dz).max(room(
        other,
        along_other,
        member,
        sample.along_m,
        !left,
        -dz,
    ));
    let short_m = need - d;
    (short_m > SHORT_TOLERANCE_M).then(|| {
        let gap_m = d - member.half_at(sample.along_m, side_a) - other.half_at(along_other, side_b);
        (short_m, gap_m)
    })
}

/// [`between`] for an obstacle, whose outline is its footprint: the member's half width, its margin and the obstacle's
/// margin are the room, and there is no surface between them to take a slope.
fn behind(
    member: &Member,
    sample: &Sample,
    obstacle: &Obstacle,
    foot: Pt,
    d: f64,
) -> Option<(f64, f64)> {
    let side = if left_of(sample.dir, sample.at, foot) {
        Side::Left
    } else {
        Side::Right
    };
    let half = member.half_at(sample.along_m, side);
    let need = half + length(member.margin_m) + length(obstacle.margin_m);
    // inside the outline the sample is in the water and short of its room by the depth as well as by the room
    let signed = if inside_outline(&obstacle.outline, sample.at) {
        -d
    } else {
        d
    };
    let short_m = need - signed;
    (short_m > SHORT_TOLERANCE_M).then_some((short_m, signed - half))
}

/// Whether `at` lies inside the bounding box of `outline`.
/// The corner points of an outline's bounding box, `None` for an outline without a point. Computed once per call for each
/// obstacle: a sample is tested against an outline's points only when it lies in the outline's box.
pub(crate) fn outline_bounds(outline: &[Pt]) -> Option<(Pt, Pt)> {
    let first = outline.first()?;
    let (mut min, mut max) = (*first, *first);
    for p in outline {
        min = (min.0.min(p.0), min.1.min(p.1));
        max = (max.0.max(p.0), max.1.max(p.1));
    }
    Some((min, max))
}

/// Whether `at` lies in the box `bounds` (an outline without a point has none, and nothing lies in it).
fn in_box(bounds: Option<(Pt, Pt)>, at: Pt) -> bool {
    bounds
        .is_some_and(|(min, max)| min.0 <= at.0 && at.0 <= max.0 && min.1 <= at.1 && at.1 <= max.1)
}

/// Whether `at` lies inside the closed outline of an obstacle, by the even-odd rule: a ray is cast east and every edge of
/// the outline that crosses it is counted. An edge crosses where its two ends lie on different sides of the ray's y and the
/// edge is east of the point at that y. The answer depends on the order of the outline's points and on nothing else, so the
/// same outline gives the same answer on every run.
///
/// A member's own line is a line of the map and an obstacle's outline is an area of it, and the two overlap wherever
/// OpenStreetMap draws a riverbank or a lake over the road along it: a sample of a member that is inside the outline is in the
/// water, and the room it needs lies outside it.
pub(crate) fn inside_outline(outline: &[Pt], at: Pt) -> bool {
    let mut inside = false;
    let mut before = match outline.last() {
        Some(&last) if outline.len() >= 3 => last,
        _ => return false,
    };
    for &here in outline {
        // the two ends on different sides of the ray: the division below cannot be by zero
        if (here.1 > at.1) != (before.1 > at.1) {
            let east = here.0 + (at.1 - here.1) / (before.1 - here.1) * (before.0 - here.0);
            if at.0 < east {
                inside = !inside;
            }
        }
        before = here;
    }
    inside
}

/// How far into a lake or a river area a moved waterway may reach that was not in it, in metres: the slack of the
/// solve's samples, far under the [`NEARER_M`] a road is given.
const INTO_LAKE_M: f64 = 0.1;

/// What a point of a moved waterway breaks ([`water_breaks`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Broke {
    /// It goes into the lake or river area of this id.
    Area(String),
    /// Its channel reaches into the one of the water of this id.
    Water(String),
    /// It leaves the map.
    OffMap,
    /// The line crosses itself there.
    Itself,
}

/// The members of `solved` lines that are water and were moved (spec 8, "the water's own rules"), with the places where
/// the move breaks one of them: the line crosses itself more often than it was drawn to, leaves the map `map_m` (its least
/// and greatest corner), or goes into one of `areas` (strictly inside the outline; the areas' margins are not the water's) where
/// it was not. Each place comes with what it breaks there. Roads and railways are [`water_intrusions`]'s.
#[must_use]
pub fn water_breaks(
    members: &[Member],
    solved: &[Vec<Pt>],
    areas: &[Obstacle],
    map_m: (Pt, Pt),
) -> Vec<(usize, Vec<(Pt, Broke)>)> {
    let (min, max) = map_m;
    let outside = |p: &Pt| {
        p.0 < min.0 - NEARER_M
            || p.1 < min.1 - NEARER_M
            || p.0 > max.0 + NEARER_M
            || p.1 > max.1 + NEARER_M
    };
    let near = Areas::of(areas);
    // a line without a point is no water's to reach into
    let waters = Boxes::of(members.iter().zip(solved).map(|(member, line)| {
        if member.kind == Kind::Water {
            line.as_slice()
        } else {
            &[]
        }
    }));
    let widest = members
        .iter()
        .filter(|member| member.kind == Kind::Water)
        .map(|member| length(member.half_m))
        .fold(0.0, f64::max);
    let mut out: Vec<(usize, Vec<(Pt, Broke)>)> = Vec::new();
    for (i, (member, line)) in members.iter().zip(solved).enumerate() {
        if member.kind != Kind::Water || !member.free || *line == member.line {
            continue;
        }
        let drawn = samples_of(&member.line);
        let now = samples_of(line);
        let mut bad: Vec<(Pt, Broke)> = Vec::new();
        if !drawn.iter().any(outside) {
            bad.extend(
                now.iter()
                    .copied()
                    .filter(outside)
                    .map(|p| (p, Broke::OffMap)),
            );
        }
        // a metre more than any point of the line needs, so that rounding leaves no area out
        for area in near.beside(&now, 1.0) {
            let Some(((min_x, min_y), (max_x, max_y))) = outline_bounds(&area.outline) else {
                continue;
            };
            let into = now.iter().copied().filter(|p| {
                if p.0 < min_x || p.0 > max_x || p.1 < min_y || p.1 > max_y {
                    return false;
                }
                let depth = depth_at(area, *p);
                if depth > -INTO_LAKE_M {
                    return false;
                }
                // the deepest the drawing stands within a few metres of where the point is
                let reach = |d: &Pt| (d.0 - p.0).hypot(d.1 - p.1);
                let Some(nearest) = drawn.iter().map(reach).min_by(f64::total_cmp) else {
                    return true;
                };
                let was = drawn
                    .iter()
                    .filter(|d| reach(d) <= nearest + DRAWN_LOOK_M)
                    .map(|d| depth_at(area, *d))
                    .fold(f64::INFINITY, f64::min);
                depth < was - INTO_LAKE_M
            });
            bad.extend(into.map(|p| (p, Broke::Area(area.id.clone()))));
        }
        let others = waters.near(bounds_of(&now, length(member.half_m) + widest + 1.0));
        bad.extend(into_water(members, solved, i, &now, &others));
        let crossed = self_crossings(line);
        if crossed.len() > self_crossings(&member.line).len() {
            bad.extend(crossed.into_iter().map(|p| (p, Broke::Itself)));
        }
        if !bad.is_empty() {
            out.push((i, bad));
        }
    }
    out
}

/// The points `now` of the moved line of water member `i` whose channel reaches into the channel of another water member
/// there, where the drawn lines of the two were clear of each other. The places near a node the two share are the
/// confluence's and are not looked at.
/// Only the members `others` are asked: the ones whose box is near enough to `now` to matter, in ascending order.
fn into_water(
    members: &[Member],
    solved: &[Vec<Pt>],
    i: usize,
    now: &[Pt],
    others: &[usize],
) -> Vec<(Pt, Broke)> {
    let Some(member) = members.get(i) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &j in others {
        let Some((other, other_now)) = members.get(j).zip(solved.get(j)) else {
            continue;
        };
        if j == i || other.kind != Kind::Water {
            continue;
        }
        let touching = length(member.half_m) + length(other.half_m) - INTO_LAKE_M;
        let shared: Vec<Pt> = [other.line.first(), other.line.last()]
            .into_iter()
            .zip(other.nodes)
            .filter(|(_, node)| *node != NO_NODE && member.nodes.contains(node))
            .filter_map(|(end, _)| end.copied())
            .collect();
        let Some((least, most)) = outline_bounds(other_now) else {
            continue;
        };
        for &p in now {
            if p.0 < least.0 - touching
                || p.0 > most.0 + touching
                || p.1 < least.1 - touching
                || p.1 > most.1 + touching
                || shared.iter().any(|&q| dist(p, q) < 2.0 * touching)
                || distance_to(p, other_now).is_none_or(|d| d >= touching)
            {
                continue;
            }
            // the place of the drawn line that stands for the point: were the two clear of each other there?
            let was = nearest(p, &member.line).and_then(|(q, _)| distance_to(q, &other.line));
            if was.is_none_or(|d| d >= touching) {
                out.push((p, Broke::Water(other.id.clone())));
            }
        }
    }
    out
}

/// The places where `line` passes through itself: the crossings of two of its segments that are not neighbours.
fn self_crossings(line: &[Pt]) -> Vec<Pt> {
    let segments: Vec<(Pt, Pt)> = line
        .windows(2)
        .filter_map(|pair| match pair {
            &[a, b] => Some((a, b)),
            _ => None,
        })
        .collect();
    let mut out: Vec<Pt> = Vec::new();
    for (i, &(a, b)) in segments.iter().enumerate() {
        for &(c, d) in segments.iter().skip(i + 2) {
            if a.0.min(b.0) > c.0.max(d.0)
                || c.0.min(d.0) > a.0.max(b.0)
                || a.1.min(b.1) > c.1.max(d.1)
                || c.1.min(d.1) > a.1.max(b.1)
            {
                continue;
            }
            let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
            let across = r.0 * s.1 - r.1 * s.0;
            if across.abs() < 1e-12 {
                continue;
            }
            let (gap_x, gap_y) = (c.0 - a.0, c.1 - a.1);
            let t = (gap_x * s.1 - gap_y * s.0) / across;
            let u = (gap_x * r.1 - gap_y * r.0) / across;
            // the ends count at one side only, so that a closed line meets itself nowhere
            if t > 0.0 && t < 1.0 && u > 0.0 && u < 1.0 {
                out.push((a.0 + r.0 * t, a.1 + r.1 * t));
            }
        }
    }
    out
}

/// The step between the points of a line that [`water_intrusions`] tests against an outline, in metres: a line that crosses
/// a small pond between two of its vertices still has a point in it.
const FORD_TEST_M: f64 = 2.0;

/// The distance from `at` to the nearest segment of `outline`, in metres; infinite for an outline without a segment.
fn outline_distance(outline: &[Pt], at: Pt) -> f64 {
    outline
        .windows(2)
        .filter_map(|pair| {
            let &[a, b] = pair else {
                return None;
            };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 {
                (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Some((at.0 - (a.0 + t * dx)).hypot(at.1 - (a.1 + t * dy)))
        })
        .fold(f64::INFINITY, f64::min)
}

/// The points of `line`, one every [`FORD_TEST_M`] metres at most, that lie inside the outline of `obstacle` or within its
/// `margin_m` of it: the road's piece at a node stands a few metres past the end of the line, and the validator tests the
/// piece's origin.
fn points_in(line: &[Pt], obstacle: &Obstacle) -> Vec<Pt> {
    let Some(((min_x, min_y), (max_x, max_y))) = outline_bounds(&obstacle.outline) else {
        return Vec::new();
    };
    let margin = length(obstacle.margin_m);
    let mut found = Vec::new();
    for pair in line.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let steps = ((b.0 - a.0).hypot(b.1 - a.1) / FORD_TEST_M).ceil().max(1.0);
        let mut t = 0.0;
        while t <= steps {
            let at = (a.0 + (b.0 - a.0) * t / steps, a.1 + (b.1 - a.1) * t / steps);
            if min_x - margin <= at.0
                && at.0 <= max_x + margin
                && min_y - margin <= at.1
                && at.1 <= max_y + margin
                && (inside_outline(&obstacle.outline, at)
                    || (margin > 0.0 && outline_distance(&obstacle.outline, at) <= margin))
            {
                found.push(at);
            }
            t += 1.0;
        }
    }
    found
}

/// How much nearer to the water than its drawn line a point of a moved line may be and still be the drawing's own, in metres:
/// the tolerance of the depth test of [`water_intrusions`], which keeps a road drawn along a shore from being judged on the
/// noise of the solve.
pub const NEARER_M: f64 = 1.0;

/// How much further than the nearest point of the drawn line the drawn line is looked at for the depth it stood at, in metres.
const DRAWN_LOOK_M: f64 = 3.0;

/// How far `at` is from the water of `area`: its distance to the outline outside it, minus that distance inside it.
fn depth_at(area: &Obstacle, at: Pt) -> f64 {
    let distance = outline_distance(&area.outline, at);
    if inside_outline(&area.outline, at) {
        -distance
    } else {
        distance
    }
}

/// The points of `line`, one every [`FORD_TEST_M`] metres at most, ends included.
fn samples_of(line: &[Pt]) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for pair in line.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let steps = ((b.0 - a.0).hypot(b.1 - a.1) / FORD_TEST_M).ceil().max(1.0);
        let mut t = 0.0;
        while t < steps {
            out.push((a.0 + (b.0 - a.0) * t / steps, a.1 + (b.1 - a.1) * t / steps));
            t += 1.0;
        }
    }
    out.extend(line.last().copied());
    out
}

/// The points of the members' `solved` lines that stand in an area of water (an [`Obstacle`] of `areas`, its margin
/// included) deeper than the drawn line of the member stands there (plan Task 16, part B3a), by member index, in the order of
/// the lines. A water area never moves (spec 4.3), so a member the step moved into one has moved wrongly. A point is the
/// drawing's own where the point of the drawn line nearest to it is at least as deep in the water, less [`NEARER_M`] (the
/// depth is the distance into the area, and negative outside it): a ford, a bridge's approach and a road along a shore are
/// where they were drawn, and moving out of the water is always allowed. Members that are water lines never are, and so are
/// lines the solve did not change: every point of such a line is a point of its drawn line (`samples_of` keeps the points of the
/// line), so it stands exactly as deep as it was drawn and none of them is deeper.
#[must_use]
pub fn water_intrusions(
    members: &[Member],
    solved: &[Vec<Pt>],
    areas: &[Obstacle],
) -> Vec<(usize, Vec<Pt>)> {
    let near = Areas::of(areas);
    let widest = areas
        .iter()
        .map(|area| length(area.margin_m))
        .fold(0.0, f64::max);
    let mut out: Vec<(usize, Vec<Pt>)> = Vec::new();
    for (i, (member, line)) in members.iter().zip(solved).enumerate() {
        if member.kind == Kind::Water || *line == member.line {
            continue;
        }
        let mut wet: Vec<Pt> = Vec::new();
        // a metre more than any margin, so that rounding leaves no area out
        for area in near.beside(line, widest + 1.0) {
            let now = points_in(line, area);
            if now.is_empty() {
                continue;
            }
            let drawn = samples_of(&member.line);
            wet.extend(now.into_iter().filter(|p| {
                let reach = |d: &Pt| (d.0 - p.0).hypot(d.1 - p.1);
                let Some(nearest) = drawn.iter().map(reach).min_by(f64::total_cmp) else {
                    // a member without a drawn line stood nowhere
                    return true;
                };
                // the deepest the drawing stands within a few metres of where the point is: the point at the edge of a pond
                // the drawn road leaves is where the road was
                let was = drawn
                    .iter()
                    .filter(|d| reach(d) <= nearest + DRAWN_LOOK_M)
                    .map(|d| depth_at(area, *d))
                    .fold(f64::INFINITY, f64::min);
                depth_at(area, *p) < was - NEARER_M
            }));
        }
        if !wet.is_empty() {
            out.push((i, wet));
        }
    }
    out
}

/// The length of line over which [`folds`] adds up how far a line turns, in metres: two steps of the solve.
const FOLD_WINDOW_M: f64 = 2.0 * STEP_M;

/// How far a line may turn within [`FOLD_WINDOW_M`] before it is a knot, in degrees: a road at the tightest arc of any family
/// (10 m) turns 46 degrees over that length, the 4.5 m tip of a drawn hairpin 102; a line that turns back and back again in it
/// turns 360 and more.
const FOLD_TURN_DEG: f64 = 225.0;

/// How much more than its drawn line a moved line has to turn to fold, in degrees: what the solve's sampling and a move to the
/// inside of a bend may add.
const FOLD_SHARPER_DEG: f64 = 90.0;

/// The vertices of `line` other than its ends, as how far along the line each lies and how far the line turns there, in
/// metres and degrees; a point at the place of the one before it is no vertex.
fn vertex_turns(line: &[Pt]) -> Vec<(f64, f64, Pt)> {
    let mut points: Vec<Pt> = Vec::with_capacity(line.len());
    for &p in line {
        if points
            .last()
            .is_none_or(|last: &Pt| (p.0 - last.0).hypot(p.1 - last.1) > 1e-6)
        {
            points.push(p);
        }
    }
    let mut out: Vec<(f64, f64, Pt)> = Vec::new();
    let mut along = 0.0;
    for three in points.windows(3) {
        let &[from, at, to] = three else {
            continue;
        };
        let come = (at.0 - from.0, at.1 - from.1);
        let go = (to.0 - at.0, to.1 - at.1);
        along += come.0.hypot(come.1);
        let norm = come.0.hypot(come.1) * go.0.hypot(go.1);
        if norm.is_finite() && norm > 0.0 {
            let turn = ((come.0 * go.0 + come.1 * go.1) / norm)
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees();
            out.push((along, turn, at));
        }
    }
    out
}

/// A knot of a moved line ([`folds`]): its sharpest vertex and how far the line turns within the 8 m it is measured over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fold {
    /// The sharpest vertex of the knot, in map metres.
    pub at: Pt,
    /// How far the line turns within 8 m from the first vertex of the knot, in degrees.
    pub turn_deg: f64,
}

/// The places where a member's `solved` line folds back on itself where its drawn line does not (plan Task 16, part B3a), by
/// member index, in the order of the lines. A line folds where it turns by more than 225 degrees within 8 m of its length
/// (two steps of the solve), and by 90 degrees more than the drawn line turns within that length on either side of the place
/// of it nearest; each is given by its sharpest vertex and its turn. No piece of a road follows a knot:
/// the placement runs the road off its line (road 591438390 of the Berchtesgaden map went 120 m off it, onto a bridge and into
/// the water). The solve makes one where it moves one leg of a hairpin onto the other: the two legs of one member are no
/// neighbours of each other. Water lines that may not move and lines the solve did not change are never looked at.
#[must_use]
pub fn folds(members: &[Member], solved: &[Vec<Pt>]) -> Vec<(usize, Vec<Fold>)> {
    let mut out: Vec<(usize, Vec<Fold>)> = Vec::new();
    for (i, (member, line)) in members.iter().zip(solved).enumerate() {
        if (member.kind == Kind::Water && !member.free) || *line == member.line {
            continue;
        }
        let turns = vertex_turns(line);
        let drawn = vertex_turns(&member.line);
        let mut found: Vec<Fold> = Vec::new();
        for (k, &(from, _, _)) in turns.iter().enumerate() {
            let window = turns
                .get(k..)
                .unwrap_or_default()
                .iter()
                .take_while(|(along, _, _)| *along <= from + FOLD_WINDOW_M);
            let (total, sharpest) = window.fold(
                (0.0, None::<(f64, Pt)>),
                |(total, sharpest), &(_, turn, at)| {
                    let sharpest = match sharpest {
                        Some((most, _)) if most >= turn => sharpest,
                        _ => Some((turn, at)),
                    };
                    (total + turn, sharpest)
                },
            );
            let Some((_, at)) = sharpest else {
                continue;
            };
            if total <= FOLD_TURN_DEG {
                continue;
            }
            let near = crate::rail::along_line(&member.line, at);
            let drawn_total: f64 = drawn
                .iter()
                .filter(|(along, _, _)| (along - near).abs() <= FOLD_WINDOW_M)
                .map(|(_, turn, _)| turn)
                .sum();
            if total > drawn_total + FOLD_SHARPER_DEG && !found.iter().any(|fold| fold.at == at) {
                found.push(Fold {
                    at,
                    turn_deg: total,
                });
            }
        }
        if !found.is_empty() {
            out.push((i, found));
        }
    }
    out
}

/// Water areas (or other obstacles) with their boxes, to find the ones near a group or a line without asking every one.
#[derive(Debug)]
pub struct Areas<'a> {
    all: &'a [Obstacle],
    boxes: Boxes,
}

impl<'a> Areas<'a> {
    /// `all`, with their boxes.
    #[must_use]
    pub fn of(all: &'a [Obstacle]) -> Areas<'a> {
        let boxes = Boxes::of(all.iter().map(|obstacle| obstacle.outline.as_slice()));
        Areas { all, boxes }
    }

    /// The obstacles whose box comes within `reach` metres of the box of the lines of `members`: what a group has to test
    /// its solves against. A line that passes a pond between two far-apart vertices is inside the box all the same.
    #[must_use]
    pub fn near(&self, members: &[Member], reach: f64) -> Vec<Obstacle> {
        let lines: Vec<Pt> = members.iter().flat_map(|m| &m.line).copied().collect();
        self.beside(&lines, length(reach)).cloned().collect()
    }

    /// The obstacles whose box comes within `reach` metres of the box of `line`, in their order.
    fn beside(&self, line: &[Pt], reach: f64) -> impl Iterator<Item = &'a Obstacle> + use<'a> {
        let all = self.all;
        let near = self.boxes.near(bounds_of(line, reach));
        near.into_iter().filter_map(move |k| all.get(k))
    }
}

/// The `obstacles` near `members` ([`Areas::near`]), for one look at them.
#[must_use]
pub fn obstacles_near(members: &[Member], obstacles: &[Obstacle], reach: f64) -> Vec<Obstacle> {
    Areas::of(obstacles).near(members, reach)
}

/// `value` as a length of the model: a finite, non-negative number, and 0.0 for anything else.
fn length(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// A place where two members are no neighbours (spec 5.2, 5.4): the place itself and how far the zone reaches along each of
/// the two members from it, in metres.
#[derive(Debug, Clone, Copy)]
struct Zone {
    /// The place of the zone, in map metres: the shared end of a meet, or the point of a crossing.
    at: Pt,
    /// How far the zone reaches along `a`, the member the pair was given first, in metres.
    along_a: f64,
    /// How far it reaches along `b`, in metres.
    along_b: f64,
}

impl Zone {
    /// Whether `at`, on the member the pair was given first, lies inside this zone.
    fn holds_a(&self, at: Pt) -> bool {
        dist(self.at, at) <= self.along_a
    }

    /// Whether `at`, on the member the pair was given second, lies inside this zone.
    fn holds_b(&self, at: Pt) -> bool {
        dist(self.at, at) <= self.along_b
    }
}

/// The places where `a` and `b` are no neighbours at all (spec 5.2, 5.4), each with how far it reaches along `a` and along
/// `b` in metres: the **meets** (an end the two share, as far as the room they need there) and the **crossing zones** (as long
/// as the crossing angle needs).
///
/// A crossing zone ends where `a`'s centre line is its room away from `b`'s edge ([`zone_reach`]); where the lines meet at
/// less than the angle of a crossing they run along each other and there is no zone (rulings R59 and R61). The room it takes
/// is the one on level ground: a crossing zone is the block, the culvert or the bridge, and it does not grow with the slope of
/// the ground around it.
///
/// A meet zone follows the arms of the junction outwards from the node ([`meet_reach`]) and its room takes the slope of
/// `ground` where it is known: the arms of a junction that climbs keep their room for longer than the ones of a junction on
/// level ground.
fn zones_between(
    a: &Member,
    walk_a: &Walk,
    b: &Member,
    walk_b: &Walk,
    ground: Option<&Ground<'_>>,
) -> Vec<Zone> {
    let mut out: Vec<Zone> = meets(a, b)
        .into_iter()
        .map(|place| Zone {
            at: place,
            along_a: meet_reach(a, walk_a, place, b, walk_b, ground),
            along_b: meet_reach(b, walk_b, place, a, walk_a, ground),
        })
        .collect();
    // a second contact: an end that stands within the room of the other's line without a shared node
    for (place, room_m) in second_contacts(a, walk_a, b, walk_b) {
        if out.iter().any(|zone| dist(zone.at, place) <= MEET_M) {
            continue;
        }
        let reach = room_m.min(MEET_REACH_MAX_M);
        out.push(Zone {
            at: place,
            along_a: reach,
            along_b: reach,
        });
    }
    let neighbour = Neighbour {
        line: b.line.clone(),
        half_width: length(b.half_m),
        ends: [false, false],
    };
    let samples: Vec<Pt> = walk_a.samples.iter().map(|s| s.at).collect();
    for q in lines_cross_at(&a.line, &b.line) {
        if let Some(reach) = crossing_reach(a, walk_a, b, walk_b, q, &samples, &neighbour) {
            out.push(Zone {
                at: q,
                along_a: reach,
                along_b: reach,
            });
        }
    }
    // the zones of crossings of the lines the two go on into
    let marked = |member: &Member, partner: &Member| {
        member
            .crossing_zones
            .iter()
            .filter(|zone| zone.partner == partner.id)
            .map(|zone| Zone {
                at: zone.at,
                along_a: zone.reach_m,
                along_b: zone.reach_m,
            })
            .collect::<Vec<_>>()
    };
    out.extend(marked(a, b));
    out.extend(marked(b, a));
    out
}

/// How far from the crossing of `a` and `b` at `q` the two are no neighbours, in metres: up to where `a`'s centre line is its
/// room away from `b`'s edge; `None` where the lines meet at less than the angle of a crossing.
fn crossing_reach(
    a: &Member,
    walk_a: &Walk,
    b: &Member,
    walk_b: &Walk,
    q: Pt,
    samples: &[Pt],
    neighbour: &Neighbour,
) -> Option<f64> {
    let (_, there) = nearest_sample(walk_b, q)?;
    let (_, here) = nearest_sample(walk_a, q)?;
    let left = left_of(here.dir, here.at, q);
    let (side_b, _) = sides(left);
    let clearance = (room(a, here.along_m, b, there.along_m, left, 0.0)
        - b.half_at(there.along_m, side_b))
    .max(0.0);
    zone_reach(
        q,
        samples,
        neighbour,
        clearance,
        nearest_segment(q, &b.line),
    )
}

/// Gives the zone of a crossing of a road or a railway with a reach to the members that go on from either of the two through
/// a node within that zone, and to the reaches beside a culvert: where a line is split at the node of a bridge, a junction or
/// a culvert, the piece past the node is otherwise measured as if it ran along the line it has just crossed.
///
/// Only the reaches of the flow network ([`Member::reach`]) are looked at. The zones are written to the members
/// ([`Member::crossing_zones`]) and hold for every later measurement of copies of them.
pub fn mark_crossing_zones(members: &mut [Member]) {
    let walks = walks_of(members);
    let mut at_node: BTreeMap<(bool, i64), Vec<usize>> = BTreeMap::new();
    for (i, member) in members.iter().enumerate() {
        for node in member.nodes.into_iter().filter(|&node| node != NO_NODE) {
            at_node
                .entry((member.kind == Kind::Water, node))
                .or_default()
                .push(i);
        }
    }
    // the members that go on from `start` through a node within `reach` of `q`, and through every culvert at once
    let onward = |start: usize, q: Pt, reach: f64| -> BTreeSet<usize> {
        let mut found: BTreeSet<usize> = [start].into_iter().collect();
        let mut queue = vec![start];
        while let Some(i) = queue.pop() {
            let Some(member) = members.get(i) else {
                continue;
            };
            for (end, node) in [member.line.first(), member.line.last()]
                .into_iter()
                .zip(member.nodes)
            {
                if node == NO_NODE
                    || !(member.culvert || end.is_some_and(|&end| dist(end, q) <= reach))
                {
                    continue;
                }
                for &j in at_node
                    .get(&(member.kind == Kind::Water, node))
                    .into_iter()
                    .flatten()
                {
                    if found.insert(j) {
                        queue.push(j);
                    }
                }
            }
        }
        found
    };
    let boxes = Boxes::of(members.iter().map(|m| m.line.as_slice()));
    let mut marks: Vec<(usize, CrossingZone)> = Vec::new();
    for (w, (water, walk_w)) in members.iter().zip(&walks).enumerate() {
        if water.kind != Kind::Water || !(water.reach || water.culvert) {
            continue;
        }
        // a culvert takes no room, but the zone of its crossing is as wide as its channel's
        let channel = Member {
            culvert: false,
            ..water.clone()
        };
        let neighbour = Neighbour {
            line: channel.line.clone(),
            half_width: length(channel.half_m),
            ends: [false, false],
        };
        for i in boxes.near(bounds_of(&water.line, 0.0)) {
            let Some((land, walk)) = members.get(i).zip(walks.get(i)) else {
                continue;
            };
            if land.kind == Kind::Water || land.trackbed {
                continue;
            }
            let crossings = lines_cross_at(&land.line, &water.line);
            if crossings.is_empty() {
                continue;
            }
            let samples: Vec<Pt> = walk.samples.iter().map(|s| s.at).collect();
            for q in crossings {
                let Some(reach_m) =
                    crossing_reach(land, walk, &channel, walk_w, q, &samples, &neighbour)
                else {
                    continue;
                };
                for j in onward(i, q, reach_m) {
                    for v in onward(w, q, reach_m) {
                        if let Some(other) = members.get(v) {
                            marks.push((
                                j,
                                CrossingZone {
                                    at: q,
                                    partner: other.id.clone(),
                                    reach_m,
                                },
                            ));
                        }
                    }
                }
            }
        }
    }
    for (j, zone) in marks {
        if let Some(member) = members.get_mut(j)
            && !member.crossing_zones.contains(&zone)
        {
            member.crossing_zones.push(zone);
        }
    }
}

/// How far from `place` the meet zone reaches along `walk`, in metres: the arm is walked outwards from the meet and the zone
/// ends at the first sample that has the room the pair needs there — the room [`between`] takes, with the slope of `ground`
/// and the larger of the two orders — or at [`MEET_REACH_MAX_M`] where the arms are still closer than their room that far out.
fn meet_reach(
    member: &Member,
    walk: &Walk,
    place: Pt,
    other: &Member,
    other_walk: &Walk,
    ground: Option<&Ground<'_>>,
) -> f64 {
    let Some((first, last)) = walk.samples.first().zip(walk.samples.last()) else {
        return 0.0;
    };
    // the place is an end of both members, so the arm runs from the end it is at inwards
    let from_start = dist(first.at, place) <= dist(last.at, place);
    let mut reach = 0.0;
    for k in 0..walk.samples.len() {
        let index = if from_start {
            k
        } else {
            walk.samples.len() - 1 - k
        };
        let Some(sample) = walk.samples.get(index) else {
            break;
        };
        let away = dist(sample.at, place);
        if away <= MEET_M {
            continue;
        }
        if away > MEET_REACH_MAX_M {
            return MEET_REACH_MAX_M;
        }
        let Some((foot, d)) = nearest(sample.at, &other.line) else {
            break;
        };
        let along_other = nearest_sample(other_walk, foot).map_or(0.0, |(_, s)| s.along_m);
        // the first sample that has its room ends the zone: past it the two are lines that run beside each other
        if between(member, sample, other, along_other, foot, d, ground).is_none() {
            break;
        }
        reach = away;
    }
    reach
}

/// The two ends of a member: its end points and the node ids there ([`NO_NODE`] where it has none).
fn ends(member: &Member) -> [(Option<Pt>, i64); 2] {
    let [first, last] = member.nodes;
    [
        (member.line.first().copied(), first),
        (member.line.last().copied(), last),
    ]
}

/// The ends of two members of the same kind that stand within the room of each other's line without a shared node (the
/// plan's second-contacts ruling), each with the room it needs there: an end that lies on the other's line — a T whose arms
/// carry no node id — and two ends a few metres apart in a junction cluster, which OpenStreetMap left without the node they
/// should share. The room is the larger of the two figures the pair gives, on level ground.
///
/// Two stretches of track are no corridor pair at all (see the module doc), and an end of a road at a track is a crossing,
/// a culvert or a bridge (spec 5.4) and not the arm of a junction: the zone of the crossing is the one it has. So only two
/// members of the same kind, road and road or water and water, have a second contact.
///
/// The zone is as wide as the room the pair needs there and no wider than [`MEET_REACH_MAX_M`]: an end within that of its
/// neighbour has no room to make, while the lines beside it that really run along each other are measured as they are.
fn second_contacts(a: &Member, walk_a: &Walk, b: &Member, walk_b: &Walk) -> Vec<(Pt, f64)> {
    if a.kind != b.kind || a.kind == Kind::Rail {
        return Vec::new();
    }
    let mut out: Vec<(Pt, f64)> = Vec::new();
    for (member, walk, other, other_walk) in [(a, walk_a, b, walk_b), (b, walk_b, a, walk_a)] {
        for end in [walk.samples.first(), walk.samples.last()]
            .into_iter()
            .flatten()
        {
            let Some((foot, d)) = nearest(end.at, &other.line) else {
                continue;
            };
            let Some((_, there)) = nearest_sample(other_walk, foot) else {
                continue;
            };
            let left = left_of(end.dir, end.at, foot);
            let need = room(member, end.along_m, other, there.along_m, left, 0.0).max(room(
                other,
                there.along_m,
                member,
                end.along_m,
                !left,
                0.0,
            ));
            if d > need + SHORT_TOLERANCE_M {
                continue;
            }
            if out.iter().any(|(place, _)| dist(*place, end.at) <= MEET_M) {
                continue;
            }
            out.push((end.at, need));
        }
    }
    out
}

/// The places where two members meet: an end of both, at the same node id (neither [`NO_NODE`]) or at the same place
/// (within [`MEET_M`]). Two arms of a junction are no neighbours: the node holds them and their room to each other is not
/// theirs to make (spec 5.4).
fn meets(a: &Member, b: &Member) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for (pa, na) in ends(a) {
        for (pb, nb) in ends(b) {
            let (Some(pa), Some(pb)) = (pa, pb) else {
                continue;
            };
            let shared = (na != NO_NODE && na == nb) || dist(pa, pb) <= MEET_M;
            if shared && !out.iter().any(|q| dist(*q, pa) <= MEET_M) {
                out.push(pa);
            }
        }
    }
    out
}

/// The sample of `walk` nearest to `at` and its index, if the walk has any.
fn nearest_sample(walk: &Walk, at: Pt) -> Option<(usize, &Sample)> {
    let (k, ..) = nearest_place(at, walk.samples.iter().map(|sample| sample.at))?;
    walk.samples.get(k).map(|sample| (k, sample))
}

/// The furthest the room of a member reaches, in metres: the widest member's half width and margin twice over plus the most a
/// slope between two of them adds, or as much plus the deepest obstacle margin. No sample is measured against anything
/// further away than this.
fn reach_m(members: &[Member], obstacles: &[Obstacle]) -> f64 {
    let widest = members
        .iter()
        .map(|m| {
            let extras: f64 = m.extras.iter().map(|extra| length(extra.half_m)).sum();
            length(m.half_m) + extras + length(m.margin_m)
        })
        .fold(0.0, f64::max);
    let berm = obstacles
        .iter()
        .map(|o| length(o.margin_m))
        .fold(0.0, f64::max);
    (2.0 * widest + SLOPE_ROOM_REACH_M)
        .max(widest + berm)
        .max(STEP_M)
}

/// A run being grown sample by sample: the worst sample so far and what the run holds in all.
#[derive(Debug, Default)]
struct Running {
    short_m: f64,
    at: Pt,
    gap_m: f64,
    length_m: f64,
    summed_m2: f64,
    /// Where the run starts along the line of its member, in metres: `None` until its first sample.
    from_m: Option<f64>,
    /// Where its last sample ended along that line, in metres.
    to_m: f64,
}

impl Running {
    /// Adds a short sample: `short_m` short, at `at`, `along_m` metres along the line of the run's member, with a gap of
    /// `gap_m` from edge to edge, over `length_m` of line.
    fn add(&mut self, short_m: f64, at: Pt, gap_m: f64, length_m: f64, along_m: f64) {
        if short_m > self.short_m {
            self.short_m = short_m;
            self.at = at;
            self.gap_m = gap_m;
        }
        let half = length_m / 2.0;
        if self.from_m.is_none() {
            self.from_m = Some(along_m - half);
        }
        self.to_m = along_m + half;
        self.length_m += length_m;
        self.summed_m2 += short_m * length_m;
    }

    /// The run of `a` against `b` this grew.
    fn finish(self, a: usize, b: usize) -> Run {
        Run {
            a,
            b,
            at: self.at,
            length_m: self.length_m,
            from_m: self.from_m.unwrap_or_default(),
            to_m: self.to_m,
            gap_m: self.gap_m,
            short_m: self.short_m,
            summed_m2: self.summed_m2,
        }
    }
}

/// What a segment in the [`Index`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    /// A member, by its index.
    Member(usize),
    /// An obstacle, by its index.
    Obstacle(usize),
}

/// One segment of a member's line or of an obstacle's outline, in the spatial index.
#[derive(Debug, Clone, Copy)]
struct Seg {
    owner: Owner,
    from: Pt,
    to: Pt,
    /// The length along the owner's line at `from`, in metres: what the length along the line at a point found on the
    /// segment is counted from.
    along_from: f64,
}

impl RTreeObject for Seg {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> AABB<[f64; 2]> {
        AABB::from_corners(
            [self.from.0.min(self.to.0), self.from.1.min(self.to.1)],
            [self.from.0.max(self.to.0), self.from.1.max(self.to.1)],
        )
    }
}

impl PointDistance for Seg {
    fn distance_2(&self, point: &[f64; 2]) -> f64 {
        let [x, y] = *point;
        nearest((x, y), &[self.from, self.to]).map_or(f64::INFINITY, |(_, d)| d * d)
    }
}

/// The segments of every member's line and every obstacle's outline, in an R*-tree: what a sample finds the lines near it
/// with, so that no line is compared with every other line of the map.
#[derive(Debug)]
struct Index {
    tree: RTree<Seg>,
}

impl Index {
    /// The index of `members` and `obstacles`: every segment of every line, in one tree.
    fn of(members: &[Member], obstacles: &[Obstacle]) -> Index {
        let segments_of = |line: &[Pt], owner: Owner, out: &mut Vec<Seg>| {
            let mut along = 0.0;
            for w in line.windows(2) {
                let [from, to] = w else { continue };
                out.push(Seg {
                    owner,
                    from: *from,
                    to: *to,
                    along_from: along,
                });
                along += dist(*from, *to);
            }
        };
        let mut segs: Vec<Seg> = Vec::new();
        for (i, member) in members.iter().enumerate() {
            segments_of(&member.line, Owner::Member(i), &mut segs);
        }
        for (o, obstacle) in obstacles.iter().enumerate() {
            segments_of(&obstacle.outline, Owner::Obstacle(o), &mut segs);
        }
        Index {
            tree: RTree::bulk_load(segs),
        }
    }

    /// The nearest point of every member and of every obstacle within `radius` metres of `at`, in the order of the members
    /// and then the obstacles: what the point is, how far away it is and how far along its owner's line it lies.
    ///
    /// A line that comes within the radius is found, because the nearest point of it is then on a segment the tree holds.
    fn nearest_each(&self, at: Pt, radius: f64) -> Vec<(Owner, Pt, f64, f64)> {
        // a handful of lines at most is near a place: a list is quicker than a map
        let mut best: Vec<(Owner, Pt, f64, f64)> = Vec::new();
        for seg in self
            .tree
            .locate_within_distance([at.0, at.1], radius * radius)
        {
            let Some((foot, d)) = nearest(at, &[seg.from, seg.to]) else {
                continue;
            };
            let known = best.iter_mut().find(|(owner, ..)| *owner == seg.owner);
            // only what is nearer for sure takes the place of what was found first
            if known
                .as_ref()
                .is_some_and(|known| d.total_cmp(&known.2).is_ge())
            {
                continue;
            }
            let found = (seg.owner, foot, d, seg.along_from + dist(seg.from, foot));
            match known {
                Some(known) => *known = found,
                None => best.push(found),
            }
        }
        best.sort_unstable_by_key(|(owner, ..)| *owner);
        best
    }
}
