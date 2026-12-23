// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the poles stand (design 5.2, 5.3): the sites of the lines become poles of the game's models, clear of what
//! is built, joined by spans.

mod plan;
mod reseat;
mod search;

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, TAU};

use super::LineClass;
use super::lines::{CourseSegment, PowerLine};
use super::models::{Attachment, HV_TOWER, LineAxis, PoleModel, WOOD5, WOOD5_END, pole_model};
use crate::heightmap::Heightmap;
use crate::objects::ObjectId;
use crate::surround::Surroundings;
pub(in crate::power) use plan::JOINT_ENDS_MAX;
use plan::{Plan, Planned, Run, Stop};
pub(in crate::power) use plan::{arms_swapped, other_arm};
pub(in crate::power) use reseat::{Places, face};
use search::Field;

type Point = (f64, f64);

/// The spans of a line of each class while its poles are placed (design 5.3); the margins are rounding.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// A pole is dropped without trying longer spans if that joins its neighbours within this, and a move keeps
    /// the spans at it where there is room.
    wanted_m: f64,
    /// The longest span that a move or dropping a pole may make, where nothing else helps.
    joined_m: f64,
    /// The most steps of 1 m a pole may move along its line.
    along_steps: u32,
}

fn limits(class: LineClass) -> Limits {
    match class {
        LineClass::Minor => Limits {
            wanted_m: 90.0 + 1e-6,
            joined_m: 126.0 + 1e-6,
            along_steps: 60,
        },
        LineClass::High => Limits {
            wanted_m: 300.0 + 1e-6,
            joined_m: 300.0 + 1e-6,
            along_steps: 100,
        },
    }
}

/// The models of the poles of a line that runs through, and of its end.
fn models_of(class: LineClass) -> (&'static PoleModel, &'static PoleModel) {
    match class {
        LineClass::Minor => (&WOOD5, &WOOD5_END),
        LineClass::High => (&HV_TOWER, &HV_TOWER),
    }
}

/// The yaw of a pole of `model` whose z axis would head `heading`: a model whose x axis runs along the line is a
/// quarter turn off.
fn yaw_of(model: &PoleModel, heading: f64) -> f64 {
    match model.line_axis {
        LineAxis::X => (heading - FRAC_PI_2).rem_euclid(TAU),
        LineAxis::Z => heading,
    }
}

/// A pole that moved this far counts as moved.
const MOVED_M: f64 = 0.01;

/// A pole of a line as it stands on the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Pole {
    /// Names the pole for the user's edits.
    pub id: ObjectId,
    /// Where it stands, in map metres.
    pub at: (f64, f64),
    /// The heading of the model's z axis, in radians clockwise from north.
    pub yaw: f64,
    /// The game path of the model.
    pub model: String,
    /// The class of its line.
    pub class: LineClass,
    /// The terrain height the foot stands on.
    pub foot_m: f64,
    /// Added to divide a long span.
    pub added: bool,
    /// It does not stand where the line has it.
    pub moved: bool,
    /// The pole that lines share at a joint: it stays where it is and keeps its model.
    pub joint: bool,
}

/// Which arm of a pole a span hangs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    /// The arm of a through or end pole, and the upper arm of a joint pole.
    Main,
    /// The lower arm of a joint pole, its +x side.
    LowerPlus,
    /// The lower arm of a joint pole, its -x side.
    LowerMinus,
}

/// The wires between two poles.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    /// The pole (index into [`PowerNet::poles`]) and arm the span starts at.
    pub from: (usize, Arm),
    /// The pole and arm it ends at.
    pub to: (usize, Arm),
    /// The class of the line.
    pub class: LineClass,
    /// The way of the line.
    pub way: i64,
    /// Whether the span gets wires.
    pub wired: bool,
}

/// A place where a line could not be built.
#[derive(Debug, Clone, PartialEq)]
pub struct Interruption {
    /// The way of the line.
    pub way: i64,
    /// The first place that got no pole, in map metres.
    pub at: (f64, f64),
}

