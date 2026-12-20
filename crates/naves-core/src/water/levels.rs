// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water levels of a map (spec 2026-11-28, 5.4): the surface along every reach of the flow network, the bank top
//! above it, and the level of every lake.
//!
//! **One model with the corridor** (ruling F2, corridor design 4.3). The fit is made on the **bank top**, and the water
//! follows from it: the surface of a reach is its bank top less [`BANK_FREEBOARD_M`], and its bed is the bank top less
//! `Channel::depth_m`. A river therefore carries 1.7 m of water and a stream 0.3 m, and a creek, whose channel is 0.4 m
//! deep, none at all — which is why it has no surface. The bank top is what the corridor plan's bank ties hold roads and
//! tracks to, [`Levels::bank_top`].
//!
//! **The profile of a reach** is built in three steps, each of them linear in the reach's length:
//!
//! 1. the terrain is sampled every [`SAMPLE_M`] metres along the reach, and a *pool adjacent violators* fit makes that
//!    series non-increasing downstream: where the ground rises again, the pool behind the sill is flat at the mean of
//!    what it holds (spec 5.4);
//! 2. the water may not fall faster than its class's pitch ([`RIVER_MAX_PITCH_DEG`], [`STREAM_MAX_PITCH_DEG`]) between
//!    two knots, but at a **joint** of the piece lattice ([`JOINT_M`]) by one piece's worth of it more, and at a **step**
//!    (a waterfall, a weir, a lock gate) by any amount. A stretch the ground falls faster than that is banked up to the
//!    pitch and comes down a joint at a time, which is the "several small steps, each at a piece joint" of the design;
//! 3. the level at the reach's two ends is what it flows into: the surface of the reach below it at a confluence, the
//!    level of the lake at a lake. Where that needs the reach to stand lower than its own fit, the bed is **cut** and the
//!    depth of the cut is written down ([`Levels::bed_cut`]); where it needs it higher — a tributary that comes out below
//!    the water it joins — the banks are built up instead.
//!
//! **Order** (ruling F12). Every reach is first fitted on its own, and every node of the network is then given the one
//! level the reaches that meet there share:
//!
//! - water that **runs on** through a node, or **splits** at one, keeps the level it arrives with, and the reaches that
//!   leave take it as their start;
//! - at a **confluence** it is the surface of the reach it flows into, which is the main reach's own surface there: the
//!   tributary's mouth is held to it;
//! - at the **rejoin of a braid** — two branches that arrive from the node the water split at — it is the lower of the two
//!   branches' own levels, so that neither has to flow uphill, and the other branch's bed is cut for it. A braid is no
//!   loop: nothing is cut;
//! - at a node that lies in the water of a **lake**, it is the lake's level, whatever the ground of the reaches there is;
//! - water that leaves the map ends at the lower of the levels that arrive.
//!
//! The level of a node is then raised until no reach of the map would rise into what it flows into: a stretch drawn
//! against the terrain backs its water up along its own line. A loop that leads back into itself was already
//! cut by the network ([`crate::water::network::Reach::cut`]), and a cut reach is solved as an end.
//!
//! **The two ends of a reach are held exactly**: what a reach flows into is not moved for it. Where a reach is drawn
//! against the terrain on its own — a way OpenStreetMap draws uphill out of a lake, say — the water still may not rise,
//! so the top of the reach takes the level below it rather than the lake's.
//!
//! **The network the solve runs on** is the one [`crate::water::network::FlowNetwork::with_lines`] hands back: the terrain
//! is sampled along the line the corridor step moved the reach to, so a reach moved up a valley side gets a deeper cut
//! instead of a level above its own mouth.
//!
//! No input makes it panic: a reach of no length is one knot, a terrain model with cells of no height fills those from
//! their neighbours, a reach whose every sample is missing gets no level, and the work is linear in the length of the
//! reaches and bounded by [`MAX_SAMPLES`] knots each. The result is the same for the same input.

use std::collections::BTreeMap;

use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::water::BANK_FREEBOARD_M;
use crate::water::network::{FlowNetwork, NodeRef, Reach};

/// How often the terrain is sampled along a reach, in metres: fine enough to find a scarp, coarse enough for a whole
/// map's water to stay a few hundred thousand samples (water plan Task 4).
pub const SAMPLE_M: f64 = 2.0;

