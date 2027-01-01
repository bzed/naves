// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Buildings that push each other apart (design 6.7, rule 3, as in the study). Lengths are map metres.
//!
//! In a step every item moves by 1.3 times the mean of the pushes on it, of which the push between two items is
//! half each. It then goes back within its reach around its wish and, where it would have crossed the centre line of
//! a road, stays. After 60 steps, and then after every 25 more, of the two of a conflict over 0.3 m (for two row
//! houses, which may touch, over 0.01 m) the less important one goes, unless the other one goes too; at most 60
//! rounds, after which every item in a conflict goes. An item that goes tries its wish and then the rings around it
//! once more on what is left, the more important first. At the very end each placed item, the more important first,
//! takes the nearest ring place to its wish that is free and stands, if that is at least [`BACK_M`] nearer than where
//! the pushes left it: they overshoot.
//!
//! An item that stands at a road in reality ([`Item::road`]) counts more than the metres from its wish: every metre a
//! place is further from every road than in reality counts [`OFF_ROAD`] more, so that it rather goes along its road than
//! into the field behind it, and a place further off than [`NearRoad::most_m`] is none. Its own wish is never too far.
//!
//! An item's rectangle is moved, never turned: its yaw is chosen before ([`super::best_yaw`] at the wish), so that
//! what [`Space::take`] books with the place of [`Fate::At`] is what stands.
//!
//! The result does not depend on the order of the items: they are worked on in the order of their site, then their
//! wish, size, reach, worth and row house flag, and ties go to the earlier one.

use std::sync::OnceLock;

use rayon::prelude::*;
use rstar::primitives::GeomWithData;
use rstar::{AABB, RTree};

use super::rows::gap_m;
use super::space::{Obstacle, REACH_M, Space, line_rect};
use crate::flat::{LIMIT, Point, Rect, push, segment_distance};

const STEPS: u32 = 60;
const STEPS_PER_ROUND: u32 = 25;
const ROUNDS: u32 = 60;
/// How much further than the mean push an item moves.
const GAIN: f64 = 1.3;
/// A conflict under this is left: how far a building may stand into what it should keep free, in map metres. The check
/// of the placed buildings ([`super::stage::check_built`]) allows exactly this much and no more, so that it reports a
/// fault of the rules and not their own tolerance.
pub const LEFT_M: f64 = 0.3;
/// The most two buildings may share, in square map metres, so that row houses that touch are not parted by the last digits
/// of the numbers. The placement and the check of the placed buildings ask the same.
pub(super) const OVERLAP_M2: f64 = 0.01;
/// And under this for two row houses, which may touch.
const TOUCHING_M: f64 = 0.01;
/// The rings and directions on which an item that may not stand somewhere is tried.
const RING_M: f64 = 2.0;
const DIRECTIONS: u32 = 16;
/// How much nearer to its wish a placed item comes at the end, at the least.
const BACK_M: f64 = 1.0;
/// What a metre further from every road than in reality costs an item that stands at a road, in metres from its wish. So
/// up to three times the way along a road goes before the way straight into the field. At 1, 2 and 4 nearly the same houses
/// stand far off their road in the example, so the value is not a fine one.
const OFF_ROAD: f64 = 2.0;
/// How much further from a road than in reality is told apart, in map metres.
const ROADS_M: f64 = 60.0;
/// The most an item moves from its wish, whatever it says.
const REACH_MAX_M: f64 = 100.0;
/// An item with a longer diagonal is no building.
const SIZE_MAX_M: f64 = 2000.0;

/// A building to be placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    /// The site, for the order and the ties: lower first.
    pub site: usize,
    /// Where it wants to stand, turned as it will stand ([`super::footprint`]).
    pub wish: Rect,
    /// How far from the wish it may go: [`super::REACH_M`] for every building but an outbuilding.
    pub reach_m: f64,
    /// How important it is ([`worth`]).
    pub worth: f64,
    /// Row houses keep nothing from each other.
    pub row_house: bool,
    /// The road it stands at in reality, if it does: then a place near a road goes before one far from it.
    pub road: Option<NearRoad>,
}

/// The road an item stands at in reality (design 6.7, rule 3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NearRoad {
    /// From its wall to the middle of the road, in map metres, as the rules would have it beside that road.
    pub wall_m: f64,
    /// How much further than that from every road it may stand at the most; infinite for what is never given up for it.
    pub most_m: f64,
}