/// A joint where more line ends of high voltage meet than are built.
#[derive(Debug, Clone, PartialEq)]
pub struct Crowded {
    /// The joint, in map metres.
    pub at: (f64, f64),
    /// The ways of the lines that are not built there, in id order.
    pub ways: Vec<i64>,
}

/// The poles and spans of all lines.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PowerNet {
    /// The poles.
    pub poles: Vec<Pole>,
    /// The spans between them.
    pub spans: Vec<Span>,
    /// Where lines end because a pole found no place.
    pub interruptions: Vec<Interruption>,
    /// The joints where lines are not built because too many meet.
    pub crowded: Vec<Crowded>,
    /// The poles the lines asked for that were not placed.
    pub dropped: usize,
    /// The OpenStreetMap courses of all lines, built or not (sorted).
    pub courses: Vec<Course>,
    /// The node of each joint pole: where its lines meet, wherever the pole itself stands.
    pub joints: BTreeMap<ObjectId, (f64, f64)>,
}

/// The OpenStreetMap course of a line.
#[derive(Debug, Clone, PartialEq)]
pub struct Course {
    /// The way of the line, as [`Span::way`] has it.
    pub way: i64,
    /// The class of the line.
    pub class: LineClass,
    /// Its straight pieces in order.
    pub segments: Vec<CourseSegment>,
    /// The ways drawn over pieces of it, as [`PowerLine::doubled`] has them.
    pub doubled: Vec<(usize, i64)>,
}

/// What the poles are placed on.
#[derive(Debug, Clone, Copy)]
pub struct PoleGround<'a> {
    /// What is built on the map.
    pub surroundings: &'a Surroundings,
    /// The final terrain.
    pub heightmap: &'a Heightmap,
    /// The side of the map in map metres.
    pub map_size_m: f64,
    /// The horizontal scale of the map.
    pub scale_h: f64,
}

/// The point of the model (x, up, z) in the world (east, up, north), for a pole with its centre at `centre` and
/// heading `yaw` (the layout of `objects::piece_transform`).
fn model_to_world(centre: [f64; 3], yaw: f64, local: [f64; 3]) -> [f64; 3] {
    let (sin, cos) = yaw.sin_cos();
    let [east, up, north] = centre;
    let [x, y, z] = local;
    [east + x * cos + z * sin, up + y, north - x * sin + z * cos]
}

impl Pole {
    /// The conductors of `arm` for a span that leaves towards `toward` (map metres), in the world (east, up,
    /// north), in the order of the table; `None` for a model that is not in the table or has no such arm.
    #[must_use]
    pub fn conductors(&self, arm: Arm, toward: (f64, f64)) -> Option<Vec<[f64; 3]>> {
        let points = self.rows(arm, toward)?;
        Some(points.into_iter().map(|(_, point)| point).collect())
    }

    /// [`Pole::conductors`], each with its row.
    pub(in crate::power) fn rows(&self, arm: Arm, toward: Point) -> Option<Vec<(u8, [f64; 3])>> {
        let model = pole_model(&self.model)?;
        let local: Vec<(u8, [f64; 3])> = match arm {
            Arm::Main => {
                let (sin, cos) = self.yaw.sin_cos();
                // the line axis in the world (east, north)
                let (east, north) = match model.line_axis {
                    LineAxis::X => (cos, -sin),
                    LineAxis::Z => (sin, cos),
                };
                let ahead = (toward.0 - self.at.0) * east + (toward.1 - self.at.1) * north >= 0.0;
                let side = |a: &Attachment| (a.row, if ahead { a.front } else { a.back });
                model.main.iter().map(side).collect()
            }
            Arm::LowerPlus => model.lower?.map(|point| (0, point)).to_vec(),
            Arm::LowerMinus => model.lower?.map(|[x, up, z]| (0, [-x, up, z])).to_vec(),
        };
        let centre = [self.at.0, self.foot_m + model.half_height_m, self.at.1];
        Some(
            local
                .into_iter()
                .map(|(row, point)| (row, model_to_world(centre, self.yaw, point)))
                .collect(),
        )
    }
}

