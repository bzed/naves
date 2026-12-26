// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rivers and streams make room beside the roads and tracks as they are built.
//!
//! A road keeps the ground it runs on and one cell of the terrain beside it ([`crate::conform::footprint`]), and no bed is
//! dug there. A stream drawn nearer to it than that has no bed and no water, and a river is cut into pools. The corridor step
//! makes room before the pieces are laid, by the width of the drawn channel; what it leaves is made up here, by the water
//! alone: roads and tracks stay where they are.
//!
//! [`step_aside`] reads each reach at stations [`STATION_M`] apart and looks for the cheapest line through the places up to
//! [`ASIDE_MAX_M`] to either side. A place costs what it lacks of its room, the square of its distance to the line it had,
//! and the ground it climbs or falls. The search is exact over whole metres and has no randomness. A move that would add or
//! lose a crossing with a road, a track or other water is given up around that place.
//!
//! The ends of a reach at a confluence or a lake stay, and so does the water under a bridge, at a weir or a fall, and all of a
//! river that is drawn as an area ([`AsideReport::stayed`]): its line would leave the area it is painted and tested by.

use std::collections::{BTreeMap, BTreeSet};

use rstar::primitives::{GeomWithData, Line, Rectangle};
use rstar::{AABB, RTree};

use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::rail::{along_line, point_along};
use crate::railclear::densify;
use crate::railgraph::nearest_on_segment;
use crate::roadnet::{distance_to_line, lines_cross_at};
use crate::water::beds::{is_small, open_ends, segment_crossing};
use crate::water::levels::water_levels;
use crate::water::network::{FlowNetwork, Lake, Reach};
use crate::water::stands::Caps;

/// The furthest the water moves here, in metres.
pub const ASIDE_MAX_M: f64 = 10.0;

/// The furthest a river gets from the line it had before the corridor step, in metres.
pub const RIVER_FAR_M: f64 = 10.0;

/// The furthest a stream gets from the line it had before the corridor step, in metres: as far as one moves off a spur.
pub const STREAM_FAR_M: f64 = 20.0;

/// How far apart the stations of a reach are, in metres.
pub const STATION_M: f64 = 4.0;

/// How many whole metres the line may move further to a side from one station to the next: about 27 degrees.
const TURN: i32 = 2;

/// How far either side of a weir or a fall the water stays, in metres.
const HOLD_M: f64 = 8.0;

/// How far beyond the edges of a bridge the water stays, in metres: its posts and the ground under its ends are made for the
/// bed there.
const BRIDGE_HOLD_M: f64 = 12.0;

/// How far either side of a crossing that a move would change the water stays, in metres.
const CHANGED_HOLD_M: f64 = 24.0;

/// How many times a reach is solved again with a changed crossing held.
const ROUNDS: usize = 6;

/// How far from a station the roads, tracks and other waters are read, in metres.
const NEAR_M: f64 = 40.0;

/// How far along a reach the direction square to it is read, in metres to either side.
const NORMAL_M: f64 = 8.0;

/// The most stations and points a reach may have.
const STATIONS_MAX: f64 = 20_000.0;
/// See [`STATIONS_MAX`].
const POINTS_MAX: usize = 20_000;

/// The least distance between a point of the drawn line and a station after it, in metres.
const DENSE_M: f64 = 0.5;

/// The share of the ground under a stream that may be a road's before no water shows there.
const KEPT_SHORT: f64 = 0.25;

/// How far a line must have moved for its metres to count as moved, in metres.
const MOVED_M: f64 = 0.1;

/// What a metre squared of the least room costs a river, against the others, and what coming nearer to other water costs.
const LACK_COST: f64 = 1.0;
/// What a small stream pays where all of the ground under it is a road's, by the square of the share: more than a move as
/// far as it may costs on ground that is not steep.
const KEPT_COST: f64 = 40.0;
/// What a metre squared of the room for the full width of the bed costs, and for a stream that of a cell of bed.
const WIDE_COST: f64 = 0.15;
/// What a metre squared of the move costs.
const MOVE_COST: f64 = 0.02;
/// What a metre squared of higher ground costs: the cut gets that much deeper.
const CLIMB_COST: f64 = 0.1;
/// What a metre squared of lower ground costs: the water has to come down to it, and all of it below.
const FALL_COST: f64 = 0.3;
/// What a metre squared more to a side from one station to the next costs.
const TURN_COST: f64 = 0.1;
/// What a metre squared of a change of that costs.
const BEND_COST: f64 = 0.15;

