// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The search for a free place of a pole (design 5.3).

use std::collections::BTreeMap;

use super::plan::{Plan, Run};
use super::{Point, PoleGround, distance, end_of, step, unit};
use crate::fill::Form;
use crate::power::models::{WOOD5, WOOD5_END};
use crate::surround::{
    ExclusionMask, FOLLOW_ANGLE_DEG, FOLLOW_REAL_M, Followed, Followers, KeepKind, KeptShape,
    Surroundings, follow_point,
};

/// What a pole keeps from the edge of a road, lot, building and the like, besides its own half width.
const KEEP_M: f64 = 1.0;
/// From a rail bed.
const KEEP_RAIL_M: f64 = 3.0;
/// Out of water.
const KEEP_WATER_M: f64 = 0.1;
/// Poles stay this far inside the map, like the lines at the edge.
const EDGE_M: f64 = 1.0;
/// No two poles are nearer.
const APART_M: f64 = 0.5;
/// A move may not stretch a span beyond this (the longest the official maps have), unless it was longer.
const SPAN_MAX_M: f64 = 126.0;
/// The steps along the line, and the most of them.
const ALONG_STEP_M: f64 = 1.0;
const ALONG_STEPS_MAX: u32 = 60;
/// The steps to the side: 0.5 m to 4 m.
const SIDE_STEP_M: f64 = 0.5;
const SIDE_STEPS: u32 = 8;
/// A line this close to the middle of a course is drawn on it.
const ON_COURSE_M: f64 = 1.0;
/// The nudge off the middle of a course that picks the side.
const NUDGE_M: f64 = 0.1;
/// The side of a cell of the index of placed poles.
const CELL_M: f64 = 8.0;

/// What a pole is tried against: what is built and the other poles.
pub(super) struct Field {
    size: f64,
    scale_h: f64,
    followers: Followers,
    /// One mask for each half width of a base.
    masks: Vec<(f64, ExclusionMask)>,
    /// The placed poles by cell: node and place.
    cells: BTreeMap<(i64, i64), Vec<(usize, Point)>>,
    /// The nodes each node is wired to, as planned.
    around: Vec<Vec<usize>>,
    /// The direction of the line at each node.
    along: Vec<Point>,
    /// The side of the line (1 left, -1 right) a node tries first.
    side: Vec<f64>,
}

/// What a pole keeps from a shape of this kind; `None` for one it does not mind.
fn keep(kind: KeepKind) -> Option<f64> {
    match kind {
        KeepKind::Road
        | KeepKind::Path
        | KeepKind::Lot
        | KeepKind::Deck
        | KeepKind::Building
        | KeepKind::PlacedModel
        | KeepKind::Aeroway => Some(KEEP_M),
        KeepKind::RailBed => Some(KEEP_RAIL_M),
        KeepKind::WaterBank => Some(KEEP_WATER_M),
        KeepKind::PowerLine
        | KeepKind::MinorPowerLine
        | KeepKind::Aerialway
        | KeepKind::Piste
        | KeepKind::Cutline => None,
    }
}

fn mask(surroundings: &Surroundings, size: f64, half_base_m: f64) -> ExclusionMask {
    let kept = surroundings
        .kept
        .iter()
        .filter_map(|s| {
            keep(s.kind).map(|m| KeptShape {
                trees_m: m + half_base_m,
                bushes_m: 0.0,
                ..s.clone()
            })
        })
        .collect();
    ExclusionMask::new(
        &Surroundings {
            lines: Vec::new(),
            kept,
        },
        size,
    )
}

fn cell(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to ±1e7: far inside i64"
    )]
    let c = (v.clamp(-1.0e7, 1.0e7) / CELL_M).floor() as i64;
    c
}

fn left(d: Point) -> Point {
    (-d.1, d.0)
}

/// 1 when `to` is left of the direction `d`, else -1.
fn side_of(d: Point, to: Point) -> f64 {
    if d.0 * to.1 - d.1 * to.0 < 0.0 {
        -1.0
    } else {
        1.0
    }
}

impl Field {
    pub(super) fn new(ground: &PoleGround<'_>) -> Field {
        let size = ground.map_size_m;
        let masks = [WOOD5.half_base_m, WOOD5_END.half_base_m]
            .into_iter()
            .map(|half| (half, mask(ground.surroundings, size, half)))
            .collect();
        Field {
            size,
            scale_h: ground.scale_h,
            followers: Followers::new(ground.surroundings),
            masks,
            cells: BTreeMap::new(),
            around: Vec::new(),
            along: Vec::new(),
            side: Vec::new(),
        }
    }