/// How many knots a reach gets at most. A reach longer than [`SAMPLE_M`] × this is sampled further apart, so that a line
/// that is no line cannot buy unbounded work (the map of an 8 km terrain is far below it).
pub const MAX_SAMPLES: usize = 40_000;

/// The lattice the pieces of a reach meet on, in metres: the longest line piece of the water catalog, `river_24_24` and
/// `stream_14_24`, whose shorter siblings (6 m and 12 m) cut a piece of that length into whole pieces.
///
/// It is a constant of this solve rather than a length the surface pieces choose (water plan Task 6): a joint is where
/// the water may fall by one piece's worth of pitch more than its class allows along the stretch it lies on.
pub const JOINT_M: f64 = 24.0;

/// The steepest a river's water surface may run, in degrees: about the median pitch of the vanilla `river_24` pieces
/// (spec 2026-11-28, 5.4).
pub const RIVER_MAX_PITCH_DEG: f64 = 1.5;

/// The steepest a stream's water surface may run, in degrees: about the median pitch of the vanilla `stream_14` pieces.
/// A creek's bed is a `stream_14` shape and keeps the same pitch.
pub const STREAM_MAX_PITCH_DEG: f64 = 2.2;

/// The water surface and the bank top of every reach of a map, and the level of every lake.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Levels {
    /// The water surface of every reach that carries water, by its id, as knots in (metres from where the water enters
    /// the reach, metres of height) pairs in ascending order. A creek carries no surface and has no entry here.
    pub reach_surface: BTreeMap<String, Vec<(f64, f64)>>,
    /// The bank top of every reach, creeks included, by its id, as knots in the same form. It is the profile the corridor
    /// plan's bank ties hold roads and tracks to.
    pub reach_bank_top: BTreeMap<String, Vec<(f64, f64)>>,
    /// The level of every lake that has one, by its id: a lake, a pond or a reservoir. The area of a river has no level of
    /// its own, and a lake the terrain model gives no height along its outline gets none either.
    pub lake_level: BTreeMap<String, f64>,
    /// The reaches whose bed had to be cut, and how deep the cut went in metres, by ascending reach id: a reach whose
    /// mouth is held to a lower level than its own fit gives it.
    pub bed_cut: Vec<(String, f64)>,
}

impl Levels {
    /// The bank top of the reach `reach` at `along_m` metres from where the water enters it, in metres: the surface of
    /// the reach plus [`BANK_FREEBOARD_M`], and for a creek, which carries no surface, the top of its banks.
    ///
    /// `None` for a reach the solve does not know and for a position that is not a number. A position before the reach's
    /// start or past its end is read at that end.
    #[must_use]
    pub fn bank_top(&self, reach: &str, along_m: f64) -> Option<f64> {
        if !along_m.is_finite() {
            return None;
        }
        let knots = self.reach_bank_top.get(reach)?;
        let (&first, &last) = (knots.first()?, knots.last()?);
        if along_m <= first.0 {
            return Some(first.1);
        }
        if along_m >= last.0 {
            return Some(last.1);
        }
        // the knot the position falls on, and the one it falls before
        let after = knots.partition_point(|&(along, _)| along <= along_m);
        let (before, next) = (
            knots.get(after.saturating_sub(1))?,
            knots.get(after).unwrap_or(&last),
        );
        let span = next.0 - before.0;
        if !span.is_finite() || span <= 0.0 {
            return Some(next.1);
        }
        let t = (along_m - before.0) / span;
        Some(before.1 + (next.1 - before.1) * t)
    }
}

