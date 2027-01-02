// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The search for a free place of a pole (design 5.3).

use std::collections::BTreeMap;

use super::plan::Plan;
use super::{Limits, Point, PoleGround, distance, end_of, limits, step, unit};
use crate::fill::Form;
use crate::power::LineClass;
use crate::power::models::{HV_TOWER, WOOD5, WOOD5_END};
use crate::surround::{
    Course, ExclusionMask, FOLLOW_ANGLE_DEG, FOLLOW_REAL_M, FOLLOW_SEARCH_M, Followers, KeepKind,
    KeptShape, Surroundings,
};

/// What a pole keeps from the edge of a road, lot, building and the like, besides its own half width.
const KEEP_M: f64 = 1.0;
/// From a rail bed.
const KEEP_RAIL_M: f64 = 3.0;
/// Out of water.
const KEEP_WATER_M: f64 = 0.1;
/// Poles stay this far inside the map, like the lines at the edge.
const EDGE_M: f64 = 1.0;
/// No two poles are nearer, nor nearer than their two half widths.
const APART_M: f64 = 0.5;
/// A step to the side may make a span this much longer than a move keeps it at.
const SPAN_SIDE_M: f64 = 1.0;
/// The steps along the line.
const ALONG_STEP_M: f64 = 1.0;
/// The steps to the side: 0.5 m to 4 m.
const SIDE_STEP_M: f64 = 0.5;
const SIDE_STEPS: u32 = 8;
/// A pole within half the width of a course, and at least this near its middle, is drawn on it.
const ON_COURSE_M: f64 = 1.0;
/// A road that was built this far from where it was drawn has moved.
const MOVED_COURSE_M: f64 = 1.0;
/// Below this share a direction says nothing about a side.
const CLEAR_SIDE: f64 = 0.5;
/// The side of a cell of the index of placed poles.
const CELL_M: f64 = 8.0;

/// The course a pole belongs to: the side of it the pole stays on.
#[derive(Debug, Clone, Copy)]
struct Home {
    course: Course,
    /// The pole is drawn on the course.
    on_course: bool,
    /// The side, as a unit vector from the course towards it.
    normal: Point,
    /// The pole's own place lies beside the road as built, not past an end of it: the side holds for every place it
    /// may be moved to.
    sided: bool,
}

/// How far a span of a candidate place may go.
#[derive(Debug, Clone, Copy)]
struct Limit {
    /// Along the line, or at its own place.
    ahead_m: f64,
    /// After a step to the side.
    side_m: f64,
}

/// How far the spans of a moved pole of `class` may go where there is room.
fn soft(class: LineClass) -> Limit {
    let wanted_m = limits(class).wanted_m;
    Limit {
        ahead_m: wanted_m,
        side_m: wanted_m + SPAN_SIDE_M,
    }
}

/// How far they may go else, if that is farther.
fn hard(class: LineClass) -> Option<Limit> {
    let Limits {
        wanted_m, joined_m, ..
    } = limits(class);
    (joined_m > wanted_m).then_some(Limit {
        ahead_m: joined_m,
        side_m: joined_m,
    })
}

/// A placed pole in the index: its node, half width and place.
type Standing = (usize, f64, Point);

/// What a pole is tried against: what is built and the other poles.
pub(super) struct Field {
    size: f64,
    scale_h: f64,
    followers: Followers,
    /// One mask for each half width of a base.
    masks: Vec<(f64, ExclusionMask)>,
    /// The placed poles by cell: node, half width and place.
    cells: BTreeMap<(i64, i64), Vec<Standing>>,
    /// The nodes each node is wired to, as planned.
    around: Vec<Vec<usize>>,
    /// The direction of the line at each node.
    along: Vec<Point>,
    /// The course beside each node.
    homes: Vec<Option<Home>>,
    /// The side of the line (1 left, -1 right) a node without a course tries first.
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
        | KeepKind::Cutline
        | KeepKind::PowerPole
        | KeepKind::ForestObject
        | KeepKind::Rock
        | KeepKind::Cross
        | KeepKind::StandView => None,
        // nothing of the base in the ground in front of a door, and nothing beyond it: the mask adds the half base
        KeepKind::Entrance => Some(0.0),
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

fn dot(a: Point, b: Point) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

/// The direction of travel at a node whose line runs along `along`, towards `step`.
fn travel(along: Point, step: Point) -> Point {
    if dot(along, step) >= CLEAR_SIDE {
        along
    } else if dot(along, step) <= -CLEAR_SIDE {
        (-along.0, -along.1)
    } else {
        step
    }
}

impl Field {
    pub(super) fn new(ground: &PoleGround<'_>) -> Field {
        let size = ground.map_size_m;
        let masks = [
            WOOD5.half_base_m,
            WOOD5_END.half_base_m,
            HV_TOWER.half_base_m,
        ]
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
            homes: Vec::new(),
            side: Vec::new(),
        }
    }