/// The lowest terrain under the four corners of the base and the centre.
fn foot(heightmap: &Heightmap, at: Point, yaw: f64, model: &PoleModel) -> f64 {
    let half = model.half_base_m;
    [
        (-1.0, -1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (1.0, 1.0),
        (0.0, 0.0),
    ]
    .into_iter()
    .map(|(x, z)| {
        let [east, _, north] = model_to_world([at.0, 0.0, at.1], yaw, [x * half, 0.0, z * half]);
        heightmap.sample_game(east, north)
    })
    .fold(f64::INFINITY, f64::min)
}

fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn unit(from: Point, to: Point) -> Option<Point> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    (length.is_finite() && length > 1e-9).then(|| (dx / length, dy / length))
}

/// The stops of a run, with the indices wrapped around for a ring.
fn step(index: usize, forward: bool, count: usize, ring: bool) -> Option<usize> {
    if ring {
        (count > 0).then(|| (index + if forward { 1 } else { count - 1 }) % count)
    } else if forward {
        (index + 1 < count).then_some(index + 1)
    } else {
        index.checked_sub(1)
    }
}

/// The links of one run: which pairs of stops are wired, and the places where it is interrupted.
struct Linked {
    pairs: Vec<(usize, usize)>,
    interrupted: Vec<Point>,
}

/// The pole of stop `i`.
fn planned<'a>(run: &Run, plan: &'a Plan, i: usize) -> Option<&'a Planned> {
    run.stops.get(i).and_then(|s| plan.nodes.get(s.node))
}

/// Where stop `i` stands.
fn standing(run: &Run, plan: &Plan, i: usize) -> Option<Point> {
    planned(run, plan, i).and_then(|n| n.placed)
}

/// The stops that stand next to stop `i`, over those that only join spans: not across a cut.
fn wired_to(run: &Run, plan: &Plan, cut: &[bool], i: usize) -> Vec<usize> {
    let count = run.stops.len();
    [false, true]
        .into_iter()
        .filter_map(|forward| {
            let mut here = i;
            for _ in 0..count {
                here = step(here, forward, count, run.ring)?;
                if cut.get(here) == Some(&true) {
                    return None;
                }
                if standing(run, plan, here).is_some() {
                    return (here != i).then_some(here);
                }
            }
            None
        })
        .collect()
}

/// Makes the pole of stop `i` an end pole; false if it finds no place as one.
fn end_pole(run: &Run, plan: &mut Plan, field: &mut Field, cut: &[bool], i: usize) -> bool {
    let Some(&stop) = run.stops.get(i) else {
        return false;
    };
    let mut others: Vec<usize> = wired_to(run, plan, cut, i)
        .into_iter()
        .filter_map(|j| run.stops.get(j).map(|s| s.node))
        .collect();
    // a joint pole is wired to other lines as well
    if plan.nodes.get(stop.node).is_some_and(|n| n.joint.is_some()) {
        others.extend(
            field
                .adjacent(stop.node)
                .iter()
                .filter(|&&m| run.stops.iter().all(|s| s.node != m)),
        );
    }
    field.make_end(plan, stop.node, &others)
}

/// The gap around the stop `start` without a pole, and the stops with one before and after it.
fn gap_around(
    run: &Run,
    plan: &Plan,
    visited: &mut [bool],
    start: usize,
) -> (Vec<usize>, [Option<usize>; 2]) {
    let count = run.stops.len();
    let mut gap = vec![start];
    if let Some(seen) = visited.get_mut(start) {
        *seen = true;
    }
    let ends = [false, true].map(|forward| {
        let mut here = start;
        while let Some(next) = step(here, forward, count, run.ring) {
            if standing(run, plan, next).is_some() {
                return Some(next);
            }
            if visited.get(next) != Some(&false) {
                break;
            }
            if let Some(seen) = visited.get_mut(next) {
                *seen = true;
            }
            gap.push(next);
            here = next;
        }
        None
    });
    (gap, ends)
}