/// Why an item has no place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyDropped {
    /// It was in a conflict it could not get out of.
    NoRoom,
    /// No free place within reach was one where it stands.
    NoStanding,
}

/// What became of an item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fate {
    /// The middle of its rectangle.
    At(Point),
    /// It has no place.
    Dropped(WhyDropped),
}

/// Which roads an item may cross between its wish and its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cross {
    /// None: the centre line of every road is a barrier.
    NoRoad,
    /// The centre line of a small road only. A main road's is never crossed.
    SmallRoads,
    /// Any road, also a main one: for a landmark that finds no place of its own at all.
    AnyRoad,
}

/// How important a building is: a landmark 1e6, else its area in square metres up to 400, three times that for the
/// house of a farm.
#[must_use]
pub fn worth(area_m2: f64, landmark: bool, farm_house: bool) -> f64 {
    if landmark {
        return 1e6;
    }
    let area = if area_m2 > 0.0 {
        area_m2.min(400.0)
    } else {
        0.0
    };
    if farm_house { 3.0 * area } else { area }
}

/// An item with what is looked up about it once.
struct Body {
    item: Item,
    index: usize,
    reach: f64,
    worth: f64,
    /// Half the diagonal.
    radius: f64,
    /// The parts of the space that can be near it.
    parts: Vec<usize>,
    /// The other bodies it can meet.
    near: Vec<usize>,
    /// The middle lines of the roads around it, for an item that stands at a road.
    roads: Vec<(Point, Point)>,
    /// How far from the middle of a road it belongs, for an item that stands at one and has one around it.
    road_m: Option<f64>,
    /// The places it may be tried at, for [`Field::by_cost`].
    places: OnceLock<Vec<(f64, Point)>>,
}

impl Body {
    /// From its wall at `at` to the middle of the nearest road, in map metres; `None` where there is none nearer than
    /// `most`.
    fn to_road(&self, at: Point, most: f64) -> Option<f64> {
        let rect = Rect {
            centre: at,
            ..self.item.wish
        };
        let mut least = most;
        for &(a, b) in &self.roads {
            // the line is at least this far off: most of them need no more than that
            if segment_distance(at, a, b) - self.radius < least {
                least = least.min(gap_m(&rect, &line_rect(a, b)));
            }
        }
        (least < most).then_some(least)
    }

    /// How much further from every road than in reality its wall is at `at`, in map metres: 0 for an item that stands at no
    /// road or has none around it, and at most `most`, as far as is looked. At its wish it is where it belongs, however
    /// far its model is from the road there.
    fn off_road(&self, at: Point, most: f64) -> f64 {
        self.road_m.map_or(0.0, |own| {
            self.to_road(at, own + most)
                .map_or(most, |away| (away - own).max(0.0))
        })
    }

    /// What a place at `at` costs: the metres from the wish, and [`OFF_ROAD`] times the metres it is further from every road
    /// than in reality. `None` where that is too far from every road.
    fn cost(&self, at: Point) -> Option<f64> {
        let (Some(road), Some(own)) = (self.item.road, self.road_m) else {
            return Some(distance(at, self.item.wish.centre));
        };
        // its own place is never too far, and one no further from a road than that is not either
        let most = (road.wall_m + road.most_m - own).max(0.0);
        // a metre more than that is too far already, and looking no further is much cheaper
        let off = self.off_road(at, ROADS_M.min(most + 1.0));
        (off <= most).then(|| distance(at, self.item.wish.centre) + OFF_ROAD * off)
    }
}

struct Field<'a> {
    space: &'a Space,
    bodies: Vec<Body>,
    at: Vec<Point>,
    gone: Vec<Option<WhyDropped>>,
    /// Where the caller said it stands.
    stood: Vec<Option<Point>>,
}

/// What a look at all the pushes gives.
struct Pushes {
    sum: Vec<Point>,
    count: Vec<u32>,
    total: Vec<f64>,
    /// Over the limit against something that does not move.
    fixed: Vec<bool>,
    /// Pairs over their limit.
    pairs: Vec<(usize, usize)>,
}

