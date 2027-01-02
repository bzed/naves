// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The places where the ground closes a river, and the openings that let it run on.
//!
//! A road keeps the ground around it, a bridge shrinks with the scale of the map and the terrain is a grid of some metres
//! a cell: between two roads, beside one, and under a short deck the ground of the roads can close the bed of a river.
//! [`closed_rivers`] finds these places. [`open_rivers`] looks for a way for the water over the terrain's vertices from the
//! open river on one side to the open river on the other, through ground that no carriageway stands on, and digs it.

use std::collections::{BTreeMap, BTreeSet};

use crate::bridge_ends::{HOLE_MIN_M, on_deck};
use crate::bridgeground::BridgeSpan;
use crate::catalog::{PartShape, Slab};
use crate::conform::free_ends;
use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::profile::RoadStrip;
use crate::water::BANK_FREEBOARD_M;
use crate::water::crossings::Part;
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, NodeRef, Reach};
use crate::water::pieces::{RIVER_DRAWN_M, profile_at};

/// How far apart the places of a river are that are looked at, in metres.
const STEP_M: f64 = 1.0;

/// How far to each side of its line the water of a river is looked for, and in which steps, in metres.
const ACROSS_M: f64 = 8.0;
const ACROSS_STEP_M: f64 = 0.5;

/// The width of water under which a river counts as closed, in metres.
const OPEN_MIN_M: f64 = 1.0;

/// How far under the surface the ground of an opening is dug, in metres: the deepest there is a way for.
const DIG_M: [f64; 4] = [1.2, 0.8, 0.5, 0.35];

/// How many ways are tried at each depth.
const WAYS_TRIED: usize = 16;

/// How far under the surface the ground has to lie to be dug less than that, or not to count as closed, in metres.
const WET_M: f64 = 0.03;

/// How far the way for the water leaves the line of the river at most, in metres.
const ASIDE_M: f64 = 10.0;

/// How far the open river is followed on each side of a closed place to start from, in metres.
const START_M: f64 = 8.0;

/// How far the ground may lie under a carriageway for the way itself, and to make it wider, in metres. More is a hole
/// ([`HOLE_MIN_M`]).
const SAG_WAY_M: f64 = 0.95 * HOLE_MIN_M;
const SAG_WIDER_M: f64 = 0.1;

/// How far apart the places of a carriageway are that are read, and how far beside its edge, in metres.
const READ_M: f64 = 0.5;
const EDGE_M: f64 = 0.1;

/// How many slabs are laid under the road before one end of a deck at most, and at all the ends of a place together.
const APRON_STEPS: usize = 3;
const APRON_STEPS_ALL: usize = 4;

/// At how many ends of decks over one closed place slabs are tried: the choices grow with the fourth power of it.
const APRON_ENDS: usize = 8;

/// How far under the lowest place of the road a slab lies, and how far apart the lowest and the highest may be, in metres.
const APRON_UNDER_M: f64 = 0.03;
const APRON_FALL_M: f64 = 0.2;

/// How far beside a deck the line of the river may be for its road to be carried further, in metres.
const APRON_BESIDE_M: f64 = 4.0;

/// The neighbours of a vertex along the edges of the terrain's triangles, in columns and rows.
const NEIGHBOURS: [(i64, i64); 6] = [(0, 1), (1, 0), (0, -1), (-1, 0), (1, -1), (-1, 1)];

/// A stretch of a river without water to see.
#[derive(Debug, Clone, PartialEq)]
pub struct Closed {
    /// The reach.
    pub reach: String,
    /// Where it starts and ends, in metres from where the water enters the reach.
    pub from_m: f64,
    /// See [`Closed::from_m`].
    pub to_m: f64,
    /// Its middle.
    pub at: Pt,
}

/// What stands on the ground a river may be led through.
#[derive(Debug, Clone, Copy)]
pub struct Built<'a> {
    /// The roads as laid.
    pub roads: &'a [RoadStrip],
    /// The beds of the tracks: their ground does not move.
    pub rails: &'a [RoadStrip],
    /// The placed decks: a carriageway on one needs no ground.
    pub decks: &'a [BridgeSpan],
    /// The slab that can be laid under the road before the end of a deck, so that the road needs no ground there either.
    pub slab: Option<&'a Slab>,
}

/// What [`open_rivers`] has made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Opened {
    /// The vertices that were dug.
    pub dug: BTreeSet<usize>,
    /// The slabs that carry the road before the ends of decks: each is a part of the bridge it lengthens, one slab long.
    pub aprons: Vec<BridgeSpan>,
    /// The vertices that were dug where slabs carry the road, with the height each had: the ground the road does not need.
    pub carried: BTreeMap<usize, f32>,
}