    /// The nodes wired to each node and the direction of the line there.
    fn neighbours(&mut self, plan: &Plan) {
        self.around = vec![Vec::new(); plan.nodes.len()];
        self.along = vec![(1.0, 0.0); plan.nodes.len()];
        self.side = vec![1.0; plan.nodes.len()];
        for run in &plan.runs {
            let count = run.stops.len();
            let node = |i: usize| run.stops.get(i).map(|s| s.node);
            for (i, stop) in run.stops.iter().enumerate() {
                let prev = step(i, false, count, run.ring).and_then(node);
                let next = step(i, true, count, run.ring).and_then(node);
                let Some(around) = self.around.get_mut(stop.node) else {
                    continue;
                };
                around.extend(prev.iter().chain(next.iter()).filter(|&&m| m != stop.node));
                let at = |m: Option<usize>| {
                    m.and_then(|m| plan.nodes.get(m))
                        .or_else(|| plan.nodes.get(stop.node))
                        .map(|n| n.at)
                };
                if let Some((from, to)) = at(prev).zip(at(next))
                    && let Some(d) = unit(from, to)
                    && let Some(slot) = self.along.get_mut(stop.node)
                {
                    *slot = d;
                }
            }
        }
        // a joint pole faces along its pair
        for (n, node) in plan.nodes.iter().enumerate() {
            if let Some(joint) = &node.joint
                && let [plus, minus] = joint.pair
                && let Some(d) = unit(minus, plus)
                && let Some(slot) = self.along.get_mut(n)
            {
                *slot = d;
            }
        }
    }

    /// The course the line is drawn along at `at`: the point on it and its direction turned the way of `along`.
    fn beside(&self, at: Point, along: Point) -> Option<(Point, Point)> {
        let (on, dir, _) = self
            .followers
            .course_near(at, FOLLOW_REAL_M * self.scale_h)?;
        let cos = dir.0 * along.0 + dir.1 * along.1;
        (cos.abs() >= FOLLOW_ANGLE_DEG.to_radians().cos()).then_some((on, dir))
    }

    /// Where the pole goes with the course beside it, if it moves at all; `side` picks the side for a line drawn on
    /// the middle of it.
    fn follow(&self, n: usize, at: Point, half_base_m: f64, side: f64) -> Option<Point> {
        let along = *self.along.get(n)?;
        let (on, _) = self.beside(at, along)?;
        let from = if distance(at, on) < ON_COURSE_M {
            let normal = left(along);
            (
                on.0 + side * NUDGE_M * normal.0,
                on.1 + side * NUDGE_M * normal.1,
            )
        } else {
            at
        };
        let mask = self.mask(half_base_m)?;
        match follow_point(from, Form::Tree, &self.followers, mask, self.scale_h) {
            Followed::Moved(to) => Some(to),
            Followed::Stays | Followed::Dropped => None,
        }
    }

    fn mask(&self, half_base_m: f64) -> Option<&ExclusionMask> {
        self.masks
            .iter()
            .find(|(half, _)| half.total_cmp(&half_base_m).is_eq())
            .map(|(_, mask)| mask)
    }

    /// For a line drawn on the middle of a road, rail or water: the side that is free for more of its poles.
    fn vote(&self, run: &Run, plan: &Plan) -> Option<f64> {
        let mut free = [0_usize; 2];
        let mut on_course = false;
        for stop in &run.stops {
            let (Some(node), Some(&along)) = (plan.nodes.get(stop.node), self.along.get(stop.node))
            else {
                continue;
            };
            let near = self.beside(node.at, along);
            if !near.is_some_and(|(on, _)| distance(node.at, on) < ON_COURSE_M) {
                continue;
            }
            on_course = true;
            for (slot, side) in free.iter_mut().zip([1.0, -1.0]) {
                *slot += usize::from(
                    self.follow(stop.node, node.at, node.model.half_base_m, side)
                        .is_some(),
                );
            }
        }
        let [to_left, to_right] = free;
        on_course.then_some(if to_right > to_left { -1.0 } else { 1.0 })
    }

    /// Places every pole of the plan: the joint poles, then the lines in order.
    pub(super) fn place_all(&mut self, plan: &mut Plan) {
        self.neighbours(plan);
        for n in 0..plan.nodes.len() {
            if plan.nodes.get(n).is_some_and(|node| node.joint.is_some()) {
                self.place(plan, n, 1.0);
            }
        }
        for r in 0..plan.runs.len() {
            let Some(run) = plan.runs.get(r) else {
                continue;
            };
            let vote = self.vote(run, plan);
            let nodes: Vec<usize> = run.stops.iter().map(|s| s.node).collect();
            // the side of the pole before, for one that has to go sideways
            let mut side = vote.unwrap_or(1.0);
            for n in nodes {
                let Some(node) = plan.nodes.get(n) else {
                    continue;
                };
                if node.joint.is_some() || node.placed.is_some() {
                    continue;
                }
                let at = node.at;
                self.place(plan, n, vote.unwrap_or(side));
                if let Some(placed) = plan.nodes.get(n).and_then(|node| node.placed)
                    && distance(placed, at) > APART_M
                    && let Some(&along) = self.along.get(n)
                {
                    let offset = (placed.0 - at.0, placed.1 - at.1);
                    let across = along.0 * offset.1 - along.1 * offset.0;
                    if across.abs() > APART_M {
                        side = side_of(along, offset);
                    }
                }
            }
        }
    }