/// The water surface and the bank top along every reach of `net`, and the level of every lake, over the terrain `base`.
///
/// The network is the one the corridor step hands back (they are the lines the terrain is sampled along), and the terrain
/// is the map the water lies on. Every reach gets a bank top; the reaches that carry water get a surface as well.
#[must_use]
pub fn water_levels(net: &FlowNetwork, base: &Heightmap) -> Levels {
    let lake_level = lake_levels(net, base);
    let mut fits: Vec<Option<Fit>> = net
        .reaches
        .iter()
        .map(|reach| Fit::of(reach, base))
        .collect();
    let mut levels = Levels {
        lake_level,
        ..Levels::default()
    };
    let mut nodes = node_levels(net, &fits, &levels);
    settle(net, &fits, &levels, &mut nodes);
    for (index, reach) in net.reaches.iter().enumerate() {
        let Some(fit) = fits.get_mut(index).and_then(Option::as_mut) else {
            continue;
        };
        let start = start_pin(net, &levels, &nodes, reach);
        let end = end_pin(&levels, &nodes, reach);
        fit.pin(start, end);
        if let Some(cut) = fit.cut() {
            levels.bed_cut.push((reach.id.clone(), cut));
        }
        let bank = fit.knots();
        if !matches!(reach.class, WaterClass::Creek) {
            let surface: Vec<(f64, f64)> = bank
                .iter()
                .map(|&(along, z)| (along, z - BANK_FREEBOARD_M))
                .collect();
            levels.reach_surface.insert(reach.id.clone(), surface);
        }
        levels.reach_bank_top.insert(reach.id.clone(), bank);
    }
    // the cuts are in the order of the reaches, and a report reads them by id
    levels.bed_cut.sort_by(|a, b| a.0.cmp(&b.0));
    levels
}

/// The level of every lake of `net` that has one: the median of the terrain along the parts of its outline that lie on
/// the map (spec 2026-11-28, 5.5).
///
/// A lake the terrain model has no height along gets no level: no reach of it is held to a level that is not there.
#[must_use]
fn lake_levels(net: &FlowNetwork, base: &Heightmap) -> BTreeMap<String, f64> {
    let mut levels = BTreeMap::new();
    for lake in &net.lakes {
        if !lake.has_level() {
            continue;
        }
        let mut heights: Vec<f64> = Vec::new();
        for part in &lake.level_from {
            let (along, ground, _length) = samples(part, base);
            heights.extend(
                along
                    .iter()
                    .zip(&ground)
                    .filter_map(|(_, height)| height.is_finite().then_some(*height)),
            );
        }
        heights.sort_by(f64::total_cmp);
        if let Some(level) = median(&heights) {
            levels.insert(lake.id.clone(), level);
        }
    }
    levels
}

/// The median of `sorted`, or `None` when there is nothing to take the median of. An even number of heights gives the
/// middle of the two in the middle.
fn median(sorted: &[f64]) -> Option<f64> {
    let count = sorted.len();
    let middle = count.checked_div(2)?;
    if count.checked_rem(2)? == 0 {
        let below = sorted.get(middle.checked_sub(1)?)?;
        let above = sorted.get(middle)?;
        Some(f64::midpoint(*below, *above))
    } else {
        sorted.get(middle).copied()
    }
}