/// What a [`Built`] line is to the water beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltKind {
    /// A road, a track or the edge of a lot, which keeps its ground.
    Ground,
    /// A bridge: the water runs under it and stays where it crosses.
    Bridge,
    /// The path of an abandoned railway, which gives way to a river and to nothing else.
    Trackbed,
    /// The line of a road of the map, whose pieces are lines of their own: it asks no room, and the water crosses it as
    /// often as it did.
    Drawn,
}

/// A line that the water makes room beside.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    /// The line, in map metres.
    pub line: Vec<Pt>,
    /// Half its width, in metres.
    pub half_m: f64,
    /// What it is.
    pub kind: BuiltKind,
}

/// What [`step_aside`] moved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsideReport {
    /// How many reaches it moved.
    pub reaches: usize,
    /// Over how many metres.
    pub metres: f64,
    /// The furthest, in metres.
    pub furthest_m: f64,
    /// The metres of rivers and streams that lack the least room before and after.
    pub short_m: [f64; 2],
    /// The rivers that lack it and stay because they are drawn as areas.
    pub stayed: Vec<Stayed>,
}

/// A river drawn as an area that lacks the least room beside what is built.
#[derive(Debug, Clone, PartialEq)]
pub struct Stayed {
    /// The id of the reach.
    pub reach: String,
    /// The middle of the first stretch without it.
    pub at: Pt,
    /// Over how many metres it lacks it.
    pub metres: f64,
}

/// The lakes with a level as a lookup by place.
struct LakesAt<'a> {
    lakes: &'a [Lake],
    tree: RTree<GeomWithData<Rectangle<[f64; 2]>, usize>>,
}

impl<'a> LakesAt<'a> {
    fn of(lakes: &'a [Lake]) -> LakesAt<'a> {
        let boxes = lakes
            .iter()
            .enumerate()
            .filter(|(_, lake)| lake.has_level())
            .filter_map(|(index, lake)| {
                let (a, b, c, d) = box_of(&lake.outline);
                (a <= c && b <= d)
                    .then(|| GeomWithData::new(Rectangle::from_corners([a, b], [c, d]), index))
            })
            .collect();
        LakesAt {
            lakes,
            tree: RTree::bulk_load(boxes),
        }
    }

    /// The first lake with a level that `p` lies in.
    fn at(&self, p: Pt) -> Option<usize> {
        self.tree
            .locate_all_at_point([p.0, p.1])
            .map(|found| found.data)
            .filter(|&index| self.lakes.get(index).is_some_and(|lake| lake.in_water(p)))
            .min()
    }
}

/// The smallest box around the points of `line`: the least x and y, then the greatest.
fn box_of(line: &[Pt]) -> Bounds {
    line.iter().fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |(a, b, c, d), p| (a.min(p.0), b.min(p.1), c.max(p.0), d.max(p.1)),
    )
}

/// A line with the metres along it at each of its points.
struct Measured<'a> {
    line: &'a [Pt],
    along: Vec<f64>,
}

impl<'a> Measured<'a> {
    fn of(line: &'a [Pt]) -> Measured<'a> {
        let mut run = 0.0;
        let mut before: Option<Pt> = None;
        let along = line
            .iter()
            .map(|&p| {
                if let Some(a) = before.replace(p) {
                    run += (p.0 - a.0).hypot(p.1 - a.1);
                }
                run
            })
            .collect();
        Measured { line, along }
    }

    /// The place `s` metres along it, as [`point_along`] has it.
    fn at(&self, s: f64) -> Pt {
        let k = self.along.partition_point(|&along| along < s).max(1);
        // of points at one place the last is where the line goes on
        let part = |k: usize| Some((*self.line.get(k)?, *self.along.get(k)?));
        let (Some((from, start)), Some((to, end))) = (part(k - 1), part(k)) else {
            return self.line.last().copied().unwrap_or_default();
        };
        if end > start {
            let share = ((s - start) / (end - start)).clamp(0.0, 1.0);
            (
                from.0 + share * (to.0 - from.0),
                from.1 + share * (to.1 - from.1),
            )
        } else {
            point_along(self.line, s)
        }
    }
}

type Segment = GeomWithData<Line<[f64; 2]>, usize>;

/// The segments of lines, each with the index of its line.
struct Near {
    tree: RTree<Segment>,
}

impl Near {
    fn of<'a>(lines: impl Iterator<Item = (usize, &'a [Pt])>) -> Near {
        let segments = lines
            .flat_map(|(index, line)| {
                line.windows(2).filter_map(move |pair| {
                    let &[a, b] = pair else { return None };
                    let finite = [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite());
                    finite.then(|| Segment::new(Line::new([a.0, a.1], [b.0, b.1]), index))
                })
            })
            .collect();
        Near {
            tree: RTree::bulk_load(segments),
        }
    }

    /// The segments within [`NEAR_M`] of `p`, by both axes, in the order of their lines.
    fn at(&self, p: Pt) -> Vec<(usize, Pt, Pt)> {
        let envelope =
            AABB::from_corners([p.0 - NEAR_M, p.1 - NEAR_M], [p.0 + NEAR_M, p.1 + NEAR_M]);
        let mut found: Vec<(usize, Pt, Pt)> = self
            .tree
            .locate_in_envelope_intersecting(envelope)
            .map(|s| {
                let line = s.geom();
                (
                    s.data,
                    (line.from[0], line.from[1]),
                    (line.to[0], line.to[1]),
                )
            })
            .collect();
        found.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.0.total_cmp(&b.1.0))
                .then(a.1.1.total_cmp(&b.1.1))
        });
        found
    }
}