/// A place on the line of a river.
struct Place {
    at: Pt,
    /// The unit vector across the line.
    across: Pt,
    /// The height of the water.
    surface: f64,
    /// Metres from the start of its reach.
    along: f64,
    /// How far under the surface the ground is dug at most there.
    deep: f64,
}

/// The places along the rivers of a map, with the ones next to each along the water.
struct Places<'a> {
    list: Vec<Place>,
    /// The places of each reach, as a range of the list.
    reaches: Vec<(&'a Reach, std::ops::Range<usize>)>,
    next: Vec<Vec<usize>>,
}

impl<'a> Places<'a> {
    /// The places of the rivers and of the parts `bridged` of other waters on a map of `extent_m`, but not where the water
    /// runs in a culvert.
    fn of(net: &'a FlowNetwork, levels: &Levels, bridged: &[Part], extent_m: f64) -> Places<'a> {
        let mut places = Places {
            list: Vec::new(),
            reaches: Vec::new(),
            next: Vec::new(),
        };
        for reach in &net.reaches {
            let river = reach.class == WaterClass::River;
            let parts: Vec<&Part> = bridged.iter().filter(|p| p.reach == reach.id).collect();
            if !river && parts.is_empty() {
                continue;
            }
            // the pieces of a river lie this much under the level that was solved, and a small bed is dug no deeper than it is
            let (drawn, deep) = if river {
                (RIVER_DRAWN_M, f64::INFINITY)
            } else {
                let [.., least] = DIG_M;
                let water = reach.channel.depth_m - BANK_FREEBOARD_M;
                (0.0, water.max(least))
            };
            let Some(knots) = levels.reach_surface.get(&reach.id) else {
                continue;
            };
            let first = places.list.len();
            let mut start = 0.0;
            for pair in reach.points.windows(2) {
                let &[a, b] = pair else { continue };
                let length = (b.0 - a.0).hypot(b.1 - a.1);
                if !(length.is_finite() && length > 0.0) {
                    continue;
                }
                let along = ((b.0 - a.0) / length, (b.1 - a.1) / length);
                let steps = (length / STEP_M).ceil().max(1.0);
                let mut k = 0.0;
                while k < steps {
                    let m = length * (k + 0.5) / steps;
                    k += 1.0;
                    let at = (a.0 + along.0 * m, a.1 + along.1 * m);
                    let on_map = |v: f64| v > 0.0 && v < extent_m;
                    let along_m = start + m;
                    let within = |part: &&Part| (part.from_m..=part.to_m).contains(&along_m);
                    if !(on_map(at.0) && on_map(at.1))
                        || reach.in_culvert(along_m)
                        || !(river || parts.iter().any(within))
                    {
                        continue;
                    }
                    if let Some(surface) = profile_at(knots, along_m) {
                        places.list.push(Place {
                            at,
                            across: (-along.1, along.0),
                            surface: surface - drawn,
                            along: along_m,
                            deep,
                        });
                    }
                }
                start += length;
            }
            places.reaches.push((reach, first..places.list.len()));
        }
        places.join();
        places
    }

    /// Joins the places that follow each other along a reach, and over the end of a reach into the next.
    fn join(&mut self) {
        self.next = vec![Vec::new(); self.list.len()];
        let mut pairs = Vec::new();
        let near = |a: usize, b: usize| {
            let (Some(a), Some(b)) = (self.list.get(a), self.list.get(b)) else {
                return false;
            };
            (a.at.0 - b.at.0).hypot(a.at.1 - b.at.1) <= 3.0 * STEP_M
        };
        for (reach, range) in &self.reaches {
            pairs.extend(
                range
                    .clone()
                    .zip(range.clone().skip(1))
                    .filter(|&(a, b)| near(a, b)),
            );
            let Some(NodeRef::Reach(below, _)) = &reach.downstream else {
                continue;
            };
            let into = self.reaches.iter().find(|(r, _)| r.id == *below);
            if let (Some(last), Some((_, into))) = (range.clone().last(), into)
                && let Some(start) = into.clone().find(|&b| near(last, b))
            {
                pairs.push((last, start));
            }
        }
        for (a, b) in pairs {
            for (from, to) in [(a, b), (b, a)] {
                if let Some(next) = self.next.get_mut(from) {
                    next.push(to);
                }
            }
        }
    }

    /// Whether each place has less than [`OPEN_MIN_M`] of water across it.
    fn closed(&self, wet: &dyn Fn(Pt, f64) -> bool) -> Vec<bool> {
        self.list
            .iter()
            .map(|place| is_closed(place, wet))
            .collect()
    }

    /// The runs of places that are `closed`, over the ends of the reaches.
    fn groups(&self, closed: &[bool]) -> Vec<Vec<usize>> {
        let is = |k: usize| closed.get(k).copied().unwrap_or(false);
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for first in (0..self.list.len()).filter(|&k| is(k)) {
            if !seen.insert(first) {
                continue;
            }
            let mut group = vec![first];
            let mut k = 0;
            while let Some(&place) = group.get(k) {
                k += 1;
                for &next in self.next.get(place).into_iter().flatten() {
                    if is(next) && seen.insert(next) {
                        group.push(next);
                    }
                }
            }
            group.sort_unstable();
            out.push(group);
        }
        out
    }

    /// The open places within [`START_M`] of the closed `group`, one list for each way out of it.
    fn ways_out(&self, group: &[usize], closed: &[bool]) -> Vec<Vec<usize>> {
        let open = |k: usize| !closed.get(k).copied().unwrap_or(true);
        let mut seen: BTreeSet<usize> = group.iter().copied().collect();
        let mut out = Vec::new();
        for first in group.iter().filter_map(|&k| self.next.get(k)).flatten() {
            if !open(*first) || !seen.insert(*first) {
                continue;
            }
            let mut way = vec![(*first, 0.0_f64)];
            let mut k = 0;
            while let Some(&(place, far)) = way.get(k) {
                k += 1;
                for &next in self.next.get(place).into_iter().flatten() {
                    if far + STEP_M <= START_M && open(next) && seen.insert(next) {
                        way.push((next, far + STEP_M));
                    }
                }
            }
            out.push(way.into_iter().map(|(place, _)| place).collect());
        }
        out
    }
}

fn is_closed(place: &Place, wet: &dyn Fn(Pt, f64) -> bool) -> bool {
    let steps = std::iter::successors(Some(-ACROSS_M), |o| Some(o + ACROSS_STEP_M))
        .take_while(|o| *o <= ACROSS_M);
    let mut width = 0.0;
    for o in steps {
        let p = (
            place.at.0 + place.across.0 * o,
            place.at.1 + place.across.1 * o,
        );
        if wet(p, place.surface) {
            width += ACROSS_STEP_M;
        }
        if width >= OPEN_MIN_M {
            return false;
        }
    }
    true
}

/// The stretches of the rivers of `net`, and of the parts `bridged` of its other waters, on a map of `extent_m` metres with
/// less than a metre of water across them, in the order of the reaches: `wet` is asked with a place and the height of the
/// river's surface there. A run in a culvert of OpenStreetMap is none, and a run ends where the parts of its water do.
#[must_use]
pub fn closed_rivers(
    net: &FlowNetwork,
    levels: &Levels,
    bridged: &[Part],
    extent_m: f64,
    wet: &dyn Fn(Pt, f64) -> bool,
) -> Vec<Closed> {
    let places = Places::of(net, levels, bridged, extent_m);
    let closed = places.closed(wet);
    let mut out: Vec<Closed> = Vec::new();
    for (reach, range) in &places.reaches {
        // the runs of closed places of this reach
        let mut runs: Vec<Vec<&Place>> = Vec::new();
        let mut before = None;
        let follows = |before: Option<usize>, k: usize| {
            let behind = before.and_then(|before| places.next.get(before));
            behind.is_some_and(|behind| behind.contains(&k))
        };
        for k in range.clone() {
            let (Some(place), true) = (places.list.get(k), closed.get(k) == Some(&true)) else {
                continue;
            };
            match runs.last_mut() {
                Some(run) if follows(before, k) => run.push(place),
                _ => runs.push(vec![place]),
            }
            before = Some(k);
        }
        out.extend(runs.iter().filter_map(|run| {
            Some(Closed {
                reach: reach.id.clone(),
                from_m: (run.first()?.along - STEP_M / 2.0).max(0.0),
                to_m: run.last()?.along + STEP_M / 2.0,
                at: run.get(run.len() / 2)?.at,
            })
        }));
    }
    out
}

/// A place of a carriageway that stands on the ground.
#[derive(Clone)]
struct Read {
    at: Pt,
    /// The height of the carriageway, and whether it is a track's.
    road: f64,
    rail: bool,
    weights: Vec<(usize, f64)>,
    /// How far the ground may come down there for the way, and to make it wider.
    way: f64,
    wider: f64,
    /// How far it lies under the carriageway.
    sag: f64,
}

/// The carriageways around a closed place.
#[derive(Clone, Default)]
struct Reads {
    list: Vec<Read>,
    /// The reads of each vertex, with its weight there.
    of: BTreeMap<usize, Vec<(usize, f64)>>,
}

impl Reads {
    /// What `built` has within the box from `lo` to `hi`.
    fn of(ground: &Heightmap, built: &Built<'_>, (lo, hi): (Pt, Pt)) -> Reads {
        let mut reads = Reads::default();
        let decks: Vec<&BridgeSpan> = built
            .decks
            .iter()
            .filter(|d| {
                meets(
                    (d.first.0, d.first.1),
                    (d.second.0, d.second.1),
                    (lo, hi),
                    10.0,
                )
            })
            .collect();
        let on_ground = built.roads.iter().map(|strip| (strip, false));
        for (strip, rail) in on_ground.chain(built.rails.iter().map(|strip| (strip, true))) {
            let half = strip.half_width + EDGE_M;
            for (segment, pair) in strip.joints.windows(2).enumerate() {
                let &[a, b] = pair else { continue };
                let on_bridge = strip.bridge.get(segment).copied().unwrap_or(false);
                if (rail && on_bridge) || !meets((a.0, a.1), (b.0, b.1), (lo, hi), half) {
                    continue;
                }
                let length = (b.0 - a.0).hypot(b.1 - a.1);
                if !(length.is_finite() && length > 0.0 && half.is_finite()) {
                    continue;
                }
                let left = (-(b.1 - a.1) / length, (b.0 - a.0) / length);
                for t in shares(length) {
                    let middle = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    let road = a.2 + (b.2 - a.2) * t;
                    for s in shares(2.0 * half) {
                        let off = (2.0 * s - 1.0) * half;
                        let p = (middle.0 + left.0 * off, middle.1 + left.1 * off);
                        let carried = !rail && decks.iter().any(|d| on_deck(d, p, road));
                        if carried || !meets(p, p, (lo, hi), 0.0) {
                            continue;
                        }
                        reads.add(ground, p, road, rail);
                    }
                }
            }
        }
        reads
    }