    /// Places node `n`, or leaves it without a place.
    fn place(&mut self, plan: &mut Plan, n: usize, side: f64) {
        if let Some(slot) = self.side.get_mut(n) {
            *slot = side;
        }
        let found = self.find(plan, n);
        if let Some(node) = plan.nodes.get_mut(n) {
            node.placed = found;
        }
        if let Some(at) = found {
            self.cells
                .entry((cell(at.0), cell(at.1)))
                .or_default()
                .push((n, at));
        }
    }

    /// Makes the placed pole `n` an end pole, which needs a wider base; false if it finds no place as one.
    pub(super) fn make_end(&mut self, plan: &mut Plan, n: usize) -> bool {
        let Some(node) = plan.nodes.get_mut(n) else {
            return false;
        };
        let model = end_of(node.model);
        if node.joint.is_some() || model.path == node.model.path {
            return node.placed.is_some();
        }
        node.model = model;
        if let Some(at) = node.placed.take()
            && let Some(list) = self.cells.get_mut(&(cell(at.0), cell(at.1)))
        {
            list.retain(|&(m, _)| m != n);
        }
        let side = self.side.get(n).copied().unwrap_or(1.0);
        self.place(plan, n, side);
        plan.nodes.get(n).is_some_and(|node| node.placed.is_some())
    }

    /// Whether node `n` may stand at `p`.
    fn free(&self, plan: &Plan, n: usize, p: Point) -> bool {
        let inside = |v: f64| (EDGE_M..=self.size - EDGE_M).contains(&v);
        let Some(node) = plan.nodes.get(n) else {
            return false;
        };
        if !(inside(p.0) && inside(p.1)) {
            return false;
        }
        if self
            .mask(node.model.half_base_m)
            .is_none_or(|mask| mask.blocked(p, Form::Tree))
        {
            return false;
        }
        let (i, j) = (cell(p.0), cell(p.1));
        let crowded = (i - 1..=i + 1)
            .flat_map(|i| (j - 1..=j + 1).map(move |j| (i, j)))
            .filter_map(|key| self.cells.get(&key))
            .flatten()
            .any(|&(m, at)| m != n && distance(at, p) < APART_M);
        if crowded {
            return false;
        }
        if let Some((joint, offset)) = node.beside {
            let away =
                (p.0 - joint.0) * (node.at.0 - joint.0) + (p.1 - joint.1) * (node.at.1 - joint.1);
            if away <= 0.0 || distance(p, joint) < offset - 1e-6 {
                return false;
            }
        }
        // not past a neighbour, and no span grown too long
        self.around.get(n).into_iter().flatten().all(|&m| {
            let Some(other) = plan.nodes.get(m) else {
                return true;
            };
            let at = other.placed.unwrap_or(other.at);
            let length = distance(p, at);
            let ahead =
                (p.0 - at.0) * (node.at.0 - other.at.0) + (p.1 - at.1) * (node.at.1 - other.at.1);
            length >= APART_M
                && ahead > 0.0
                && length <= SPAN_MAX_M.max(distance(node.at, other.at))
        })
    }

    /// The first free place of node `n`: with the course beside it, its own, along the line, to the side, both, and
    /// at last with the course on its other side.
    fn find(&self, plan: &Plan, n: usize) -> Option<Point> {
        let node = plan.nodes.get(n)?;
        let at = node.at;
        let side = self.side.get(n).copied().unwrap_or(1.0);
        if let Some(moved) = self.follow(n, at, node.model.half_base_m, side)
            && self.free(plan, n, moved)
        {
            return Some(moved);
        }
        if self.free(plan, n, at) {
            return Some(at);
        }
        let around = self.around.get(n)?;
        let others = || around.iter().filter_map(|&m| plan.nodes.get(m));
        let mut dirs: Vec<Point> = others().filter_map(|o| unit(at, o.at)).collect();
        // an end pole may move on beyond the end
        if let [only] = dirs.as_slice() {
            dirs.push((-only.0, -only.1));
        }
        let shortest = others()
            .map(|o| distance(at, o.at))
            .fold(f64::INFINITY, f64::min);
        let third = if shortest.is_finite() {
            shortest / 3.0
        } else {
            0.0
        };
        let alongs: Vec<Point> = (1..=ALONG_STEPS_MAX)
            .map(|k| f64::from(k) * ALONG_STEP_M)
            .take_while(|&m| m <= third)
            .flat_map(|m| dirs.iter().map(move |d| (at.0 + m * d.0, at.1 + m * d.1)))
            .collect();
        if let Some(&p) = alongs.iter().find(|&&p| self.free(plan, n, p)) {
            return Some(p);
        }
        let normal = left(*self.along.get(n)?);
        let sides: Vec<f64> = (1..=SIDE_STEPS)
            .map(|k| f64::from(k) * SIDE_STEP_M)
            .flat_map(|m| [side * m, -side * m])
            .collect();
        std::iter::once(at)
            .chain(alongs)
            .flat_map(|from| {
                sides
                    .iter()
                    .map(move |&m| (from.0 + m * normal.0, from.1 + m * normal.1))
            })
            .find(|&p| self.free(plan, n, p))
            .or_else(|| {
                self.follow(n, at, node.model.half_base_m, -side)
                    .filter(|&p| self.free(plan, n, p))
            })
    }
}