/// How far `p` is from the segment `a`-`b`.
fn off(p: Pt, a: Pt, b: Pt) -> f64 {
    let (foot, _) = nearest_on_segment(a, b, p);
    (p.0 - foot.0).hypot(p.1 - foot.1)
}

/// The room a reach asks of the edge of a road, in metres: the least, with which it has a bed at all, and the room for the
/// full width of its bed. The road's own cell comes first, then one of bed.
fn rooms(reach: &Reach, cell: f64) -> (f64, f64) {
    let bed = if reach.channel.bed_m.is_finite() {
        reach.channel.bed_m.max(0.0)
    } else {
        0.0
    };
    let least = 2.0 * cell;
    (least, least.max(cell + bed / 2.0))
}

/// A station of a reach: how far along it, its place, the direction square to the line and what each place to its sides
/// costs.
struct Station {
    along: f64,
    costs: Vec<f64>,
}

/// One reach with all that is near it.
struct Site<'a> {
    reach: &'a Reach,
    /// The line it had before the corridor step.
    from: Option<&'a [Pt]>,
    length: f64,
    measured: Measured<'a>,
    lakes: &'a LakesAt<'a>,
    built: &'a [Built],
    /// The box of the line of each of `built`.
    bounds: &'a [Bounds],
    near: &'a Near,
    waters: &'a Near,
    /// Its place in the network.
    index: usize,
    network: &'a FlowNetwork,
    base: &'a Heightmap,
    /// Where the reach crosses what is built and other water, as it is.
    crossings: Vec<Pt>,
    /// The vertices that are a road's or a track's ([`kept_by`]).
    kept: &'a BTreeSet<(i64, i64)>,
}

/// The offsets that are read, in whole metres: to the right of the line below zero, to the left above.
fn offsets() -> impl Iterator<Item = i32> + Clone {
    #[expect(clippy::cast_possible_truncation, reason = "a constant of some metres")]
    let most = ASIDE_MAX_M as i32;
    -most..=most
}