/// The level the reaches that meet at a node share: the bank top there, by node id.
///
/// It is one number per node, which is what makes the reaches agree at a confluence and at a split alike:
///
/// - where water **splits** (one reach arrives, two or more leave) and at a node a reach simply runs on through, the
///   level is the arriving reach's own; the reaches that leave take it as their start;
/// - at a **confluence** (two or more arrive, one leaves) it is the leaving reach's own start, which is the surface the
///   water of the main reach has there: the tributary's mouth is held to it;
/// - at the **rejoin of a braid** — two branches that arrive from the same node the water split at — it is the lower of
///   the two branches' own levels, so that neither has to flow uphill (ruling F12);
/// - where two reaches end in nothing (the water leaves the map), it is the lower of their two levels;
/// - where the node lies in the water of a lake, it is the lake's level, whatever the ground there is.
///
/// A node a reach has no neighbour at, or an end the map cut ([`crate::roadnet::NO_NODE`]), gets no level.
///
/// The levels are raised after this, where a reach would otherwise rise into what it flows into.
fn node_levels(net: &FlowNetwork, fits: &[Option<Fit>], levels: &Levels) -> BTreeMap<i64, f64> {
    let mut arriving: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    let mut leaving: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    let mut places: BTreeMap<i64, Pt> = BTreeMap::new();
    for (index, reach) in net.reaches.iter().enumerate() {
        for (end, slot) in [(0_usize, reach.points.first()), (1, reach.points.last())] {
            let (Some(node), Some(&at)) = (reach.nodes.get(end).copied(), slot) else {
                continue;
            };
            if !joins(node) {
                continue;
            }
            places.entry(node).or_insert(at);
            let map = if end == 0 {
                &mut leaving
            } else {
                &mut arriving
            };
            map.entry(node).or_default().push(index);
        }
    }
    let mut level: BTreeMap<i64, f64> = BTreeMap::new();
    for node in arriving
        .keys()
        .chain(leaving.keys())
        .copied()
        .collect::<Vec<_>>()
    {
        // a node in the water of a lake is at that lake's level: the lake is the water there, whatever the ground of
        // the reaches that meet at the node is
        if let Some(at) = places.get(&node).copied()
            && let Some(lake) = lake_at(net, levels, at)
        {
            level.insert(node, lake + BANK_FREEBOARD_M);
            continue;
        }
        let into = arriving.get(&node).map_or(&[][..], Vec::as_slice);
        let out = leaving.get(&node).map_or(&[][..], Vec::as_slice);
        let start_of = |reach: &usize| {
            fits.get(*reach)
                .and_then(Option::as_ref)
                .and_then(Fit::own_start)
        };
        let end_of = |reach: &usize| {
            fits.get(*reach)
                .and_then(Option::as_ref)
                .and_then(Fit::own_end)
        };
        let value = if into.is_empty() {
            // a spring: the water starts where its reach does
            out.iter().filter_map(start_of).reduce(f64::min)
        } else if into.len() >= 2 && braid_rejoin(net, into) {
            // the rejoin of a braid: the lower of the two branches wins (ruling F12)
            into.iter().filter_map(end_of).reduce(f64::min)
        } else if out.len() == 1 && into.len() >= 2 {
            // a confluence: the surface the water of the reach it flows into has there
            out.iter().filter_map(start_of).reduce(f64::min)
        } else if out.is_empty() {
            // water that leaves the map: the lower of what arrives
            into.iter().filter_map(end_of).reduce(f64::min)
        } else {
            // water that runs on, or splits: the level it arrives with
            into.iter().filter_map(end_of).reduce(f64::min)
        };
        if let Some(value) = value.filter(|value| value.is_finite()) {
            level.insert(node, value);
        }
    }
    level
}

/// Whether the reaches `arriving` at a node are the two (or more) branches of a **braid**: they come from a node the
/// water split at, so at least two of them start at the same node.
fn braid_rejoin(net: &FlowNetwork, arriving: &[usize]) -> bool {
    let mut starts: Vec<i64> = Vec::new();
    for reach in arriving {
        let Some(start) = net.reaches.get(*reach).map(|reach| reach.nodes) else {
            continue;
        };
        let Some(&node) = start.first().filter(|node| joins(**node)) else {
            continue;
        };
        if starts.contains(&node) {
            return true;
        }
        starts.push(node);
    }
    false
}

/// The level the reach `reach` starts at: the node it starts at, or the lake its start lies in (water that leaves a
/// lake starts at the lake's level, spec 5.4).
fn start_pin(
    net: &FlowNetwork,
    levels: &Levels,
    nodes: &BTreeMap<i64, f64>,
    reach: &Reach,
) -> Option<f64> {
    if let Some(level) = reach
        .points
        .first()
        .and_then(|&start| lake_at(net, levels, start))
    {
        return Some(level + BANK_FREEBOARD_M);
    }
    reach
        .nodes
        .first()
        .copied()
        .filter(|node| joins(*node))
        .and_then(|node| nodes.get(&node).copied())
}

/// The level the reach `reach` ends at: the surface of what it flows into, or the lake its end lies in.
fn end_pin(levels: &Levels, nodes: &BTreeMap<i64, f64>, reach: &Reach) -> Option<f64> {
    match &reach.downstream {
        Some(NodeRef::Lake(id)) => levels
            .lake_level
            .get(id)
            .map(|level| level + BANK_FREEBOARD_M),
        Some(NodeRef::Reach(_, _)) => reach
            .nodes
            .get(1)
            .copied()
            .filter(|node| joins(*node))
            .and_then(|node| nodes.get(&node).copied()),
        None => None,
    }
}

/// The level the reach `reach` ends at: what it flows into, or its own end where nothing takes it.
fn end_level(levels: &Levels, nodes: &BTreeMap<i64, f64>, reach: &Reach, fit: &Fit) -> Option<f64> {
    end_pin(levels, nodes, reach).or_else(|| fit.own_end())
}