/// Moves the poles that were dropped to keep the spans at 90 m, where the poles around them turned out farther
/// apart than that: longer spans by a move come before a longer joined span.
fn refill(run: &Run, plan: &mut Plan, field: &mut Field) {
    let count = run.stops.len();
    // the next stop that stands after each one; only stops already passed are placed below
    let mut after = vec![None; count];
    let mut next = None;
    for i in (0..count).rev() {
        if let Some(slot) = after.get_mut(i) {
            *slot = next;
        }
        if standing(run, plan, i).is_some() {
            next = Some(i);
        }
    }
    // the first that stands, which follows the last one on a ring
    let mut first = next;
    let mut before = (run.ring)
        .then(|| (0..count).rev().find(|&i| standing(run, plan, i).is_some()))
        .flatten();
    for i in 0..count {
        let following = after
            .get(i)
            .copied()
            .flatten()
            .or(first.filter(|_| run.ring));
        if standing(run, plan, i).is_none()
            && planned(run, plan, i).is_some_and(|n| n.droppable)
            && let Some((a, b)) = before.zip(following)
            && a != b
            && let Some((from, to)) = standing(run, plan, a).zip(standing(run, plan, b))
            && distance(from, to) > limits(run.class).wanted_m
        {
            let around: Vec<usize> = [a, b]
                .into_iter()
                .filter_map(|j| run.stops.get(j).map(|s| s.node))
                .collect();
            if let Some(stop) = run.stops.get(i) {
                field.place(plan, stop.node, &around, false);
            }
        }
        if standing(run, plan, i).is_some() {
            before = Some(i);
            first = Some(first.map_or(i, |f| f.min(i)));
        }
    }
}

/// Turns the gaps of a run into joined spans or interruptions. The poles beside an interruption are made end poles;
/// one that finds no place as one is part of the gap.
fn resolve(run: &Run, plan: &mut Plan, field: &mut Field) -> Linked {
    refill(run, plan, field);
    let count = run.stops.len();
    // the stops after which the line is cut: every dead stop of an interruption
    let mut cut = vec![false; count];
    let mut visited = vec![false; count];
    for start in 0..count {
        if standing(run, plan, start).is_some() || visited.get(start) != Some(&false) {
            continue;
        }
        let (gap, [before, after]) = gap_around(run, plan, &mut visited, start);
        let droppable = gap
            .iter()
            .all(|&i| planned(run, plan, i).is_some_and(|n| n.droppable));
        let joined = before
            .zip(after)
            .filter(|(a, b)| a != b)
            .and_then(|(a, b)| standing(run, plan, a).zip(standing(run, plan, b)));
        if droppable && joined.is_some_and(|(a, b)| distance(a, b) <= limits(run.class).joined_m) {
            continue;
        }
        for &i in &gap {
            if let Some(slot) = cut.get_mut(i) {
                *slot = true;
            }
        }
        // the neighbours become ends, walking on while one finds no place
        for (end, forward) in [(before, false), (after, true)] {
            let mut here = end;
            while let Some(i) = here {
                if standing(run, plan, i).is_some() && end_pole(run, plan, field, &cut, i) {
                    break;
                }
                if let Some(slot) = cut.get_mut(i) {
                    *slot = true;
                }
                if let Some(seen) = visited.get_mut(i) {
                    *seen = true;
                }
                here = step(i, forward, count, run.ring).filter(|&n| cut.get(n) == Some(&false));
            }
        }
    }
    // a ring of two poles is one span between two ends
    let left: Vec<usize> = (0..count)
        .filter(|&i| cut.get(i) == Some(&false) && standing(run, plan, i).is_some())
        .collect();
    if run.ring && left.len() == 2 {
        for i in left {
            if !end_pole(run, plan, field, &cut, i)
                && let Some(slot) = cut.get_mut(i)
            {
                *slot = true;
            }
        }
    }
    linked(run, plan, &cut)
}