    fn add(&mut self, ground: &Heightmap, p: Pt, road: f64, rail: bool) {
        let weights = ground.game_weights(p.0, p.1);
        let number = self.list.len();
        for &(vertex, weight) in weights.iter().filter(|(_, weight)| *weight > 1e-6) {
            self.of.entry(vertex).or_default().push((number, weight));
        }
        let (way, wider) = if rail {
            (0.0, 0.0)
        } else {
            (SAG_WAY_M, SAG_WIDER_M)
        };
        self.list.push(Read {
            at: p,
            road,
            rail,
            weights,
            way,
            wider,
            sag: (road - ground.sample_game(p.0, p.1)).max(0.0),
        });
    }

    /// Lays `slabs` under the carriageways, each just below the lowest place of the road over it: what lies on one needs no
    /// ground. A track keeps its ground. `None` where a road is too steep for it.
    fn carry(&mut self, slabs: &[BridgeSpan]) -> Option<Vec<BridgeSpan>> {
        let mut laid = Vec::with_capacity(slabs.len());
        for slab in slabs {
            let mut span = slab.clone();
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for read in self.list.iter_mut().filter(|r| on_deck(slab, r.at, r.road)) {
                (low, high) = (low.min(read.road), high.max(read.road));
                if !read.rail {
                    (read.way, read.wider) = (f64::INFINITY, f64::INFINITY);
                }
            }
            if high - low > APRON_FALL_M {
                return None;
            }
            let top = low.min(slab.first.2) - APRON_UNDER_M;
            (span.first.2, span.second.2) = (top, top);
            laid.push(span);
        }
        Some(laid)
    }

