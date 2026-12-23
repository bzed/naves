// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the poles stand (design 5.2, 5.3): the sites of the lines become poles of the game's models, clear of what
//! is built, joined by spans.

mod plan;
mod search;

use std::collections::{BTreeMap, BTreeSet};

use super::LineClass;
use super::lines::PowerLine;
use super::models::{PoleModel, WOOD5, WOOD5_END, pole_model};
use crate::heightmap::Heightmap;
use crate::objects::ObjectId;
use crate::surround::Surroundings;
use plan::{Plan, Planned, Run};
use search::Field;

type Point = (f64, f64);

/// A joined span over this is not made by dropping a pole (design 5.3, small lines).
const JOINED_MAX_M: f64 = 90.0;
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

/// The poles and spans of all lines.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PowerNet {
    /// The poles.
    pub poles: Vec<Pole>,
    /// The spans between them.
    pub spans: Vec<Span>,
    /// Where lines end because a pole found no place.
    pub interruptions: Vec<Interruption>,
    /// The poles the lines asked for that were not placed, those of large lines included.
    pub dropped: usize,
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
    /// The conductors of `arm`, in the world (east, up, north); `None` for a model that is not in the table or has
    /// no such arm.
    #[must_use]
    pub fn conductors(&self, arm: Arm) -> Option<[[f64; 3]; 3]> {
        let model = pole_model(&self.model)?;
        let local = match arm {
            Arm::Main => model.main,
            Arm::LowerPlus => model.lower?,
            Arm::LowerMinus => model.lower?.map(|[x, up, z]| [-x, up, z]),
        };
        let centre = [self.at.0, self.foot_m + model.half_height_m, self.at.1];
        Some(local.map(|point| model_to_world(centre, self.yaw, point)))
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

/// Turns the gaps of a run into joined spans or interruptions. The poles beside an interruption are made end poles;
/// one that finds no place as one is part of the gap.
fn resolve(run: &Run, plan: &mut Plan, field: &mut Field) -> Linked {
    let count = run.stops.len();
    let node_of = |i: usize| run.stops.get(i).map(|s| s.node);
    let alive = |plan: &Plan, i: usize| {
        node_of(i)
            .and_then(|n| plan.nodes.get(n))
            .is_some_and(|n| n.placed.is_some())
    };
    // the stops after which the line is cut: every dead stop of an interruption
    let mut cut = vec![false; count];
    let mut visited = vec![false; count];
    for start in 0..count {
        if alive(plan, start) || visited.get(start) != Some(&false) {
            continue;
        }
        // the whole gap around `start`
        let mut gap = vec![start];
        if let Some(seen) = visited.get_mut(start) {
            *seen = true;
        }
        let mut ends = [None, None];
        for (end, forward) in [(0, false), (1, true)] {
            let mut here = start;
            while let Some(next) = step(here, forward, count, run.ring) {
                if visited.get(next) != Some(&false) && !alive(plan, next) {
                    break;
                }
                if alive(plan, next) {
                    if let Some(slot) = ends.get_mut(end) {
                        *slot = Some(next);
                    }
                    break;
                }
                if let Some(seen) = visited.get_mut(next) {
                    *seen = true;
                }
                gap.push(next);
                here = next;
            }
        }
        let droppable = gap.iter().all(|&i| {
            node_of(i)
                .and_then(|n| plan.nodes.get(n))
                .is_some_and(|n| n.droppable)
        });
        let [before, after] = ends;
        let joinable = droppable
            && before
                .zip(after)
                .filter(|(a, b)| a != b)
                .is_some_and(|(a, b)| {
                    let at = |i: usize| {
                        node_of(i)
                            .and_then(|n| plan.nodes.get(n))
                            .and_then(|n| n.placed)
                    };
                    at(a)
                        .zip(at(b))
                        .is_some_and(|(a, b)| distance(a, b) <= JOINED_MAX_M)
                });
        if joinable {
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
                let Some(node) = node_of(i) else { break };
                if alive(plan, i) && field.make_end(plan, node) {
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

/// The poles of the small lines, placed clear of what is built, and the spans between them (design 5.3). Lines of
/// high voltage are counted as dropped. The result does not depend on the order of `lines`.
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
        dropped: plan.dropped,
        ..PowerNet::default()
    };
    // the wires of each pole: the neighbour, the arm, and whether the pole is where the span ends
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
            spans.push((*a, *b, run.way));
        }
    }
    let mut index: BTreeMap<usize, usize> = BTreeMap::new();
    for (n, node) in plan.nodes.iter().enumerate() {
        let (Some(place), Some(wires_here)) = (node.placed, wired.get(&n)) else {
            net.dropped += 1;
            continue;
        };
        index.insert(n, net.poles.len());
        net.poles
            .push(pole(&plan, node, n, place, wires_here, ground));
    }
    net.spans = spans
        .into_iter()
        .filter_map(|(a, b, way)| {
            Some(Span {
                from: (*index.get(&a.node)?, a.arm),
                to: (*index.get(&b.node)?, b.arm),
                class: LineClass::Minor,
                way,
                wired: true,
            })
        })
        .collect();
    net
}

/// The pole of a placed node with its wires.
fn pole(
    plan: &Plan,
    node: &Planned,
    n: usize,
    at: Point,
    wires: &[(usize, bool)],
    ground: &PoleGround<'_>,
) -> Pole {
    let yaw = plan::yaw(plan, n, at, wires);
    Pole {
        id: node.id.clone(),
        at,
        yaw,
        model: node.model.path.to_string(),
        class: LineClass::Minor,
        foot_m: foot(ground.heightmap, at, yaw, node.model),
        added: node.added,
        moved: distance(at, node.at) > MOVED_M,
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