/// The pairs of placed stops with no cut between them, and one interruption for each group of cut stops.
fn linked(run: &Run, plan: &Plan, cut: &[bool]) -> Linked {
    let count = run.stops.len();
    let node = |i: usize| run.stops.get(i).and_then(|s| plan.nodes.get(s.node));
    let is_cut = |i: usize| cut.get(i) == Some(&true);
    let alive = |i: usize| !is_cut(i) && node(i).is_some_and(|n| n.placed.is_some());
    let mut pairs = Vec::new();
    let mut seen = BTreeSet::new();
    for from in (0..count).filter(|&i| alive(i)) {
        let mut here = from;
        for _ in 0..count {
            let Some(next) = step(here, true, count, run.ring) else {
                break;
            };
            if is_cut(next) {
                break;
            }
            if alive(next) {
                let ends = (run.stops.get(from), run.stops.get(next));
                let (Some(a), Some(b)) = ends else { break };
                if a.node != b.node && seen.insert((a.node.min(b.node), a.node.max(b.node))) {
                    pairs.push((from, next));
                }
                break;
            }
            here = next;
        }
    }
    let interrupted = (0..count)
        .filter(|&i| is_cut(i))
        .filter(|&i| step(i, false, count, run.ring).is_none_or(|p| !is_cut(p)))
        .filter_map(|i| node(i).map(|n| n.at))
        .collect::<Vec<_>>();
    // a ring that is cut everywhere has no first cut stop
    let interrupted = match interrupted.first() {
        None if count > 0 && (0..count).all(is_cut) => node(0).map(|n| n.at).into_iter().collect(),
        _ => interrupted,
    };
    Linked { pairs, interrupted }
}

/// The poles and towers of all lines, placed clear of what is built, and the spans between them (design 5.3). A pole
/// of a small line in the way is moved where both its spans stay at 90 m (91 m for a step to the side), else dropped
/// if that joins its neighbours within 90 m, else moved where its spans stay at 126 m, else dropped if that joins its
/// neighbours within 126 m; only then is the line interrupted. A tower is moved where its spans stay at 300 m (301 m
/// for a step to the side), else dropped if that joins its neighbours within 300 m, else the line is interrupted.
/// The result does not depend on the order of `lines`.
#[must_use]
pub fn place_poles(lines: &[PowerLine], ground: &PoleGround<'_>) -> PowerNet {
    let mut plan = plan::plan(lines);
    let mut field = Field::new(ground);
    field.place_all(&mut plan);
    let runs = std::mem::take(&mut plan.runs);
    let linked: Vec<Linked> = runs
        .iter()
        .map(|run| resolve(run, &mut plan, &mut field))
        .collect();
    let mut net = PowerNet {
        interruptions: plan.interruptions.clone(),
        crowded: plan.crowded.clone(),
        dropped: plan.dropped,
        courses: courses(lines),
        joints: plan
            .nodes
            .iter()
            .filter(|node| node.joint.is_some())
            .map(|node| (node.id.clone(), node.at))
            .collect(),
        ..PowerNet::default()
    };
    // the wires of each pole: the neighbour, and whether the pole is where the span ends
    let mut wired: BTreeMap<usize, Vec<(usize, bool)>> = BTreeMap::new();
    let mut spans = Vec::new();
    for (run, linked) in runs.iter().zip(&linked) {
        net.interruptions.extend(
            linked
                .interrupted
                .iter()
                .map(|&at| Interruption { way: run.way, at }),
        );
        for &(a, b) in &linked.pairs {
            let (Some(a), Some(b)) = (run.stops.get(a), run.stops.get(b)) else {
                continue;
            };
            wired.entry(a.node).or_default().push((b.node, false));
            wired.entry(b.node).or_default().push((a.node, true));
            spans.push((*a, *b, run.way, run.class));
        }
    }
    let joint_yaws = face_joints(&plan, &mut spans);
    let mut index: BTreeMap<usize, usize> = BTreeMap::new();
    for (n, node) in plan.nodes.iter().enumerate() {
        let (Some(place), Some(wires_here)) = (node.placed, wired.get(&n)) else {
            net.dropped += 1;
            continue;
        };
        index.insert(n, net.poles.len());
        let yaw = joint_yaws
            .get(&n)
            .copied()
            .unwrap_or_else(|| yaw_of(node.model, plan::yaw(&plan, place, wires_here)));
        net.poles.push(pole(node, place, yaw, ground));
    }
    net.spans = spans
        .into_iter()
        .filter_map(|(a, b, way, class)| {
            Some(Span {
                from: (*index.get(&a.node)?, a.arm),
                to: (*index.get(&b.node)?, b.arm),
                class,
                way,
                wired: true,
            })
        })
        .collect();
    net
}