impl Site<'_> {
    /// Whether `built` asks room of this reach.
    fn asks(&self, built: &Built) -> bool {
        match built.kind {
            BuiltKind::Ground => true,
            BuiltKind::Trackbed => self.reach.class != WaterClass::River,
            BuiltKind::Bridge | BuiltKind::Drawn => false,
        }
    }

    /// How far `p` is from the edge of the nearest road or track among `near`: below zero on it.
    fn clear(&self, near: &[(usize, Pt, Pt)], p: Pt) -> f64 {
        near.iter()
            .filter_map(|&(k, a, b)| {
                let built = self.built.get(k).filter(|built| self.asks(built))?;
                Some(off(p, a, b) - built.half_m)
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// The place `along` metres along the line and the direction square to it, to the left.
    fn frame(&self, along: f64) -> (Pt, Pt) {
        let line = &self.measured;
        let back = line.at((along - NORMAL_M).max(0.0));
        let on = line.at((along + NORMAL_M).min(self.length));
        let way = (on.0 - back.0, on.1 - back.1);
        let length = way.0.hypot(way.1);
        let normal = if length > 0.0 {
            (-way.1 / length, way.0 / length)
        } else {
            (0.0, 0.0)
        };
        (line.at(along), normal)
    }

    /// The share of the ground at `p` that vertices of roads and tracks carry, as the game reads it: 0 to 1.
    fn kept_at(&self, at: Pt) -> f64 {
        let cell = f64::from(self.base.cell_m);
        let (across, up) = (at.0 / cell, at.1 / cell);
        let (col, row) = (across.floor(), up.floor());
        let (a, b) = (across - col, up - row);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a column and a row of the map, or near it"
        )]
        let (col, row) = (col as i64, row as i64);
        let corners = if a + b <= 1.0 {
            [((0, 0), 1.0 - a - b), ((1, 0), a), ((0, 1), b)]
        } else {
            [((1, 1), a + b - 1.0), ((0, 1), 1.0 - a), ((1, 0), 1.0 - b)]
        };
        corners
            .into_iter()
            .filter(|((x, y), _)| self.kept.contains(&(col + x, row + y)))
            .map(|(_, share)| share)
            .fold(0.0, |sum, share| sum + share)
    }

    /// What the line lacks at `p`.
    fn lack(&self, near: &[(usize, Pt, Pt)], p: Pt) -> f64 {
        let (least, wide) = rooms(self.reach, f64::from(self.base.cell_m));
        let clear = self.clear(near, p);
        let square = |room: f64| (room - clear).max(0.0).powi(2);
        let least = if is_small(self.reach) {
            KEPT_COST * self.kept_at(p).powi(2)
        } else {
            LACK_COST * square(least)
        };
        least + WIDE_COST * square(wide)
    }

    /// Whether the line has no bed at `p`: too much of the ground under a stream is a road's, or a river has not the least
    /// room.
    fn short(&self, p: Pt) -> bool {
        if is_small(self.reach) {
            self.kept_at(p) > KEPT_SHORT
        } else {
            self.clear(&self.near.at(p), p) < rooms(self.reach, f64::from(self.base.cell_m)).0
        }
    }

    /// The reach as one that stays where it is though it lacks the least room over `metres`; none where that is nothing.
    fn stays(&self, metres: f64) -> Option<Stayed> {
        let line = densify(&self.reach.points);
        let mut first = line
            .windows(2)
            .filter_map(|pair| match pair {
                &[a, b] => Some((f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1))),
                _ => None,
            })
            .skip_while(|&p| !self.short(p))
            .take_while(|&p| self.short(p))
            .collect::<Vec<_>>();
        first.truncate(first.len() / 2 + 1);
        Some(Stayed {
            reach: self.reach.id.clone(),
            at: first.pop()?,
            metres,
        })
    }

    /// Whether `p` lies on the other side of a road, a track or other water than `at`, away from where the reach crosses
    /// one: the line would have to cross it to get there.
    fn beyond(&self, near: &[(usize, Pt, Pt)], waters: &[(usize, Pt, Pt)], at: Pt, p: Pt) -> bool {
        let through = |&(_, a, b): &(usize, Pt, Pt)| segment_crossing(at, p, a, b).is_some();
        let crosses = |c: &Pt| (c.0 - at.0).hypot(c.1 - at.1) <= CHANGED_HOLD_M;
        (near.iter().any(through) || waters.iter().filter(|w| w.0 != self.index).any(through))
            && !self.crossings.iter().any(crosses)
    }

    /// What the places to the sides of the station `along` cost: infinite where the line may not go. The place it has is
    /// always allowed.
    fn station(&self, along: f64, held: bool) -> Station {
        let (at, normal) = self.frame(along);
        let near = self.near.at(at);
        let stays = self.lack(&near, at);
        if held {
            let costs = offsets()
                .map(|offset| if offset == 0 { stays } else { f64::INFINITY })
                .collect();
            return Station { along, costs };
        }
        let waters = self.waters.at(at);
        let (_, wide) = rooms(self.reach, f64::from(self.base.cell_m));
        let ground = |p: Pt| f64::from(self.base.sample(p.0, p.1).height);
        let extent = f64::from(self.base.size.saturating_sub(1)) * f64::from(self.base.cell_m);
        let on_map = |p: Pt| p.0 >= 0.0 && p.1 >= 0.0 && p.0 <= extent && p.1 <= extent;
        let others = |p: Pt| {
            waters
                .iter()
                .filter(|(k, ..)| *k != self.index)
                .map(|&(_, a, b)| off(p, a, b))
                .fold(f64::INFINITY, f64::min)
        };
        let most = if self.reach.class == WaterClass::River {
            RIVER_FAR_M
        } else {
            STREAM_FAR_M
        };
        let (own, lake, apart) = (ground(at), self.lakes.at(at), others(at).min(wide));
        let costs = offsets()
            .map(|offset| {
                if offset == 0 {
                    return stays;
                }
                let side = f64::from(offset);
                let p = (at.0 + normal.0 * side, at.1 + normal.1 * side);
                let far = self
                    .from
                    .is_some_and(|from| distance_to_line(from, p) > most);
                if far || on_map(at) != on_map(p) || lake != self.lakes.at(p) {
                    return f64::INFINITY;
                }
                if self.beyond(&near, &waters, at, p) {
                    return f64::INFINITY;
                }
                let rise = ground(p) - own;
                let slope = if rise > 0.0 { CLIMB_COST } else { FALL_COST };
                let closer = (apart - others(p)).max(0.0);
                self.lack(&near, p)
                    + MOVE_COST * side * side
                    + slope * rise * rise
                    + LACK_COST * closer * closer
            })
            .collect();
        Station { along, costs }
    }

    /// The parts the water stays at, in metres along the reach. `open` says which ends are free.
    fn holds(&self, open: [bool; 2]) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        if !open[0] {
            out.push((0.0, 0.0));
        }
        if !open[1] {
            out.push((self.length, self.length));
        }
        for &(share, ..) in &self.reach.steps {
            let at = share.clamp(0.0, 1.0) * self.length;
            out.push((at - HOLD_M, at + HOLD_M));
        }
        for built in self
            .built
            .iter()
            .filter(|built| built.kind == BuiltKind::Bridge)
        {
            for at in crossed(&built.line, &self.reach.points) {
                let along = along_line(&self.reach.points, at);
                let reach = BRIDGE_HOLD_M + built.half_m;
                out.push((along - reach, along + reach));
            }
        }
        out
    }

    /// The line of the reach with room beside what is built, `None` where it stays as it is.
    fn solve(&self, open: [bool; 2]) -> Option<Vec<Pt>> {
        let mut holds = self.holds(open);
        for _ in 0..ROUNDS {
            let line = self.moved(&holds)?;
            let changed = self.changed(&line);
            if changed.is_empty() {
                return Some(line);
            }
            holds.extend(
                changed
                    .iter()
                    .map(|along| (along - CHANGED_HOLD_M, along + CHANGED_HOLD_M)),
            );
        }
        None
    }

    /// The cheapest line that keeps to `holds`, `None` where that is the line it has.
    fn moved(&self, holds: &[(f64, f64)]) -> Option<Vec<Pt>> {
        let count = (self.length / STATION_M).ceil().max(1.0);
        let step = self.length / count;
        let mut stations = Vec::new();
        let mut k = 0.0;
        while k <= count {
            let along = k * step;
            let held = holds
                .iter()
                .any(|&(from, to)| along >= from - step / 2.0 && along <= to + step / 2.0);
            stations.push(self.station(along, held));
            k += 1.0;
        }
        let sides = cheapest(&stations)?;
        if sides.iter().all(|&side| side == 0) {
            return None;
        }
        let places: Vec<(f64, f64)> = stations
            .iter()
            .map(|station| station.along)
            .zip(sides.iter().map(|&side| f64::from(side)))
            .collect();
        Some(self.line_of(&places))
    }

    /// The line of the reach with its points moved to the side by `places` (metres along, metres to the left): its own points
    /// where it stays, and the stations as well where it moves.
    fn line_of(&self, places: &[(f64, f64)]) -> Vec<Pt> {
        let mut all: Vec<(f64, f64)> = Vec::new();
        let mut along = 0.0;
        for (k, point) in self.reach.points.iter().enumerate() {
            if let Some(before) = k.checked_sub(1).and_then(|k| self.reach.points.get(k)) {
                along += (point.0 - before.0).hypot(point.1 - before.1);
            }
            all.push((along, f64::NAN));
        }
        for (k, &(along, side)) in places.iter().enumerate() {
            let next_to = [k.checked_sub(1), Some(k), k.checked_add(1)]
                .into_iter()
                .flatten()
                .filter_map(|k| places.get(k))
                .any(|(_, side)| side.abs() > 0.0);
            if next_to {
                all.push((along, side));
            }
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let side_at = |along: f64| {
            let k = places.partition_point(|(at, _)| *at < along);
            let (Some(&b), a) = (places.get(k), k.checked_sub(1).and_then(|k| places.get(k)))
            else {
                return places.last().map_or(0.0, |(_, side)| *side);
            };
            let Some(&a) = a else { return b.1 };
            a.1 + (b.1 - a.1) * ((along - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)
        };
        let mut out: Vec<Pt> = Vec::new();
        let mut kept: Vec<(f64, bool)> = Vec::new();
        for (along, side) in all {
            let drawn = side.is_nan();
            // a station right beside a point of the line says the same twice
            if let Some(&(last, _)) = kept.last()
                && along - last < DENSE_M
                && !drawn
            {
                continue;
            }
            let side = side_at(along);
            let (at, normal) = self.frame(along);
            kept.push((along, drawn));
            out.push(if side.abs() > 0.0 {
                (at.0 + normal.0 * side, at.1 + normal.1 * side)
            } else {
                at
            });
        }
        out
    }

    /// Where `line` crosses a road, a track or other water more often than the reach does, or gets to its other side, or
    /// crosses itself, in metres along the reach.
    fn changed(&self, line: &[Pt]) -> Vec<f64> {
        let mut out = Vec::new();
        let own = &self.reach.points;
        let waters = self.network.reaches.iter().enumerate();
        let waters = waters
            .filter(|(k, _)| *k != self.index)
            .map(|(_, reach)| (reach.points.as_slice(), box_of(&reach.points)));
        let (had, has) = ((own.as_slice(), box_of(own)), (line, box_of(line)));
        for other in lines_in(self.built, self.bounds).chain(waters) {
            let (before, after) = (crossed_in(other, had), crossed_in(other, has));
            // a line that no longer runs in and out of another at a bend of it is a gain
            if after.len() > before.len() || (before.len() - after.len()) % 2 == 1 {
                out.extend(before.iter().chain(&after).map(|&p| along_line(own, p)));
            }
        }
        for (k, pair) in line.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            for other in line.windows(2).skip(k + 2) {
                let &[c, d] = other else { continue };
                let apart = a.0.max(b.0) < c.0.min(d.0)
                    || c.0.max(d.0) < a.0.min(b.0)
                    || a.1.max(b.1) < c.1.min(d.1)
                    || c.1.max(d.1) < a.1.min(b.1);
                if !apart && let Some(at) = segment_crossing(a, b, c, d) {
                    out.push(along_line(own, at));
                }
            }
        }
        out
    }
}