    /// The reads of `vertex`, with its weight in each.
    fn at(&self, vertex: usize) -> impl Iterator<Item = (&Read, f64)> {
        let of = self.of.get(&vertex).into_iter().flatten();
        of.filter_map(|&(read, weight)| Some((self.list.get(read)?, weight)))
    }

    /// The most the ground sags under a carriageway once `vertex` is `down` metres lower; `None` where that is a hole.
    fn sag_of(&self, vertex: usize, down: f64) -> Option<f64> {
        self.at(vertex).try_fold(0.0_f64, |worst, (read, weight)| {
            let sag = read.sag + weight * down;
            (sag <= read.way).then_some(worst.max(sag))
        })
    }

    /// How far `vertex` may come down.
    fn room(&self, vertex: usize, wider: bool) -> f64 {
        self.at(vertex)
            .map(|(read, weight)| ((if wider { read.wider } else { read.way }) - read.sag) / weight)
            .fold(f64::INFINITY, f64::min)
            .max(0.0)
    }

    fn sags(&self) -> Vec<f64> {
        self.list.iter().map(|read| read.sag).collect()
    }

    fn set_sags(&mut self, sags: &[f64]) {
        for (read, sag) in self.list.iter_mut().zip(sags) {
            read.sag = *sag;
        }
    }