/// Raises the level of a node until no reach of the map would have to rise downstream: where a reach's mouth stands
/// higher than the level at the node it starts at, the water backs up along the reach and the level at that node with
/// it, which is how a stretch drawn against the terrain is solved instead of flowing uphill (ruling F12).
///
/// Every pass only raises a level and every level is bounded above by the highest of the reaches' own ends, so the
/// passes end; a map on which no reach rises needs one.
fn settle(
    net: &FlowNetwork,
    fits: &[Option<Fit>],
    levels: &Levels,
    nodes: &mut BTreeMap<i64, f64>,
) {
    for _pass in 0..net.reaches.len().max(1) {
        let mut changed = false;
        for (index, reach) in net.reaches.iter().enumerate() {
            let Some(fit) = fits.get(index).and_then(Option::as_ref) else {
                continue;
            };
            let Some(end) = end_level(levels, nodes, reach, fit) else {
                continue;
            };
            let Some(node) = reach.nodes.first().copied().filter(|node| joins(*node)) else {
                continue;
            };
            let start = nodes.get(&node).copied();
            if start.is_some_and(|start| end > start) {
                nodes.insert(node, end);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// The water level of the lake that holds `at`, in metres, if a lake with a level holds it.
fn lake_at(net: &FlowNetwork, levels: &Levels, at: Pt) -> Option<f64> {
    net.lakes
        .iter()
        .filter(|lake| levels.lake_level.contains_key(&lake.id))
        .find(|lake| lake.holds(at))
        .and_then(|lake| levels.lake_level.get(&lake.id).copied())
}

/// Whether `node` is a node of the network at all: an end the map cut has [`crate::roadnet::NO_NODE`].
fn joins(node: i64) -> bool {
    node != crate::roadnet::NO_NODE
}

/// One reach with its samples and the profiles the solve makes of them.
struct Fit {
    /// How far each knot lies from where the water enters the reach, in metres, ascending.
    along: Vec<f64>,
    /// The largest fall allowed from knot `i` to knot `i + 1`, in metres; one more than the knots have intervals.
    drop: Vec<f64>,
    /// The bank top the reach's own fit gives it, before it is held to what it flows into.
    own: Vec<f64>,
    /// The bank top it gets once it is held there.
    bank: Vec<f64>,
}

impl Fit {
    /// The samples of `reach` over `base`, and the bank top it makes of them on its own.
    ///
    /// `None` for a reach of no samples and for one the terrain model has no height along at all: no level can be fitted
    /// there, and none is made up.
    fn of(reach: &Reach, base: &Heightmap) -> Option<Fit> {
        let (along, mut ground, length) = samples(&reach.points, base);
        if along.is_empty() {
            return None;
        }
        if !ground.iter().any(|height| height.is_finite()) {
            tracing::warn!(
                "the terrain model has no height along {}, so the water of it gets no level",
                reach.id
            );
            return None;
        }
        fill_gaps(&mut ground);
        // a step is a share of the reach's length, which stays on the line when the corridor step moves it
        let steps: Vec<f64> = reach.steps.iter().map(|step| step.0 * length).collect();
        let drop = drop_caps(&along, reach.class, &steps);
        let own = banked(&pool_fit(&ground), &drop);
        Some(Fit {
            along,
            drop,
            bank: own.clone(),
            own,
        })
    }

    /// The bank top the reach's own fit starts at.
    fn own_start(&self) -> Option<f64> {
        self.own.first().copied()
    }

    /// The bank top it ends at.
    fn own_end(&self) -> Option<f64> {
        self.own.last().copied()
    }

    /// Holds the reach to the level it starts at and the level it ends at.
    ///
    /// The **end** comes first and is held exactly: what a reach flows into is not moved for it, so the water above is
    /// cut down to reach it, a joint and a step at a time. The **start** is held afterwards: the top of the reach is cut
    /// down to the level at the node it starts at, or, where that level stands higher, the water backs up along the
    /// reach and stands no lower than the fall from that node allows.
    fn pin(&mut self, start: Option<f64>, end: Option<f64>) {
        let count = self.own.len();
        if count == 0 {
            return;
        }
        let last = count.saturating_sub(1);
        let own_end = self.own.get(last).copied().unwrap_or(0.0);
        // 1. the end: walked from the mouth upwards, each knot as high as its own fit but no higher than the fall down to
        //    the knot below it allows
        let mut out: Vec<f64> = Vec::with_capacity(count);
        out.push(end.unwrap_or(own_end));
        for index in (0..last).rev() {
            let below = out.last().copied().unwrap_or(own_end);
            let cap = self.drop.get(index).copied().unwrap_or(f64::INFINITY);
            let own = self.own.get(index).copied().unwrap_or(below);
            out.push(held_below(own, below, cap));
        }
        out.reverse();
        if out.len() != count {
            self.bank.clone_from(&self.own);
            return;
        }
        // 2. the start: the water of the reach stands at the level of the node it starts at
        let mouth = out.get(last).copied().unwrap_or(own_end);
        let start = start
            .filter(|start| start.is_finite())
            // the water may not rise into what it flows into, whatever the level at the node is
            .map(|start| start.max(mouth));
        if let Some(start) = start {
            let top = out.first().copied().unwrap_or(start);
            if start > top {
                // the water backs up: no knot stands lower than the fall from the node allows, and the knot below it
                // keeps the pitch
                let mut floor: Vec<f64> = Vec::with_capacity(count);
                floor.push(start);
                let mut fall = 0.0;
                for index in 1..count {
                    fall += self
                        .drop
                        .get(index.saturating_sub(1))
                        .copied()
                        .unwrap_or(f64::INFINITY);
                    floor.push(start - fall);
                }
                let mut below = mouth;
                for index in (0..last).rev() {
                    let cap = self.drop.get(index).copied().unwrap_or(f64::INFINITY);
                    let own = out.get(index).copied().unwrap_or(below);
                    let floor = floor.get(index).copied().unwrap_or(f64::NEG_INFINITY);
                    let limit = if cap.is_finite() {
                        below + cap
                    } else {
                        f64::INFINITY
                    };
                    let value = own.max(floor).min(limit.max(floor));
                    if let Some(slot) = out.get_mut(index) {
                        *slot = value;
                    }
                    below = value;
                }
                if let Some(slot) = out.get_mut(0) {
                    *slot = start;
                }
            } else if start < top {
                // the water is cut down to the node's level, and held there until the reach's own level takes over
                let mut previous = start;
                for (index, value) in out.iter_mut().enumerate() {
                    if index == 0 {
                        *value = start;
                        continue;
                    }
                    previous = value.min(previous);
                    *value = previous;
                }
            }
        }
        self.bank = out;
    }

    /// How deep the reach's bed had to be cut below its own fit, in metres, if it had to be cut at all.
    fn cut(&self) -> Option<f64> {
        let mut deepest: f64 = 0.0;
        for (own, bank) in self.own.iter().zip(&self.bank) {
            deepest = deepest.max(own - bank);
        }
        (deepest > 1e-9).then_some(deepest)
    }

    /// The bank top as knots of (how far along the reach, the height there).
    fn knots(&self) -> Vec<(f64, f64)> {
        self.along
            .iter()
            .zip(&self.bank)
            .map(|(&along, &z)| (along, z))
            .collect()
    }
}

/// The height `own` a knot would have, held to the knot `below` it: no lower than that knot, and no higher than the fall
/// `cap` allows down to it.
fn held_below(own: f64, below: f64, cap: f64) -> f64 {
    let highest = if cap.is_finite() {
        below + cap
    } else {
        f64::INFINITY
    };
    own.min(highest).max(below)
}

/// The banked profile of `pools`: the water may not fall faster than the class allows from one knot to the next, so the
/// ground that falls faster than that carries the surface on a bank until a joint or a step takes the drop.
fn banked(pools: &[f64], drop: &[f64]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(pools.len());
    for (index, &pool) in pools.iter().enumerate() {
        let Some(&above) = out.last() else {
            out.push(pool);
            continue;
        };
        let cap = drop.get(index.saturating_sub(1)).copied().unwrap_or(0.0);
        let lowest = if cap.is_finite() {
            above - cap
        } else {
            f64::NEG_INFINITY
        };
        out.push(pool.min(above).max(lowest));
    }
    out
}

/// The largest fall allowed between two knots of a reach of `class`: its pitch over the distance, one piece's worth of
/// pitch more where a joint of the piece lattice lies between them, and any amount where a step does (the shares in
/// `steps` are metres along the reach).
fn drop_caps(along: &[f64], class: WaterClass, steps: &[f64]) -> Vec<f64> {
    let pitch = pitch(class);
    let mut caps = Vec::with_capacity(along.len().saturating_sub(1));
    for pair in along.windows(2) {
        let (Some(&from), Some(&to)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let across = (to - from).max(0.0);
        let mut cap = pitch * across;
        if steps
            .iter()
            .any(|&step| step <= to + 1e-9 && step > from - 1e-9)
        {
            cap = f64::INFINITY;
        } else if (to / JOINT_M).floor() > (from / JOINT_M).floor() {
            cap += pitch * JOINT_M;
        }
        caps.push(cap);
    }
    caps
}

/// How steeply the pieces of `class` may run, in metres of fall per metre along.
fn pitch(class: WaterClass) -> f64 {
    let degrees = match class {
        WaterClass::River => RIVER_MAX_PITCH_DEG,
        WaterClass::Stream | WaterClass::Creek => STREAM_MAX_PITCH_DEG,
    };
    degrees.to_radians().tan()
}

/// The *pool adjacent violators* fit of `values`: the non-increasing series that a pool behind every sill makes of it, a
/// pool flat at the mean of what it holds.
///
/// The blocks are merged in one pass and read back in one: linear in the knots.
fn pool_fit(values: &[f64]) -> Vec<f64> {
    // each block: the sum of the heights it holds, and how many knots it holds
    let mut blocks: Vec<(f64, f64)> = Vec::new();
    for &value in values {
        blocks.push((value, 1.0));
        loop {
            let count = blocks.len();
            let (Some(&(sum_before, knots_before)), Some(&(sum_last, knots_last))) = (
                blocks.get(count.wrapping_sub(2)),
                blocks.get(count.wrapping_sub(1)),
            ) else {
                break;
            };
            if count < 2 || sum_before * knots_last >= sum_last * knots_before {
                break;
            }
            // a block that stands above the one before it is a violator: the two are one pool
            blocks.truncate(count.saturating_sub(2));
            blocks.push((sum_before + sum_last, knots_before + knots_last));
        }
    }
    let mut out: Vec<f64> = Vec::with_capacity(values.len());
    for &(sum, knots) in &blocks {
        let mean = if knots > 0.0 { sum / knots } else { 0.0 };
        for _ in 0..whole_count(knots) {
            out.push(mean);
        }
    }
    out.truncate(values.len());
    out
}

/// A whole number of knots as `count` names them: the pool fit counts whole knots, and never more than the reach has
/// samples.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a block of the pool fit holds a whole number of knots, and a reach has far fewer than 2^53 samples"
)]
fn whole_count(count: f64) -> usize {
    count.max(0.0) as usize
}

/// How many knots a reach of `length` metres is sampled at, the lattice being `step` metres.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the count is bounded by MAX_SAMPLES, and the step is positive"
)]
fn knot_count(length: f64, step: f64) -> usize {
    ((length / step).floor().max(0.0) as usize).saturating_add(1)
}

/// The knots along the line `points`: where each lies, in metres from the first, and the ground there of `base`.
///
/// The knots are every [`SAMPLE_M`] metres, the first and the last of the line among them, and never more than
/// [`MAX_SAMPLES`] of them: a longer line is sampled further apart. A knot the terrain model has no height for is a
/// number that is not one, which the fit fills from its neighbours ([`fill_gaps`]); a line of no length is one knot.
#[must_use]
fn samples(points: &[Pt], base: &Heightmap) -> (Vec<f64>, Vec<f64>, f64) {
    let Some(&first) = points.first() else {
        return (Vec::new(), Vec::new(), 0.0);
    };
    if points.len() < 2 {
        return (
            vec![0.0],
            vec![f64::from(base.sample(first.0, first.1).height)],
            0.0,
        );
    }
    let length: f64 = points
        .windows(2)
        .map(|pair| match pair {
            &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .filter(|length| length.is_finite())
        .sum();
    if !length.is_finite() || length <= 0.0 {
        return (
            vec![0.0],
            vec![f64::from(base.sample(first.0, first.1).height)],
            0.0,
        );
    }
    // a line too long for the sample bound is sampled further apart, and the work stays bounded
    let step = (length / whole_count_of(MAX_SAMPLES)).max(SAMPLE_M);
    let knots = knot_count(length, step);
    let mut along: Vec<f64> = Vec::with_capacity(knots);
    for knot in 0..knots {
        let at = step * whole_count_of(knot);
        along.push(at.min(length));
    }
    if along.last().is_some_and(|&last| last < length - 1e-9) {
        along.push(length);
    }
    let mut ground: Vec<f64> = Vec::with_capacity(along.len());
    let mut segment = 0_usize;
    let mut met = 0.0;
    for &wanted in &along {
        let mut placed: Option<Pt> = None;
        while let Some(pair) = points.get(segment..segment.saturating_add(2)) {
            let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                break;
            };
            let span = (b.0 - a.0).hypot(b.1 - a.1);
            if !span.is_finite() || span <= 0.0 {
                segment = segment.saturating_add(1);
                continue;
            }
            if met + span >= wanted - 1e-9 {
                let t = ((wanted - met) / span).clamp(0.0, 1.0);
                placed = Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
                break;
            }
            met += span;
            segment = segment.saturating_add(1);
        }
        let at = placed.or_else(|| points.last().copied()).unwrap_or(first);
        ground.push(f64::from(base.sample(at.0, at.1).height));
    }
    (along, ground, length)
}

/// `count` as a number of whole things: the sample bound and the knot indices, both far below 2^53.
#[expect(
    clippy::cast_precision_loss,
    reason = "the counts are bounded by MAX_SAMPLES and the knots by it, both far below 2^53"
)]
fn whole_count_of(count: usize) -> f64 {
    count as f64
}