/// The lines of `built` with their boxes.
fn lines_in<'a>(
    built: &'a [Built],
    bounds: &'a [Bounds],
) -> impl Iterator<Item = (&'a [Pt], Bounds)> {
    built
        .iter()
        .zip(bounds)
        .map(|(one, &bounds)| (one.line.as_slice(), bounds))
}

/// The metres of `line` whose places `holds` holds.
fn metres_of(line: &[Pt], holds: &dyn Fn(Pt) -> bool) -> f64 {
    densify(line)
        .windows(2)
        .filter_map(|pair| match pair {
            &[a, b] if holds((f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1))) => {
                Some((b.0 - a.0).hypot(b.1 - a.1))
            }
            _ => None,
        })
        .fold(0.0, |sum, length| sum + length)
}

/// The vertices of `base` that the roads and tracks of `built` keep for themselves, by column and row: within half their
/// width and a cell of their lines, as [`crate::conform::footprint`] has it. A bridge keeps none.
fn kept_by(built: &[Built], base: &Heightmap) -> BTreeSet<(i64, i64)> {
    let cell = f64::from(base.cell_m);
    let mut out = BTreeSet::new();
    for one in built
        .iter()
        .filter(|one| matches!(one.kind, BuiltKind::Ground | BuiltKind::Trackbed))
    {
        let beside = one.half_m + cell;
        for pair in densify(&one.line).windows(2) {
            let &[a, b] = pair else { continue };
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a cast of a float saturates, and the columns are clamped to the map"
            )]
            let span = |a: f64, b: f64| {
                let to = |v: f64| (v / cell).clamp(0.0, f64::from(base.size));
                (to(a.min(b) - beside).ceil() as i64)..=(to(a.max(b) + beside).floor() as i64)
            };
            for row in span(a.1, b.1) {
                for col in span(a.0, b.0) {
                    #[expect(clippy::cast_precision_loss, reason = "a column of the map")]
                    let p = (col as f64 * cell, row as f64 * cell);
                    if off(p, a, b) <= beside {
                        out.insert((col, row));
                    }
                }
            }
        }
    }
    out
}