    fn lower(&mut self, vertex: usize, down: f64) {
        let Some(of) = self.of.get(&vertex) else {
            return;
        };
        for &(read, _) in of {
            if let Some(read) = self.list.get_mut(read) {
                let weight: f64 = read
                    .weights
                    .iter()
                    .filter(|w| w.0 == vertex)
                    .map(|w| w.1)
                    .sum();
                read.sag += weight * down;
            }
        }
    }
}

/// Whether the box around the line from `a` to `b` comes within `beside` metres of the box from `lo` to `hi`.
fn meets(a: Pt, b: Pt, (lo, hi): (Pt, Pt), beside: f64) -> bool {
    a.0.min(b.0) <= hi.0 + beside
        && a.0.max(b.0) >= lo.0 - beside
        && a.1.min(b.1) <= hi.1 + beside
        && a.1.max(b.1) >= lo.1 - beside
}

/// The shares of `length` from 0 to 1 in steps of at most [`READ_M`].
fn shares(length: f64) -> impl Iterator<Item = f64> {
    let count = (length / READ_M).ceil().clamp(1.0, 10_000.0);
    std::iter::successors(Some(0.0_f64), |k| Some(k + 1.0))
        .take_while(move |k| *k <= count)
        .map(move |k| k / count)
}

/// Leads the rivers of `net`, and the streams in the parts `bridged` of them
/// ([`crate::water::upper::bridged`]), through the places where `ground` closes them.
///
/// The way goes from vertex to vertex over the shortest ground that is free: at most 10 m from the river's line, not where
/// `held` (asked with a vertex), not under a track, and under a carriageway of `built` that no deck carries only so far
/// that the ground lies no more than 0.3 m under it. It is dug to 1.2 m under the river's surface, or to 0.35 m
/// where the roads leave no more (a stream no deeper than its bed), and the bed beside it as far as they let it: where there is no way, from both sides.
/// Nothing is dug where that opens nothing.
///
/// Under a bridge without a way the road is carried further: up to three slabs of [`Built::slab`] lie under it before an end
/// of the deck, just below the road.
#[must_use]
pub fn open_rivers(
    ground: &mut Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    bridged: &[Part],
    built: &Built<'_>,
    held: &dyn Fn(usize) -> bool,
) -> Opened {
    let _span = tracing::debug_span!("fn.water.open_rivers").entered();
    let mut out = Opened::default();
    let cell = f64::from(ground.cell_m);
    let extent = f64::from(ground.size.saturating_sub(1)) * cell;
    if !(cell.is_finite() && cell > 0.0) {
        return out;
    }
    let ends = free_ends(built.decks);
    let places = Places::of(net, levels, bridged, extent);
    let closed = places.closed(&|p, surface| ground.sample_game(p.0, p.1) < surface - WET_M);
    for group in places.groups(&closed) {
        let ways = places.ways_out(&group, &closed);
        let around: Vec<&Place> = group
            .iter()
            .chain(ways.iter().flatten())
            .filter_map(|&k| places.list.get(k))
            .collect();
        let mut site = Site::of(ground, &around, built, held);
        let had = out.aprons.len();
        let mut changed: BTreeMap<usize, f32> = BTreeMap::new();
        let starts: Vec<BTreeSet<usize>> = ways
            .iter()
            .map(|way| site.wet_beside(ground, way.iter().filter_map(|&k| places.list.get(k))))
            .collect();
        if let Some((first, others)) = starts.split_first() {
            for other in others {
                if site.lead(ground, first, other, &mut changed) {
                    continue;
                }
                // no way: the road before the deck is carried by one slab more, or two
                for slabs in apron_choices(&group, &places, built, &ends) {
                    let mut tried = site.clone();
                    if let Some(laid) = tried.reads.carry(&slabs)
                        && tried.lead(ground, first, other, &mut changed)
                    {
                        site = tried;
                        out.aprons.extend(laid);
                        break;
                    }
                }
            }
        }
        // the bed around the way, or from both sides where there is none, as far as the roads do not need it
        for vertex in site.beds(&group, &places) {
            site.dig(ground, vertex, (DIG_M[0], true), &mut changed);
        }
        let still = |ground: &Heightmap| {
            let wet = |p: Pt, surface| ground.sample_game(p.0, p.1) < surface - WET_M;
            group
                .iter()
                .filter_map(|&k| places.list.get(k))
                .filter(|place| is_closed(place, &wet))
                .count()
        };
        if still(ground) < group.len() {
            out.dug.extend(changed.keys());
            if out.aprons.len() > had {
                out.carried.extend(changed);
            }
        } else {
            out.aprons.truncate(had);
            for (vertex, old) in changed {
                if let Some(height) = ground.h.get_mut(vertex) {
                    *height = old;
                }
            }
        }
    }
    out
}

/// The slabs that may be laid at the ends of the decks over the closed `group`, the fewest first: `ends` tells the free ends
/// of the decks.
fn apron_choices(
    group: &[usize],
    places: &Places<'_>,
    built: &Built<'_>,
    ends: &[(bool, bool)],
) -> Vec<Vec<BridgeSpan>> {
    let Some(slab) = built.slab.filter(|s| {
        [s.along, s.across, s.thickness]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
    }) else {
        return Vec::new();
    };
    let over: BTreeSet<&str> = built
        .decks
        .iter()
        .filter(|deck| {
            group
                .iter()
                .filter_map(|&k| places.list.get(k))
                .any(|place| {
                    deck.locate(place.at).is_some_and(|(along, across)| {
                        (0.0..=deck.length()).contains(&along)
                            && across.abs() <= deck.shape.deck_half_width + APRON_BESIDE_M
                    })
                })
        })
        .map(|deck| deck.stretch.as_str())
        .collect();
    // the slabs before each free end, from the end outwards
    let mut rows: Vec<Vec<BridgeSpan>> = Vec::new();
    for (deck, free) in built.decks.iter().zip(ends) {
        if !over.contains(deck.stretch.as_str()) {
            continue;
        }
        let length = deck.length();
        for (free, from, sign) in [(free.0, 0.0, -1.0), (free.1, length, 1.0)] {
            if free {
                rows.push(apron(deck, slab, from, sign));
            }
        }
    }
    choices_of(&rows)
}

/// Every way to take up to [`APRON_STEPS_ALL`] slabs from the start of the first [`APRON_ENDS`] of `rows`, the fewest first.
fn choices_of(rows: &[Vec<BridgeSpan>]) -> Vec<Vec<BridgeSpan>> {
    let mut choices: Vec<Vec<usize>> = vec![Vec::new()];
    let rows = rows.get(..APRON_ENDS).unwrap_or(rows);
    for row in rows {
        choices = choices
            .into_iter()
            .flat_map(|had| {
                let left = APRON_STEPS_ALL.saturating_sub(had.iter().sum());
                (0..=row.len().min(left)).map(move |count| {
                    let mut more = had.clone();
                    more.push(count);
                    more
                })
            })
            .collect();
    }
    choices.retain(|counts| counts.iter().any(|count| *count > 0));
    choices.sort_by_key(|counts| counts.iter().sum::<usize>());
    choices
        .into_iter()
        .map(|counts| {
            let taken = rows.iter().zip(counts);
            taken
                .flat_map(|(row, count)| row.iter().take(count).cloned())
                .collect()
        })
        .collect()
}

/// The slabs that go on from the end `from` metres along `deck` in the direction `sign`, as wide as it is.
fn apron(deck: &BridgeSpan, slab: &Slab, from: f64, sign: f64) -> Vec<BridgeSpan> {
    let height = deck.deck_at(from);
    (0..APRON_STEPS)
        .filter_map(|step| {
            let near = f64::from(u32::try_from(step).ok()?) * slab.along;
            let a = deck.point(from + sign * near, 0.0)?;
            let b = deck.point(from + sign * (near + slab.along), 0.0)?;
            Some(BridgeSpan {
                stretch: deck.stretch.clone(),
                first: (a.0, a.1, height),
                second: (b.0, b.1, height),
                shape: PartShape::level(slab.along, slab.thickness, deck.shape.deck_half_width),
                own_strips: deck.own_strips.clone(),
            })
        })
        .collect()
}

/// The ground around one closed place.
#[derive(Clone)]
struct Site {
    /// The vertices the way may take, with the height of the water at each, how far it lies from the line and how far under
    /// the water it may be dug.
    free: BTreeMap<usize, (f64, f64, f64)>,
    reads: Reads,
}

impl Site {
    fn of(
        ground: &Heightmap,
        around: &[&Place],
        built: &Built<'_>,
        held: &dyn Fn(usize) -> bool,
    ) -> Site {
        let mut free: BTreeMap<usize, (f64, f64, f64)> = BTreeMap::new();
        let mut spread = None;
        for place in around {
            let (lo, hi) = spread.unwrap_or((place.at, place.at));
            spread = Some((
                (lo.0.min(place.at.0), lo.1.min(place.at.1)),
                (hi.0.max(place.at.0), hi.1.max(place.at.1)),
            ));
            for vertex in vertices_within(ground, place.at, ASIDE_M) {
                let p = place_of(ground, vertex);
                let far = (p.0 - place.at.0).hypot(p.1 - place.at.1);
                if far <= ASIDE_M && free.get(&vertex).is_none_or(|&(_, had, _)| far < had) {
                    free.insert(vertex, (place.surface, far, place.deep));
                }
            }
        }
        free.retain(|&vertex, _| !held(vertex));
        let reach = ASIDE_M + 2.0 * f64::from(ground.cell_m);
        let reads = spread.map_or_else(Reads::default, |(lo, hi)| {
            let wide = ((lo.0 - reach, lo.1 - reach), (hi.0 + reach, hi.1 + reach));
            Reads::of(ground, built, wide)
        });
        Site { free, reads }
    }