/// Replaces the knots of `ground` that are not a number by the knot before them, or by the first knot after them where
/// the gap begins the series: a terrain model with a cell it has no height for is a gap, not a level.
fn fill_gaps(ground: &mut [f64]) {
    let mut last: Option<f64> = None;
    for value in ground.iter_mut() {
        if value.is_finite() {
            last = Some(*value);
        } else if let Some(last) = last {
            *value = last;
        }
    }
    // a gap before the first height is filled from behind
    let first = ground
        .iter()
        .copied()
        .find(|value| value.is_finite())
        .unwrap_or(0.0);
    for value in ground.iter_mut() {
        if !value.is_finite() {
            *value = first;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{banked, median, pool_fit};

    #[test]
    fn a_pool_is_flat_at_the_mean_of_what_it_holds() {
        assert_eq!(pool_fit(&[3.0, 2.0, 1.0]), vec![3.0, 2.0, 1.0]);
        // a sill: the water behind it pools flat at the mean
        assert_eq!(pool_fit(&[1.0, 2.0, 3.0]), vec![2.0, 2.0, 2.0]);
        // a pool that a higher knot above it does not reach stays a pool of its own
        assert_eq!(pool_fit(&[5.0, 1.0, 3.0]), vec![5.0, 2.0, 2.0]);
        assert_eq!(pool_fit(&[]), Vec::<f64>::new());
        assert_eq!(pool_fit(&[7.0]), vec![7.0]);
        // a long rise is one pool, at one level
        let rising: Vec<f64> = (0..10).map(f64::from).collect();
        let fitted = pool_fit(&rising);
        assert_eq!(fitted.len(), 10);
        assert!(fitted.iter().all(|z| (z - 4.5).abs() < 1e-12), "{fitted:?}");
    }

    #[test]
    fn the_water_falls_no_faster_than_its_pitch() {
        let pools = [10.0, 9.9, 9.8, 8.0, 7.9];
        let drop = [0.05, 0.05, 0.05, 0.05];
        let filled = banked(&pools, &drop);
        assert_eq!(filled.first().copied(), Some(10.0));
        // the scarp is taken a step at a time, never below what the pitch allows from the knot above
        for pair in filled.windows(2) {
            assert!(pair[0] >= pair[1] - 1e-12, "{filled:?}");
            assert!(pair[0] - pair[1] <= 0.05 + 1e-12, "{filled:?}");
        }
        // an unbounded drop (a step) takes the whole scarp at once
        let stepped = banked(&[10.0, 8.0], &[f64::INFINITY]);
        assert_eq!(stepped, vec![10.0, 8.0]);
    }

    #[test]
    fn the_median_of_an_outline() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[1.0]), Some(1.0));
        assert_eq!(median(&[1.0, 2.0]), Some(1.5));
        assert_eq!(median(&[1.0, 2.0, 3.0]), Some(2.0));
        assert_eq!(median(&[1.0, 2.0, 3.0, 4.0]), Some(2.5));
    }
}