/// The places where two lines cross, with a look at their boxes first.
fn crossed(a: &[Pt], b: &[Pt]) -> Vec<Pt> {
    crossed_in((a, box_of(a)), (b, box_of(b)))
}

/// The smallest box around a line: the least x and y, then the greatest.
type Bounds = (f64, f64, f64, f64);

/// [`crossed`] for two lines whose boxes are known.
fn crossed_in((a, p): (&[Pt], Bounds), (b, q): (&[Pt], Bounds)) -> Vec<Pt> {
    if p.0 > q.2 || q.0 > p.2 || p.1 > q.3 || q.1 > p.3 {
        return Vec::new();
    }
    lines_cross_at(a, b)
}

/// The side of each station on the cheapest way through them, in whole metres. The search keeps, for every place and every
/// turn it was reached with, the cheapest way there: of two equal ones the first.
fn cheapest(stations: &[Station]) -> Option<Vec<i32>> {
    let sides: Vec<i32> = offsets().collect();
    let turns: Vec<i32> = (-TURN..=TURN).collect();
    let cost =
        |station: &Station, side: usize| station.costs.get(side).copied().unwrap_or(f64::INFINITY);
    let (first, rest) = stations.split_first()?;
    // the first station is reached with every turn alike
    let mut best: Vec<Vec<f64>> = (0..sides.len())
        .map(|side| vec![cost(first, side); turns.len()])
        .collect();
    let mut came: Vec<Vec<Vec<usize>>> = Vec::new();
    for station in rest {
        let mut next = vec![vec![f64::INFINITY; turns.len()]; sides.len()];
        let mut by = vec![vec![0; turns.len()]; sides.len()];
        for (side, &to) in sides.iter().enumerate() {
            let here = cost(station, side);
            if !here.is_finite() {
                continue;
            }
            for (turn, &by_m) in turns.iter().enumerate() {
                let Some(before) = sides
                    .iter()
                    .position(|&from| from == to - by_m)
                    .and_then(|before| best.get(before))
                else {
                    continue;
                };
                let cheapest = before
                    .iter()
                    .zip(&turns)
                    .map(|(have, last)| have + BEND_COST * f64::from(by_m - last).powi(2))
                    .enumerate()
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                let (Some((last, have)), Some(slot), Some(from)) = (
                    cheapest,
                    next.get_mut(side).and_then(|of| of.get_mut(turn)),
                    by.get_mut(side).and_then(|of| of.get_mut(turn)),
                ) else {
                    continue;
                };
                *slot = have + here + TURN_COST * f64::from(by_m).powi(2);
                *from = last;
            }
        }
        best = next;
        came.push(by);
    }
    // of the cheapest ends the one nearest to the line
    let (mut side, mut turn, cost) = best
        .iter()
        .enumerate()
        .flat_map(|(side, of)| of.iter().enumerate().map(move |(turn, &c)| (side, turn, c)))
        .min_by(|a, b| {
            let off = |side: usize| sides.get(side).map_or(i32::MAX, |side| side.abs());
            a.2.total_cmp(&b.2).then(off(a.0).cmp(&off(b.0)))
        })?;
    if !cost.is_finite() {
        return None;
    }
    let mut out = vec![*sides.get(side)?];
    for by in came.iter().rev() {
        let last = *by.get(side)?.get(turn)?;
        let from = sides.get(side)? - turns.get(turn)?;
        side = sides.iter().position(|&side| side == from)?;
        turn = last;
        out.push(from);
    }
    out.reverse();
    Some(out)
}