    /// The vertices that lie in the water beside the places of the open river.
    fn wet_beside<'a>(
        &self,
        ground: &Heightmap,
        places: impl Iterator<Item = &'a Place>,
    ) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        for place in places {
            out.extend(
                vertices_within(ground, place.at, f64::from(ground.cell_m) * 1.5)
                    .into_iter()
                    .filter(|vertex| {
                        self.free.contains_key(vertex)
                            && height(ground, *vertex) < place.surface - WET_M
                    }),
            );
        }
        out
    }

    /// Digs a way from one of `from` to one of `to`, the deepest there is. The carriageways carry each vertex of a way on its own;
    /// where they do not carry all of them together, another way is looked for around the one that is too much. Whether there
    /// is one.
    fn lead(
        &mut self,
        ground: &mut Heightmap,
        from: &BTreeSet<usize>,
        to: &BTreeSet<usize>,
        changed: &mut BTreeMap<usize, f32>,
    ) -> bool {
        for deep in DIG_M {
            let mut around = BTreeSet::new();
            for _ in 0..WAYS_TRIED {
                let way = self.way(ground, from, to, (deep, &around));
                if way.is_empty() {
                    break;
                }
                let before: Vec<(usize, f32)> = way
                    .iter()
                    .filter_map(|&vertex| Some((vertex, *ground.h.get(vertex)?)))
                    .collect();
                let sags = self.reads.sags();
                let mut dug = changed.clone();
                for &vertex in &way {
                    self.dig(ground, vertex, (deep, false), &mut dug);
                }
                let dry = way.iter().copied().find(|vertex| {
                    let &(surface, _, most) =
                        self.free
                            .get(vertex)
                            .unwrap_or(&(f64::NEG_INFINITY, 0.0, deep));
                    height(ground, *vertex) > surface - deep.min(most) / 2.0
                });
                let Some(dry) = dry else {
                    *changed = dug;
                    return true;
                };
                around.insert(dry);
                self.reads.set_sags(&sags);
                for (vertex, old) in before {
                    if let Some(height) = ground.h.get_mut(vertex) {
                        *height = old;
                    }
                }
            }
        }
        false
    }

    /// The shortest way from one of `from` to one of `to`, both included, `deep` metres under the water and not over
    /// the vertices of `around`; empty where there is none.
    fn way(
        &self,
        ground: &Heightmap,
        from: &BTreeSet<usize>,
        to: &BTreeSet<usize>,
        (deep, around): (f64, &BTreeSet<usize>),
    ) -> Vec<usize> {
        let mut open: BTreeSet<(u64, usize)> = from.iter().map(|&v| (0, v)).collect();
        let mut best: BTreeMap<usize, (u64, Option<usize>)> =
            from.iter().map(|&v| (v, (0, None))).collect();
        while let Some((cost, vertex)) = open.pop_first() {
            if to.contains(&vertex) {
                let mut way = vec![vertex];
                let mut at = vertex;
                while let Some(&(_, Some(before))) = best.get(&at) {
                    way.push(before);
                    at = before;
                }
                return way;
            }
            if best.get(&vertex).is_some_and(|&(had, _)| had < cost) {
                continue;
            }
            for next in neighbours(ground, vertex).filter(|next| !around.contains(next)) {
                let Some(more) = self.cost(ground, next, deep) else {
                    continue;
                };
                let cost = cost + more;
                if best.get(&next).is_none_or(|&(had, _)| cost < had) {
                    best.insert(next, (cost, Some(vertex)));
                    open.insert((cost, next));
                }
            }
        }
        Vec::new()
    }

    /// What it costs to lead the water over `vertex`, in centimetres: a step, what is dug, how far it lies from the line and
    /// how much a carriageway sags. `None` where it cannot be dug.
    fn cost(&self, ground: &Heightmap, vertex: usize, deep: f64) -> Option<u64> {
        let &(surface, far, most) = self.free.get(&vertex)?;
        let down = (height(ground, vertex) - surface + deep.min(most)).max(0.0);
        let sag = self.reads.sag_of(vertex, down)?;
        let cost = 100.0 + 100.0 * down + 20.0 * far + 1000.0 * sag;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small positive number, and the cast saturates"
        )]
        let whole = cost.min(1.0e9) as u64;
        cost.is_finite().then_some(whole)
    }

    /// The vertices of the beds along the closed `group`, the nearest to the line first.
    fn beds(&self, group: &[usize], places: &Places<'_>) -> Vec<usize> {
        let half = places
            .reaches
            .iter()
            .filter(|(_, range)| group.iter().any(|k| range.contains(k)))
            .map(|(reach, _)| reach.channel.bed_m / 2.0)
            .fold(0.0, f64::max);
        let mut beds: Vec<(usize, f64)> = self
            .free
            .iter()
            .filter(|(_, (_, far, _))| *far <= half)
            .map(|(&vertex, &(_, far, _))| (vertex, far))
            .collect();
        beds.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        beds.into_iter().map(|(vertex, _)| vertex).collect()
    }

    /// Digs `vertex` to `deep` metres under the water, or as far as the carriageways let it.
    fn dig(
        &mut self,
        ground: &mut Heightmap,
        vertex: usize,
        (deep, wider): (f64, bool),
        changed: &mut BTreeMap<usize, f32>,
    ) {
        let Some(&(surface, _, most)) = self.free.get(&vertex) else {
            return;
        };
        let own = height(ground, vertex);
        let down = (own - surface + deep.min(most)).min(self.reads.room(vertex, wider));
        if down.is_nan() || down <= WET_M {
            return;
        }
        if let Some(h) = ground.h.get_mut(vertex) {
            changed.entry(vertex).or_insert(*h);
            #[expect(clippy::cast_possible_truncation, reason = "heights are stored as f32")]
            let lower = (own - down) as f32;
            *h = lower;
            self.reads.lower(vertex, down);
        }
    }
}