/// The first of `places`, in their order, where `yes` says yes, asked side by side in pieces: of those that take it
/// the first in order stands, so that the answer does not depend on how many threads ask.
fn first_of(
    places: impl Iterator<Item = Point>,
    yes: impl Fn(Point) -> bool + Sync,
) -> Option<Point> {
    let places: Vec<Point> = places.collect();
    places
        .par_iter()
        .copied()
        .find_map_first(|p| yes(p).then_some(p))
}

fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The values of an item that a rectangle is made of.
fn numbers(r: &Rect) -> [f64; 6] {
    [
        r.centre.0, r.centre.1, r.along.0, r.along.1, r.half.0, r.half.1,
    ]
}

impl Field<'_> {
    fn rect(&self, i: usize, at: Point) -> Option<Rect> {
        self.bodies.get(i).map(|b| Rect {
            centre: at,
            ..b.item.wish
        })
    }

    fn alive(&self, i: usize) -> bool {
        self.gone.get(i).is_some_and(Option::is_none)
    }

    /// The gap of two items and the conflict that is left between them.
    fn gap(a: &Body, b: &Body) -> (f64, f64) {
        if a.item.row_house && b.item.row_house {
            (0.0, TOUCHING_M)
        } else {
            (Obstacle::Building.distance_m(), LEFT_M)
        }
    }

    /// The push of `j` on `i`, both at these places.
    fn between(&self, i: usize, at: Point, j: usize, there: Point) -> Option<(f64, Point, f64)> {
        let (a, b) = (self.bodies.get(i)?, self.bodies.get(j)?);
        let (gap, left) = Self::gap(a, b);
        if distance(at, there) >= a.radius + b.radius + gap {
            return None;
        }
        let (amount, dir) = push(&self.rect(i, at)?, &self.rect(j, there)?, gap)?;
        Some((amount, dir, left))
    }

    fn pushes(&self) -> Pushes {
        let n = self.bodies.len();
        let mut out = Pushes {
            sum: vec![(0.0, 0.0); n],
            count: vec![0; n],
            total: vec![0.0; n],
            fixed: vec![false; n],
            pairs: Vec::new(),
        };
        let add = |out: &mut Pushes, i: usize, amount: f64, way: Point, share: f64| {
            if let (Some(sum), Some(count), Some(total)) = (
                out.sum.get_mut(i),
                out.count.get_mut(i),
                out.total.get_mut(i),
            ) {
                sum.0 += way.0 * amount * share;
                sum.1 += way.1 * amount * share;
                *count += 1;
                *total += amount;
            }
        };
        for (i, body) in self.bodies.iter().enumerate() {
            let (true, Some(&at)) = (self.alive(i), self.at.get(i)) else {
                continue;
            };
            if let Some(rect) = self.rect(i, at) {
                for (amount, way, _) in self.space.pushes(&rect, body.item.row_house, &body.parts) {
                    add(&mut out, i, amount, way, 1.0);
                    if amount > LEFT_M
                        && let Some(fixed) = out.fixed.get_mut(i)
                    {
                        *fixed = true;
                    }
                }
            }
            for &j in body.near.iter().filter(|&&j| j > i) {
                let (true, Some(&there)) = (self.alive(j), self.at.get(j)) else {
                    continue;
                };
                if let Some((amount, way, left)) = self.between(i, at, j, there) {
                    add(&mut out, i, amount, way, 0.5);
                    add(&mut out, j, amount, (-way.0, -way.1), 0.5);
                    if amount > left {
                        out.pairs.push((i, j));
                    }
                }
            }
        }
        out
    }

    /// Moves all of them once; whether any moved.
    fn step(&mut self) -> bool {
        let pushes = self.pushes();
        let mut moved = false;
        for (i, body) in self.bodies.iter().enumerate() {
            let (Some(&count), Some(&sum), Some(&at)) =
                (pushes.count.get(i), pushes.sum.get(i), self.at.get(i))
            else {
                continue;
            };
            if count == 0 || !self.alive(i) {
                continue;
            }
            let wish = body.item.wish.centre;
            let k = GAIN / f64::from(count);
            let mut to = (at.0 + sum.0 * k, at.1 + sum.1 * k);
            let off = distance(to, wish);
            if off > body.reach {
                let k = body.reach / off;
                to = (wish.0 + (to.0 - wish.0) * k, wish.1 + (to.1 - wish.1) * k);
            }
            if distance(to, at) > 1e-9 && !self.space.crosses_road(wish, to) {
                if let Some(slot) = self.at.get_mut(i) {
                    *slot = to;
                }
                moved = true;
            }
        }
        moved
    }

    fn steps(&mut self, count: u32) {
        for _ in 0..count {
            if !self.step() {
                break;
            }
        }
    }

    /// Whether `i` would be in no conflict at `p`.
    fn free(&self, i: usize, p: Point) -> bool {
        let (Some(body), Some(rect)) = (self.bodies.get(i), self.rect(i, p)) else {
            return false;
        };
        // the conflict that may be left is one of distance: two buildings may touch, but not stand in each other
        if self.space.overlaps_a_building(&rect) {
            return false;
        }
        if self
            .space
            .pushes(&rect, body.item.row_house, &body.parts)
            .iter()
            .any(|push| push.0 > LEFT_M)
        {
            return false;
        }
        body.near.iter().all(|&j| {
            let (true, Some(&there)) = (self.alive(j), self.at.get(j)) else {
                return true;
            };
            self.between(i, p, j, there)
                .is_none_or(|(amount, _, left)| amount <= left)
        })
    }

    /// The wish of `i` and the places on the rings around it, the cheapest first ([`Body::cost`]): the nearest for an item
    /// that stands at no road. Places too far from every road are none. Worked out the first time it is asked.
    fn by_cost(&self, i: usize) -> &[(f64, Point)] {
        let Some(body) = self.bodies.get(i) else {
            return &[];
        };
        if let Some(places) = body.places.get() {
            return places;
        }
        // outside of the lock, as the costs are worked out side by side
        let rings: Vec<Point> = self.rings(i).collect();
        let mut out: Vec<(f64, Point)> = rings
            .into_par_iter()
            .filter_map(|p| Some((body.cost(p)?, p)))
            .collect();
        // a stable sort: of two that cost the same the earlier on the rings goes first
        if body.item.road.is_some() {
            out.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        body.places.get_or_init(|| out)
    }

    /// The wish of `i`, then the places on rings of [`RING_M`] around it within its reach, nearest first, sixteen
    /// around each ring.
    fn rings(&self, i: usize) -> impl Iterator<Item = Point> + '_ {
        let body = self.bodies.get(i);
        let (wish, reach) = body.map_or(((0.0, 0.0), 0.0), |b| (b.item.wish.centre, b.reach));
        (0_u32..)
            .map(|k| (k, RING_M * f64::from(k)))
            .take_while(move |(_, r)| *r <= reach)
            .flat_map(move |(k, r)| {
                let ways = if k == 0 { 1 } else { DIRECTIONS };
                (0..ways).map(move |d| {
                    let turn = f64::from(d) * std::f64::consts::TAU / f64::from(DIRECTIONS);
                    (wish.0 + r * turn.sin(), wish.1 + r * turn.cos())
                })
            })
    }

    /// Whether `i` may stand at `p`: it is free there, the way from its wish crosses no road that `cross` does not
    /// allow, and the caller says it stands.
    fn ok(
        &self,
        i: usize,
        p: Point,
        stands: &(dyn Fn(usize, Point) -> bool + Sync),
        cross: Cross,
    ) -> bool {
        let Some(body) = self.bodies.get(i) else {
            return false;
        };
        let wish = body.item.wish.centre;
        let over = match cross {
            Cross::NoRoad => self.space.crosses_road(wish, p),
            Cross::SmallRoads => self.space.crosses_main_road(wish, p),
            Cross::AnyRoad => false,
        };
        !over && self.free(i, p) && stands(body.index, p)
    }

    /// Asks the caller about the place of `i` unless it did already. A place refused is left for the nearest place of
    /// the rings where it may stand; without one it goes.
    fn settle(&mut self, i: usize, stands: &(dyn Fn(usize, Point) -> bool + Sync)) {
        let (Some(body), Some(&at)) = (self.bodies.get(i), self.at.get(i)) else {
            return;
        };
        if self.stood.get(i).copied().flatten() == Some(at) {
            return;
        }
        let index = body.index;
        let found = stands(index, at).then_some(at).or_else(|| {
            let places = self.by_cost(i).iter().map(|(_, p)| *p);
            first_of(places.filter(|&p| distance(p, at) > 1e-9), |p| {
                self.ok(i, p, stands, Cross::NoRoad)
            })
        });
        match found {
            Some(p) => {
                if let (Some(slot), Some(stood)) = (self.at.get_mut(i), self.stood.get_mut(i)) {
                    *slot = p;
                    *stood = Some(p);
                }
            }
            None => self.drop(i, WhyDropped::NoStanding),
        }
    }

    fn drop(&mut self, i: usize, why: WhyDropped) {
        if let Some(gone) = self.gone.get_mut(i) {
            *gone = Some(why);
        }
    }

    /// Takes out the losers of the conflicts and asks about the places of those in none; whether there was a
    /// conflict.
    fn judge(&mut self, stands: &(dyn Fn(usize, Point) -> bool + Sync)) -> bool {
        let pushes = self.pushes();
        let n = self.bodies.len();
        let score = |i: usize| {
            let worth = self.bodies.get(i).map_or(0.0, |b| b.worth);
            worth / (1.0 + pushes.total.get(i).copied().unwrap_or(0.0))
        };
        let mut lost_to: Vec<Vec<usize>> = vec![Vec::new(); n];
        let better = |a: usize, b: usize| score(a).total_cmp(&score(b)).then(b.cmp(&a)).is_gt();
        let mut conflicted = pushes.fixed.clone();
        for &(a, b) in &pushes.pairs {
            let (winner, loser) = if better(a, b) { (a, b) } else { (b, a) };
            if let Some(list) = lost_to.get_mut(loser) {
                list.push(winner);
            }
            for i in [a, b] {
                if let Some(c) = conflicted.get_mut(i) {
                    *c = true;
                }
            }
        }
        // the better ones are decided first, so that it is known whether they go
        let mut ranked: Vec<usize> = (0..n).filter(|&i| self.alive(i)).collect();
        ranked.sort_by(|&a, &b| score(b).total_cmp(&score(a)).then(a.cmp(&b)));
        for i in ranked {
            let beaten = lost_to
                .get(i)
                .is_some_and(|to| to.iter().any(|&j| self.alive(j)));
            if pushes.fixed.get(i).copied().unwrap_or(false) || beaten {
                self.drop(i, WhyDropped::NoRoom);
            }
        }
        for i in 0..n {
            if self.alive(i) && !conflicted.get(i).copied().unwrap_or(false) {
                self.settle(i, stands);
            }
        }
        conflicted.contains(&true)
    }

    /// The end of the rounds: what is in a conflict goes, the rest is asked about.
    fn give_up(&mut self, stands: &(dyn Fn(usize, Point) -> bool + Sync)) {
        let pushes = self.pushes();
        let mut conflicted = pushes.fixed;
        for (a, b) in pushes.pairs {
            for i in [a, b] {
                if let Some(c) = conflicted.get_mut(i) {
                    *c = true;
                }
            }
        }
        for (i, hit) in conflicted.into_iter().enumerate() {
            if hit && self.alive(i) {
                self.drop(i, WhyDropped::NoRoom);
            }
        }
        for i in 0..self.bodies.len() {
            if self.alive(i) {
                self.settle(i, stands);
            }
        }
    }

    /// Each item without a place tries its wish and the rings around it once more on what is left, the more important
    /// first.
    fn again(&mut self, stands: &(dyn Fn(usize, Point) -> bool + Sync)) {
        let mut left: Vec<usize> = (0..self.bodies.len())
            .filter(|&i| self.gone.get(i).is_some_and(Option::is_some))
            .collect();
        let worth = |i: usize| self.bodies.get(i).map_or(0.0, |b| b.worth);
        left.sort_by(|&a, &b| worth(b).total_cmp(&worth(a)).then(a.cmp(&b)));
        for i in left {
            let places = self.by_cost(i).iter().map(|(_, p)| *p);
            let found = first_of(places, |p| self.ok(i, p, stands, Cross::NoRoad));
            if let Some(p) = found
                && let (Some(slot), Some(gone)) = (self.at.get_mut(i), self.gone.get_mut(i))
            {
                *slot = p;
                *gone = None;
            }
        }
    }

    /// Each placed item takes the cheapest place of the rings where it may stand, which is the nearest one to its wish for
    /// an item that stands at no road, if that is at least [`BACK_M`] cheaper than where the pushes left it. One pass, the
    /// more important first. An item that is still too far from every road then goes.
    fn pull_back(&mut self, stands: &(dyn Fn(usize, Point) -> bool + Sync)) {
        let mut placed: Vec<usize> = (0..self.bodies.len()).filter(|&i| self.alive(i)).collect();
        let worth = |i: usize| self.bodies.get(i).map_or(0.0, |b| b.worth);
        placed.sort_by(|&a, &b| worth(b).total_cmp(&worth(a)).then(a.cmp(&b)));
        for i in placed {
            let (Some(body), Some(&at)) = (self.bodies.get(i), self.at.get(i)) else {
                continue;
            };
            let cost = body.cost(at);
            let near = cost.unwrap_or(f64::INFINITY) - BACK_M;
            if near <= 0.0 {
                continue;
            }
            let cheaper = (self.by_cost(i).iter())
                .take_while(|(cost, _)| *cost <= near)
                .map(|(_, p)| *p);
            let found = first_of(cheaper, |p| self.ok(i, p, stands, Cross::NoRoad));
            match (found, self.at.get_mut(i)) {
                (Some(p), Some(slot)) => *slot = p,
                _ if cost.is_none() => self.drop(i, WhyDropped::NoRoom),
                _ => {}
            }
        }
    }
}