/// `network` with its rivers and streams beside `built` moved to where they have the room of their bed, and what moved.
/// `from` is the network before the corridor step: no river gets further from the line it had there than [`RIVER_FAR_M`] and
/// no stream further than [`STREAM_FAR_M`]. A creek carries no water and stays, and so does a reach that runs in a culvert
/// and a river that is drawn as an area.
#[must_use]
pub fn step_aside(
    network: &FlowNetwork,
    from: &FlowNetwork,
    built: &[Built],
    base: &Heightmap,
) -> (FlowNetwork, AsideReport) {
    let _span = tracing::debug_span!("fn.water.step_aside").entered();
    let mut out = network.clone();
    let mut report = AsideReport::default();
    let cell = f64::from(base.cell_m);
    if !(cell.is_finite() && cell > 0.0) || built.is_empty() {
        return (out, report);
    }
    let kept = kept_by(built, base);
    let near = Near::of(
        built
            .iter()
            .enumerate()
            .map(|(k, b)| (k, b.line.as_slice())),
    );
    let drawn: BTreeMap<&str, &[Pt]> = from
        .reaches
        .iter()
        .map(|reach| (reach.id.as_str(), reach.points.as_slice()))
        .collect();
    let open: BTreeMap<String, [bool; 2]> = open_ends(network)
        .into_iter()
        .map(|(id, ends)| (id.to_owned(), ends))
        .collect();
    let lakes = LakesAt::of(&network.lakes);
    let bounds: Vec<Bounds> = built.iter().map(|one| box_of(&one.line)).collect();
    // the rivers first, so that the streams keep clear of where they went
    for class in [WaterClass::River, WaterClass::Stream] {
        let waters = Near::of(
            out.reaches
                .iter()
                .enumerate()
                .map(|(k, reach)| (k, reach.points.as_slice())),
        );
        for index in 0..out.reaches.len() {
            let Some(reach) = out.reaches.get(index).filter(|reach| reach.class == class) else {
                continue;
            };
            let length = reach.length_m();
            let sound = length.is_finite()
                && length > STATION_M
                && length <= STATION_M * STATIONS_MAX
                && reach.points.len() <= POINTS_MAX
                && reach.culverts.is_empty();
            if !sound {
                continue;
            }
            let others = out.reaches.iter().enumerate();
            let others = others
                .filter(|(k, _)| *k != index)
                .map(|(_, other)| (other.points.as_slice(), box_of(&other.points)));
            let own = (reach.points.as_slice(), box_of(&reach.points));
            let crossings = lines_in(built, &bounds)
                .chain(others)
                .flat_map(|line| crossed_in(line, own))
                .collect();
            let site = Site {
                crossings,
                reach,
                from: drawn.get(reach.id.as_str()).copied(),
                length,
                measured: Measured::of(&reach.points),
                lakes: &lakes,
                built,
                bounds: &bounds,
                near: &near,
                waters: &waters,
                index,
                network: &out,
                base,
                kept: &kept,
            };
            let short = |line: &[Pt]| metres_of(line, &|p| site.short(p));
            let before = short(&reach.points);
            report.short_m[0] += before;
            if reach.in_area {
                report.short_m[1] += before;
                report.stayed.extend(site.stays(before));
                continue;
            }
            let ends = open.get(&reach.id).copied().unwrap_or_default();
            let line = (before > 0.0 || rooms(reach, cell).1 > rooms(reach, cell).0)
                .then(|| site.solve(ends))
                .flatten();
            let Some(line) = line else {
                report.short_m[1] += before;
                continue;
            };
            report.short_m[1] += short(&line);
            let moved = |p: Pt| distance_to_line(&reach.points, p);
            report.metres += metres_of(&line, &|p| moved(p) > MOVED_M);
            report.furthest_m = line
                .iter()
                .map(|&p| moved(p))
                .fold(report.furthest_m, f64::max);
            report.reaches += 1;
            if let Some(reach) = out.reaches.get_mut(index) {
                reach.points = line;
            }
        }
    }
    (out, report)
}