/// The courses of all lines, in an order that does not depend on that of `lines`.
fn courses(lines: &[PowerLine]) -> Vec<Course> {
    let mut out: Vec<Course> = lines
        .iter()
        .map(|l| Course {
            way: l.way,
            class: l.class,
            segments: l.course.clone(),
            doubled: l.doubled.clone(),
        })
        .collect();
    out.sort_by(|a, b| {
        let key = |c: &Course| {
            c.segments
                .first()
                .map(|s| (s.from.0, s.from.1, s.to.0, s.to.1))
        };
        let order = (a.way, a.class).cmp(&(b.way, b.class));
        order.then_with(|| match (key(a), key(b)) {
            (Some(x), Some(y)) => {
                x.0.total_cmp(&y.0)
                    .then(x.1.total_cmp(&y.1))
                    .then(x.2.total_cmp(&y.2))
                    .then(x.3.total_cmp(&y.3))
            }
            (x, y) => x.is_some().cmp(&y.is_some()),
        })
    });
    out
}

/// The heading of each joint pole of three lines, from where its neighbours stand (the planned place for an arm
/// without a wire), and the lower arms of its spans by the side their neighbour is on.
fn face_joints(plan: &Plan, spans: &mut [(Stop, Stop, i64, LineClass)]) -> BTreeMap<usize, f64> {
    let joints: BTreeMap<usize, (Point, [Point; 2], Point)> = plan
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(n, node)| {
            let joint = node.joint.as_ref()?;
            Some((n, (node.placed?, joint.pair, joint.third?)))
        })
        .collect();
    // the neighbour on each arm: the lower two, then the upper one
    let mut wired: BTreeMap<usize, [Option<Point>; 3]> = BTreeMap::new();
    for (a, b, _, _) in spans.iter() {
        for (here, there) in [(a, b), (b, a)] {
            if joints.contains_key(&here.node) {
                let slot = match here.arm {
                    Arm::LowerPlus => 0,
                    Arm::LowerMinus => 1,
                    Arm::Main => 2,
                };
                if let Some(at) = wired.entry(here.node).or_default().get_mut(slot) {
                    *at = plan.nodes.get(there.node).and_then(|n| n.placed);
                }
            }
        }
    }
    let mut yaws = BTreeMap::new();
    let mut swapped = BTreeSet::new();
    for (&n, &(at, [plus, minus], third)) in &joints {
        let [p, m, t] = wired.get(&n).copied().unwrap_or_default();
        let pair = [p.unwrap_or(plus), m.unwrap_or(minus)];
        let (yaw, _) = plan::joint_heading(at, pair, t.unwrap_or(third));
        if plan::arms_swapped(at, yaw, pair.map(Some)) {
            swapped.insert(n);
        }
        yaws.insert(n, yaw);
    }
    for (a, b, _, _) in spans {
        for stop in [a, b] {
            if swapped.contains(&stop.node) {
                stop.arm = plan::other_arm(stop.arm);
            }
        }
    }
    yaws
}

/// The pole of a placed node.
fn pole(node: &Planned, at: Point, yaw: f64, ground: &PoleGround<'_>) -> Pole {
    Pole {
        id: node.id.clone(),
        at,
        yaw,
        model: node.model.path.to_string(),
        class: node.class,
        foot_m: foot(ground.heightmap, at, yaw, node.model),
        added: node.added,
        moved: distance(at, node.at) > MOVED_M,
        joint: node.joint.is_some(),
    }
}

/// The models of the through poles, which become end poles beside an interruption.
fn end_of(model: &'static PoleModel) -> &'static PoleModel {
    if model.path == WOOD5.path {
        &WOOD5_END
    } else {
        model
    }
}