/// Whether the item is made of numbers and a size a building can have.
fn sound(item: &Item) -> bool {
    numbers(&item.wish).iter().all(|v| v.abs() <= LIMIT)
        && item
            .road
            .is_none_or(|road| (0.0..=LIMIT).contains(&road.wall_m))
        && item.wish.half.0.hypot(item.wish.half.1) <= SIZE_MAX_M
}

fn key(a: &Item, b: &Item) -> std::cmp::Ordering {
    let values = |i: &Item| {
        let r = numbers(&i.wish);
        let road = i
            .road
            .map_or((-1.0, -1.0), |road| (road.wall_m, road.most_m));
        [
            r[0], r[1], r[2], r[3], r[4], r[5], i.reach_m, i.worth, road.0, road.1,
        ]
    };
    a.site
        .cmp(&b.site)
        .then_with(|| {
            values(a)
                .iter()
                .zip(values(b))
                .map(|(x, y)| x.total_cmp(&y))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .then(a.row_house.cmp(&b.row_house))
}

fn field<'a>(items: &[Item], space: &'a Space) -> Field<'a> {
    let mut order: Vec<(usize, Item)> = items.iter().copied().enumerate().collect();
    order.retain(|(_, item)| sound(item));
    order.sort_by(|a, b| key(&a.1, &b.1).then(a.0.cmp(&b.0)));
    let finite = |v: f64, most: f64| if v > 0.0 { v.min(most) } else { 0.0 };
    let mut bodies: Vec<Body> = order
        .into_iter()
        .map(|(index, item)| {
            let reach = finite(item.reach_m, REACH_MAX_M);
            let radius = item.wish.half.0.max(0.0).hypot(item.wish.half.1.max(0.0));
            let around = reach + radius + REACH_M;
            let c = item.wish.centre;
            let mut body = Body {
                item,
                index,
                reach,
                worth: finite(item.worth, LIMIT),
                radius,
                parts: space.within([c.0 - around, c.1 - around], [c.0 + around, c.1 + around]),
                near: Vec::new(),
                roads: item.road.map_or_else(Vec::new, |road| {
                    let far = reach + radius + road.wall_m + ROADS_M;
                    let mut lines =
                        space.road_lines([c.0 - far, c.1 - far], [c.0 + far, c.1 + far]);
                    // the nearest first, which spares most of the others a closer look
                    lines.sort_by(|one, other| {
                        let away = |line: &(Point, Point)| segment_distance(c, line.0, line.1);
                        away(one).total_cmp(&away(other))
                    });
                    lines
                }),
                road_m: None,
                places: OnceLock::new(),
            };
            // measured however far it is: a limit in its place would make every place, the wish as well, one too far off
            body.road_m =
                (item.road).and_then(|road| Some(road.wall_m.max(body.to_road(c, f64::INFINITY)?)));
            body
        })
        .collect();
    let tree = RTree::bulk_load(
        bodies
            .iter()
            .enumerate()
            .map(|(i, b)| GeomWithData::new([b.item.wish.centre.0, b.item.wish.centre.1], i))
            .collect(),
    );
    let largest = bodies
        .iter()
        .map(|b| b.reach + b.radius)
        .fold(0.0, f64::max);
    let gap = Obstacle::Building.distance_m();
    let near: Vec<Vec<usize>> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let c = body.item.wish.centre;
            let own = body.reach + body.radius;
            let out = own + largest + gap;
            let area = AABB::from_corners([c.0 - out, c.1 - out], [c.0 + out, c.1 + out]);
            let mut found: Vec<usize> = tree
                .locate_in_envelope_intersecting(area)
                .map(|f| f.data)
                .filter(|&j| {
                    j != i
                        && bodies.get(j).is_some_and(|other| {
                            distance(c, other.item.wish.centre)
                                <= own + other.reach + other.radius + gap
                        })
                })
                .collect();
            found.sort_unstable();
            found
        })
        .collect();
    for (body, near) in bodies.iter_mut().zip(near) {
        body.near = near;
    }
    let n = bodies.len();
    Field {
        space,
        at: bodies.iter().map(|b| b.item.wish.centre).collect(),
        gone: vec![None; n],
        stood: vec![None; n],
        bodies,
    }
}