    /// The nodes wired to node `n`, as planned.
    pub(super) fn adjacent(&self, n: usize) -> &[usize] {
        self.around.get(n).map_or(&[], Vec::as_slice)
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

    /// The course beside the node, with the side the node is on.
    fn home(&self, at: Point, along: Point) -> Option<Home> {
        let course = self.followers.course_near(
            at,
            FOLLOW_REAL_M * self.scale_h,
            along,
            FOLLOW_ANGLE_DEG.to_radians().cos(),
        )?;
        let on_course = course.d <= course.half_m.max(ON_COURSE_M);
        if !(on_course || course.inside) {
            return None;
        }
        let normal = left(course.dir);
        let side = if on_course {
            1.0
        } else {
            side_of(course.dir, (at.0 - course.on.0, at.1 - course.on.1))
        };
        Some(Home {
            course,
            on_course,
            normal: (side * normal.0, side * normal.1),
            sided: self
                .followers
                .built_beside(course.line(), at, FOLLOW_SEARCH_M)
                .is_some(),
        })
    }

    /// The wires, and ties between the poles at one joint: the end poles beside it meet there.
    fn links(&self, plan: &Plan) -> Vec<Vec<usize>> {
        let mut at_joint: BTreeMap<(u64, u64), Vec<usize>> = BTreeMap::new();
        for (n, node) in plan.nodes.iter().enumerate() {
            let joint = node
                .joint
                .as_ref()
                .map(|_| node.at)
                .or(node.beside.map(|(at, _)| at));
            if let Some(at) = joint {
                at_joint
                    .entry((at.0.to_bits(), at.1.to_bits()))
                    .or_default()
                    .push(n);
            }
        }
        let mut links = self.around.clone();
        for group in at_joint.values() {
            // all tied to the first on a course, not each to each
            let hub = group.iter().find(|&&n| {
                self.homes
                    .get(n)
                    .copied()
                    .flatten()
                    .is_some_and(|h| h.on_course)
            });
            let Some(&hub) = hub else {
                continue;
            };
            for &n in group.iter().filter(|&&n| n != hub) {
                for (from, to) in [(n, hub), (hub, n)] {
                    if let Some(list) = links.get_mut(from) {
                        list.push(to);
                    }
                }
            }
        }
        links
    }

    /// Finds the course beside every node and one side for all that meet on it.
    fn sides(&mut self, plan: &Plan) {
        self.homes = plan
            .nodes
            .iter()
            .zip(&self.along)
            .map(|(node, &along)| self.home(node.at, along))
            .collect();
        let links = self.links(plan);
        let on_course = |homes: &[Option<Home>], n: usize| {
            homes.get(n).copied().flatten().filter(|h| h.on_course)
        };
        let mut visited = vec![false; plan.nodes.len()];
        for root in 0..plan.nodes.len() {
            if visited.get(root) != Some(&false) || on_course(&self.homes, root).is_none() {
                continue;
            }
            let mut members = vec![root];
            if let Some(seen) = visited.get_mut(root) {
                *seen = true;
            }
            // the poles beside the course that are wired to it agree with a side, or not
            let mut agree = [0_usize; 2];
            let mut next = 0;
            while let Some(&u) = members.get(next) {
                next += 1;
                for &v in links.get(u).into_iter().flatten() {
                    let Some((home, side)) = self.carried(plan, u, v) else {
                        continue;
                    };
                    if home.on_course {
                        if visited.get(v) == Some(&false) {
                            if let Some(seen) = visited.get_mut(v) {
                                *seen = true;
                            }
                            if let Some(Some(slot)) = self.homes.get_mut(v) {
                                slot.normal = side;
                            }
                            members.push(v);
                        }
                    } else if let Some(count) =
                        agree.get_mut(usize::from(dot(side, home.normal) < 0.0))
                    {
                        *count += 1;
                    }
                }
            }
            self.choose(plan, &members, agree);
        }
    }

    /// The course of `v` and the side of it that is the side of `u`, the way the line goes from one to the other;
    /// `None` where the line says nothing about it.
    fn carried(&self, plan: &Plan, u: usize, v: usize) -> Option<(Home, Point)> {
        let (from, to) = (
            self.homes.get(u).copied().flatten()?,
            self.homes.get(v).copied().flatten()?,
        );
        let step = unit(plan.nodes.get(u)?.at, plan.nodes.get(v)?.at)?;
        let here = dot(from.normal, left(travel(*self.along.get(u)?, step)));
        if here.abs() < CLEAR_SIDE {
            return None;
        }
        let normal = left(to.course.dir);
        let there = dot(normal, left(travel(*self.along.get(v)?, step)));
        let sign = if (there < 0.0) == (here < 0.0) {
            1.0
        } else {
            -1.0
        };
        Some((to, (sign * normal.0, sign * normal.1)))
    }

    /// Keeps or turns over the sides of the poles on a course: the side with a free place for more of them, then the
    /// side of more of the poles beside the course.
    fn choose(&mut self, plan: &Plan, members: &[usize], agree: [usize; 2]) {
        let mut free = [0_usize; 2];
        for &n in members {
            let (Some(node), Some(home)) =
                (plan.nodes.get(n), self.homes.get(n).copied().flatten())
            else {
                continue;
            };
            for (count, turn) in free.iter_mut().zip([1.0, -1.0]) {
                let normal = (turn * home.normal.0, turn * home.normal.1);
                *count += usize::from(
                    self.follow(n, node.at, node.model.half_base_m, normal)
                        .is_some(),
                );
            }
        }
        let [kept, turned] = free;
        let [with, against] = agree;
        if (turned, against) > (kept, with) {
            for &n in members {
                if let Some(Some(home)) = self.homes.get_mut(n) {
                    home.normal = (-home.normal.0, -home.normal.1);
                }
            }
        }
    }

    /// Where the pole goes from `from` with the course of node `n`, on the side `normal`, if it moves at all.
    fn follow(&self, n: usize, from: Point, half_base_m: f64, normal: Point) -> Option<Point> {
        let home = self.homes.get(n).copied().flatten()?;
        let mut course = self.followers.course_near(
            from,
            FOLLOW_REAL_M * self.scale_h,
            *self.along.get(n)?,
            FOLLOW_ANGLE_DEG.to_radians().cos(),
        )?;
        course.d = home.course.d;
        let side = if dot(left(course.dir), normal) < 0.0 {
            -1.0
        } else {
            1.0
        };
        let to = self.followers.course_place(from, &course, side)?;
        // off the map the mask would have to look at every shape
        let free = self.on_map(to) && !self.mask(half_base_m)?.blocked(to, Form::Tree);
        free.then_some(to)
    }

    /// Whether a pole may stand this near the edge of the map.
    fn on_map(&self, p: Point) -> bool {
        let inside = |v: f64| (EDGE_M..=self.size - EDGE_M).contains(&v);
        inside(p.0) && inside(p.1)
    }

    /// Whether `p` is on the side of the course that node `n` keeps to.
    pub(super) fn on_side(&self, n: usize, p: Point) -> bool {
        let Some(home) = self.homes.get(n).copied().flatten() else {
            return true;
        };
        // a pole past the end of its road has no side of it, nor has a place too far from the road
        if !home.sided {
            return true;
        }
        self.followers
            .built_at(home.course.line(), p, FOLLOW_SEARCH_M)
            .is_none_or(|centre| dot((p.0 - centre.0, p.1 - centre.1), home.normal) > 0.0)
    }

    /// Whether the road of `course` was built to the side of where it was drawn.
    fn moved(&self, course: &Course) -> bool {
        self.followers
            .built_at(course.line(), course.on, FOLLOW_SEARCH_M)
            .is_some_and(|built| {
                let offset = (built.0 - course.on.0, built.1 - course.on.1);
                dot(offset, left(course.dir)).abs() > MOVED_COURSE_M
            })
    }

    fn mask(&self, half_base_m: f64) -> Option<&ExclusionMask> {
        self.masks
            .iter()
            .find(|(half, _)| half.total_cmp(&half_base_m).is_eq())
            .map(|(_, mask)| mask)
    }

    /// Takes over poles that stand already, wired to `around`: their places are kept clear of and each keeps to
    /// the side of the road it stands on.
    pub(super) fn adopt(&mut self, plan: &Plan, around: Vec<Vec<usize>>, along: &[Point]) {
        self.around = around;
        self.along = along.to_vec();
        self.homes = plan
            .nodes
            .iter()
            .zip(along)
            .map(|(node, &along)| self.side_home(node.at, along))
            .collect();
        for (n, node) in plan.nodes.iter().enumerate() {
            self.stand(n, node.model.half_base_m, node.at);
        }
    }

    /// The course beside a pole that stands at `at`, with the side of the built road it is on.
    fn side_home(&self, at: Point, along: Point) -> Option<Home> {
        let course = self.followers.course_near(
            at,
            FOLLOW_REAL_M * self.scale_h,
            along,
            FOLLOW_ANGLE_DEG.to_radians().cos(),
        )?;
        let centre = self
            .followers
            .built_beside(course.line(), at, FOLLOW_SEARCH_M)?;
        let normal = left(course.dir);
        let side = if dot((at.0 - centre.0, at.1 - centre.1), normal) < 0.0 {
            -1.0
        } else {
            1.0
        };
        Some(Home {
            course,
            on_course: false,
            normal: (side * normal.0, side * normal.1),
            sided: true,
        })
    }

    fn stand(&mut self, n: usize, half_base_m: f64, at: Point) {
        self.cells
            .entry((cell(at.0), cell(at.1)))
            .or_default()
            .push((n, half_base_m, at));
    }

    /// Moves the adopted pole `n` from `from` to `to`.
    pub(super) fn restand(&mut self, n: usize, half_base_m: f64, from: Point, to: Point) {
        if let Some(list) = self.cells.get_mut(&(cell(from.0), cell(from.1))) {
            list.retain(|&(m, _, _)| m != n);
        }
        self.stand(n, half_base_m, to);
    }

    /// Takes over a new pole `n`, the next after the ones there are, put between `a` and `b`.
    pub(super) fn add_between(
        &mut self,
        n: usize,
        half_base_m: f64,
        at: Point,
        a: usize,
        b: usize,
    ) {
        for (end, other) in [(a, b), (b, a)] {
            for m in self.around.get_mut(end).into_iter().flatten() {
                if *m == other {
                    *m = n;
                }
            }
        }
        self.around.push(vec![a, b]);
        let along = self.along.get(a).copied().unwrap_or((1.0, 0.0));
        self.along.push(along);
        self.homes.push(self.homes.get(a).copied().flatten());
        self.stand(n, half_base_m, at);
    }

    /// Places every pole of the plan: the joint poles, then the lines in order.
    pub(super) fn place_all(&mut self, plan: &mut Plan) {
        self.neighbours(plan);
        self.sides(plan);
        for n in 0..plan.nodes.len() {
            if plan.nodes.get(n).is_some_and(|node| node.joint.is_some()) {
                let around = self.adjacent(n).to_vec();
                self.place(plan, n, &around, false);
            }
        }
        for r in 0..plan.runs.len() {
            let Some(run) = plan.runs.get(r) else {
                continue;
            };
            let ring = run.ring;
            let nodes: Vec<usize> = run.stops.iter().map(|s| s.node).collect();
            let count = nodes.len();
            // the side of the pole before, for one that has to go sideways
            let mut side = 1.0;
            let mut last: Option<usize> = None;
            for (i, &n) in nodes.iter().enumerate() {
                let Some(node) = plan.nodes.get(n) else {
                    continue;
                };
                if node.joint.is_some() || node.placed.is_some() {
                    if node.placed.is_some() {
                        last = Some(n);
                    }
                    continue;
                }
                let (at, droppable) = (node.at, node.droppable);
                let wanted_m = limits(node.class).wanted_m;
                let stop = |forward| {
                    step(i, forward, count, ring)
                        .and_then(|j| nodes.get(j))
                        .copied()
                };
                // the pole before, unless the gap to it is too long to join
                let close = |m: &usize| {
                    plan.nodes
                        .get(*m)
                        .and_then(|n| n.placed)
                        .is_some_and(|p| distance(p, at) <= wanted_m)
                };
                let previous = stop(false);
                let before = previous
                    .filter(|&m| Some(m) == last)
                    .or_else(|| last.filter(close))
                    .or(previous);
                let next = stop(true);
                let around: Vec<usize> =
                    before.into_iter().chain(next).filter(|&m| m != n).collect();
                // dropping it comes before a long span
                let joinable = droppable
                    && last.zip(next).is_some_and(|(a, b)| {
                        let place = |m: usize| plan.nodes.get(m).map(|n| n.placed.unwrap_or(n.at));
                        place(a)
                            .zip(place(b))
                            .is_some_and(|(a, b)| distance(a, b) <= wanted_m)
                    });
                if let Some(slot) = self.side.get_mut(n) {
                    *slot = side;
                }
                self.place(plan, n, &around, joinable);
                if let Some(placed) = plan.nodes.get(n).and_then(|node| node.placed) {
                    last = Some(n);
                    if distance(placed, at) > APART_M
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
    }

    /// Places node `n`, wired to `around`, or leaves it without a place: with the wanted spans of its class where there
    /// is room, else, unless dropping it joins its neighbours (`joinable`), with longer ones.
    pub(super) fn place(&mut self, plan: &mut Plan, n: usize, around: &[usize], joinable: bool) {
        let class = plan
            .nodes
            .get(n)
            .map_or(LineClass::Minor, |node| node.class);
        let found = self.find(plan, n, around, soft(class)).or_else(|| {
            hard(class)
                .filter(|_| !joinable)
                .and_then(|limit| self.find(plan, n, around, limit))
        });
        if let Some(node) = plan.nodes.get_mut(n) {
            node.placed = found;
            if let Some(at) = found {
                self.cells
                    .entry((cell(at.0), cell(at.1)))
                    .or_default()
                    .push((n, node.model.half_base_m, at));
            }
        }
    }

    /// Makes the placed pole `n` an end pole, which needs a wider base, wired to `around`; false if it finds no
    /// place as one. A joint pole of three lines stays as it is, one that two lines share stays where it was if it
    /// finds no place.
    pub(super) fn make_end(&mut self, plan: &mut Plan, n: usize, around: &[usize]) -> bool {
        let Some(node) = plan.nodes.get_mut(n) else {
            return false;
        };
        let (old_model, old_place) = (node.model, node.placed);
        let shared = node.joint.is_some();
        let model = end_of(old_model);
        if node.joint.as_ref().is_some_and(|j| j.third.is_some()) || model.path == old_model.path {
            return old_place.is_some();
        }
        node.model = model;
        if let Some(at) = node.placed.take()
            && let Some(list) = self.cells.get_mut(&(cell(at.0), cell(at.1)))
        {
            list.retain(|&(m, _, _)| m != n);
        }
        self.place(plan, n, around, false);
        let Some(node) = plan.nodes.get_mut(n) else {
            return false;
        };
        if node.placed.is_none() && shared {
            node.model = old_model;
            node.placed = old_place;
            if let Some(at) = old_place {
                self.cells
                    .entry((cell(at.0), cell(at.1)))
                    .or_default()
                    .push((n, old_model.half_base_m, at));
            }
        }
        node.placed.is_some()
    }

    /// Whether node `n`, wired to `around`, may stand at `p` with spans up to `limit_m`.
    pub(super) fn free(
        &self,
        plan: &Plan,
        n: usize,
        around: &[usize],
        p: Point,
        limit_m: f64,
    ) -> bool {
        let Some(node) = plan.nodes.get(n) else {
            return false;
        };
        if !self.on_map(p) {
            return false;
        }
        let half = node.model.half_base_m;
        if self
            .mask(half)
            .is_none_or(|mask| mask.blocked(p, Form::Tree))
        {
            return false;
        }
        let (i, j) = (cell(p.0), cell(p.1));
        let crowded = (i - 1..=i + 1)
            .flat_map(|i| (j - 1..=j + 1).map(move |j| (i, j)))
            .filter_map(|key| self.cells.get(&key))
            .flatten()
            .any(|&(m, other, at)| m != n && distance(at, p) < APART_M.max(half + other));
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
        around.iter().all(|&m| {
            let Some(other) = plan.nodes.get(m) else {
                return true;
            };
            let at = other.placed.unwrap_or(other.at);
            let length = distance(p, at);
            let ahead =
                (p.0 - at.0) * (node.at.0 - other.at.0) + (p.1 - at.1) * (node.at.1 - other.at.1);
            // a span the line already has may be as long as it is; a tower's by the metre of a step to the side
            // more, else one between spans of over 300 m could not move at all
            let allowed = if self.adjacent(n).contains(&m) {
                let slack = match node.class {
                    LineClass::Minor => 0.0,
                    LineClass::High => SPAN_SIDE_M,
                };
                limit_m.max(distance(node.at, other.at) + slack)
            } else {
                limit_m
            };
            length >= APART_M.max(half + other.model.half_base_m)
                && ahead > 0.0
                && length <= allowed
        })
    }

    /// The first free place of node `n`: with the course beside it if that moved or the pole is in its way, its own,
    /// along the line, to the side, both, with the course from further along, all on its side of the course, and at
    /// last with the course on the other side.
    fn find(&self, plan: &Plan, n: usize, around: &[usize], limit: Limit) -> Option<Point> {
        let node = plan.nodes.get(n)?;
        let at = node.at;
        let half = node.model.half_base_m;
        let home = self.homes.get(n).copied().flatten();
        let free = |p: Point, m: f64| self.free(plan, n, around, p, m);
        let kept = |p: Point, m: f64| free(p, m) && self.on_side(n, p);
        let goes_with = home.filter(|h| {
            self.moved(&h.course) || self.mask(half).is_some_and(|m| m.blocked(at, Form::Tree))
        });
        if let Some(home) = goes_with
            && let Some(moved) = self.follow(n, at, half, home.normal)
            && free(moved, limit.side_m)
        {
            return Some(moved);
        }
        if kept(at, limit.ahead_m) {
            return Some(at);
        }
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
        let alongs: Vec<Point> = (1..=limits(node.class).along_steps)
            .map(|k| f64::from(k) * ALONG_STEP_M)
            .take_while(|&m| m <= third)
            .flat_map(|m| dirs.iter().map(move |d| (at.0 + m * d.0, at.1 + m * d.1)))
            .collect();
        if let Some(&p) = alongs.iter().find(|&&p| kept(p, limit.ahead_m)) {
            return Some(p);
        }
        let side = home.map_or_else(
            || self.side.get(n).copied().unwrap_or(1.0),
            |h| side_of(*self.along.get(n).unwrap_or(&h.course.dir), h.normal),
        );
        let normal = left(*self.along.get(n)?);
        let sides: Vec<f64> = (1..=SIDE_STEPS)
            .map(|k| f64::from(k) * SIDE_STEP_M)
            .flat_map(|m| [side * m, -side * m])
            .collect();
        let sideways = std::iter::once(at)
            .chain(alongs.iter().copied())
            .flat_map(|from| {
                sides
                    .iter()
                    .map(move |&m| (from.0 + m * normal.0, from.1 + m * normal.1))
            })
            .find(|&p| kept(p, limit.side_m));
        if sideways.is_some() {
            return sideways;
        }
        let home = home?;
        [home.normal, (-home.normal.0, -home.normal.1)]
            .into_iter()
            .find_map(|normal| {
                std::iter::once(at)
                    .chain(alongs.iter().copied())
                    .filter_map(|from| self.follow(n, from, half, normal))
                    .find(|&p| free(p, limit.side_m))
            })
    }
}