fn height(ground: &Heightmap, vertex: usize) -> f64 {
    ground
        .h
        .get(vertex)
        .map_or(f64::INFINITY, |h| f64::from(*h))
}

fn columns(ground: &Heightmap) -> usize {
    usize::try_from(ground.size).unwrap_or(0).max(1)
}

/// Where the `vertex` of `ground` lies, in map metres.
#[must_use]
pub fn place_of(ground: &Heightmap, vertex: usize) -> Pt {
    let size = columns(ground);
    let at = |index: usize| {
        f64::from(u32::try_from(index).unwrap_or(u32::MAX)) * f64::from(ground.cell_m)
    };
    (at(vertex % size), at(vertex / size))
}

/// The vertices in the square of `within` metres to each side of `p`.
fn vertices_within(ground: &Heightmap, p: Pt, within: f64) -> Vec<usize> {
    let cell = f64::from(ground.cell_m);
    let last = f64::from(ground.size.saturating_sub(1));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the columns of the map"
    )]
    let span = |middle: f64| {
        let from = ((middle - within) / cell).ceil().clamp(0.0, last) as usize;
        let to = ((middle + within) / cell).floor().clamp(0.0, last) as usize;
        from..=to
    };
    let size = columns(ground);
    span(p.1)
        .flat_map(|row| span(p.0).map(move |col| row * size + col))
        .collect()
}