/// The caps that keep the water of `aside`, which made room beside a road or a track, as low as it stands on its line in
/// `settled`: a reach that moved to higher ground is cut into it. Only the reaches whose lines differ have any.
#[must_use]
pub fn caps_as_before(settled: &FlowNetwork, aside: &FlowNetwork, base: &Heightmap) -> Caps {
    let mut caps = Caps::default();
    let had: BTreeMap<&str, &Reach> = settled
        .reaches
        .iter()
        .map(|reach| (reach.id.as_str(), reach))
        .collect();
    let moved: Vec<(&Reach, &Reach)> = aside
        .reaches
        .iter()
        .filter_map(|reach| Some((reach, *had.get(reach.id.as_str())?)))
        .filter(|(reach, had)| reach.points != had.points)
        .collect();
    if moved.is_empty() {
        return caps;
    }
    let ((before, _), (after, _)) = (water_levels(settled, base), water_levels(aside, base));
    for (reach, had) in moved {
        let Some(knots) = after.reach_bank_top.get(&reach.id) else {
            continue;
        };
        let tops = knots
            .iter()
            .map(|&(along, _)| {
                let at = point_along(&reach.points, along);
                before
                    .bank_top(&had.id, along_line(&had.points, at))
                    .filter(|top| top.is_finite())
                    .unwrap_or(f64::INFINITY)
            })
            .collect();
        caps.reaches.insert(reach.id.clone(), tops);
    }
    caps
}