/// The nearest place one item may stand on the space as it is: its wish first, then the rings of [`RING_M`] around it
/// within its reach, sixteen around each — the places [`spread`] tries. `stands(item, centre)` is asked as there.
///
/// The places of the rings are asked side by side ([`first_of`]); of those that take it the first in order stands, so that
/// the answer does not depend on how many threads ask.
///
/// Where `cross` allows it, the way from the wish may go over the centre line of a road: an item otherwise never stands
/// on the other side of one. The road itself is an obstacle as ever, its strip as much as any.
#[must_use]
pub fn nearest(
    item: Item,
    space: &Space,
    stands: &(dyn Fn(usize, Point) -> bool + Sync),
    cross: Cross,
) -> Option<Point> {
    let one = [item];
    let field = field(&one, space);
    // the wish first: it is the nearest place of all, and usually the one that stands
    if let Some(first) = field.rings(0).next()
        && field
            .bodies
            .first()
            .is_some_and(|b| b.off_road(first, ROADS_M) <= 0.0)
        && field.ok(0, first, stands, cross)
    {
        return Some(first);
    }
    let places = field.by_cost(0).iter().map(|(_, p)| *p);
    first_of(places, |p| field.ok(0, p, stands, cross))
}

/// Places the items where there is room (see the module): the fate of each, in their order.
///
/// `stands(item, centre)` says whether the item of that number can be there; it is asked only about free places, once
/// for each place where an item comes to rest (again if it is pushed away from it), and about the places of the rings of
/// an item that goes and of an item that is pulled back. Where it says no, the item takes the nearest free place to
/// its wish, on rings 2 m apart and 16 directions within its reach, where it says yes, and goes if there is none. The
/// places of one item are asked side by side and of those that take it the first in order stands, so that a place after
/// that one may be asked too; the answer does not depend on how many threads ask. An item that is no numbers, or larger
/// than 2 km, is dropped.
#[must_use]
pub fn spread(
    items: &[Item],
    space: &Space,
    stands: &(dyn Fn(usize, Point) -> bool + Sync),
) -> Vec<Fate> {
    let mut field = field(items, space);
    field.steps(STEPS);
    let mut settled = false;
    for _ in 0..ROUNDS {
        if !field.judge(stands) {
            settled = true;
            break;
        }
        field.steps(STEPS_PER_ROUND);
    }
    if !settled {
        field.give_up(stands);
    }
    field.again(stands);
    field.pull_back(stands);
    let mut fates = vec![Fate::Dropped(WhyDropped::NoRoom); items.len()];
    for (i, body) in field.bodies.iter().enumerate() {
        let (Some(fate), Some(&at)) = (fates.get_mut(body.index), field.at.get(i)) else {
            continue;
        };
        *fate = match field.gone.get(i).copied().flatten() {
            Some(why) => Fate::Dropped(why),
            None => Fate::At(at),
        };
    }
    fates
}