fn neighbours(ground: &Heightmap, vertex: usize) -> impl Iterator<Item = usize> + use<> {
    let size = columns(ground);
    let (col, row) = (vertex % size, vertex / size);
    NEIGHBOURS.iter().filter_map(move |&(dc, dr)| {
        let on = |at: usize, by: i64| {
            let to = i64::try_from(at).ok()?.checked_add(by)?;
            usize::try_from(to).ok().filter(|to| *to < size)
        };
        Some(on(row, dr)? * size + on(col, dc)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_short_bridges_over_one_closed_stretch_are_no_endless_search() {
        let slab = |n: usize| BridgeSpan {
            stretch: n.to_string(),
            first: (0.0, 0.0, 0.0),
            second: (3.0, 0.0, 0.0),
            shape: PartShape::level(3.0, 0.25, 2.0),
            own_strips: Vec::new(),
        };
        let rows = |n: usize| -> Vec<Vec<BridgeSpan>> {
            (0..n).map(|n| vec![slab(n); APRON_STEPS]).collect()
        };
        // two bridges: every choice, the fewest slabs first
        let few = choices_of(&rows(4));
        assert_eq!(few.len(), 65);
        assert!(few.windows(2).all(|pair| pair[0].len() <= pair[1].len()));
        assert_eq!(few.last().map(Vec::len), Some(APRON_STEPS_ALL));
        assert!(choices_of(&rows(30)).len() <= 500);
    }
}
