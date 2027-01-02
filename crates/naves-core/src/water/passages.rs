// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The room a pipe needs where water goes under a road or a railway (design 2027-01-02, water at roads, section 1).
//!
//! A pipe of [`PIPE_MIN_M`] with [`COVER_M`] over it has to fit between the road and the bed of the water. Where the first
//! levels leave less, **the water comes down**: [`pipe_caps`] caps the bank top over the whole [`Passage`], by no more than
//! [`CROSSING_LOWER_MAX_M`]. Up the water the cap rises from there at [`CROSSING_RISE_DEG`] until it meets the level the
//! water had, into the reaches that arrive too, so that the bed slopes down to the pipe and does not fall into it; down the
//! water the running minimum of [`crate::water::levels::water_levels_under`] goes on as it always does.
//!
//! **A hillside that is steeper than that slope** would never meet it: the cut would run to the source of the water, ever
//! deeper. There the cap rises with the water's own fall and 1 in 10 more.
//!
//! **The water it flows into stays where it is.** A level never rises on its way, so a side stream that is taken under its
//! river or its lake would take that down with it. The bed of a crossing therefore goes no lower than the level of the next
//! lake or larger water down its way.
//!
//! Where the lowest bed still leaves too little room, [`road_ties`] asks the road to stand higher, in both height solves and
//! behind the limits of its own grade. What no one could give is told by [`closed`].

use std::collections::{BTreeMap, BTreeSet};

use crate::bridgekind::COVER_M;
use crate::corridor::{BankTie, Pt, TieEnd};
use crate::railgraph::nearest_on_segment;
use crate::water::BANK_FREEBOARD_M;
use crate::water::beds::WATER_TIE_ABOVE_M;
use crate::water::crossings::{
    CROSSING_REACH_MAX_M, CrossingKind, Part, Passage, WaterCrossing, distance_to_line,
};
use crate::water::levels::{Levels, arriving_at};
use crate::water::network::{FlowNetwork, NodeRef, Reach};
use crate::water::stands::{Built, SAME_PLACE_M, Stand};

/// The smallest pipe under a road, by its outer diameter in metres.
pub const PIPE_MIN_M: f64 = 1.0;

/// How far under the road the bed of a crossing lies at least, in metres: the smallest pipe and the ground over it.
pub const PIPE_ROOM_M: f64 = PIPE_MIN_M + COVER_M;

/// How far the water comes down at most for a pipe, in metres.
pub const CROSSING_LOWER_MAX_M: f64 = 4.0;

/// How steep the bed comes down to a crossing from upstream at most, in degrees, where the water does not fall faster itself.
pub const CROSSING_RISE_DEG: f64 = 20.0;

/// How far before a crossing the bed is already as low as under it, in metres: the slope of the road comes down there, and the
/// pipe ends at the foot of it.
pub const MOUTH_FLAT_M: f64 = 4.0;

/// How much faster than the water itself a cut rises on a steep hillside, in metres for each metre along the water.
const CUT_CLOSES: f64 = 0.1;

/// How much room may be missing before a crossing is told, in metres.
pub const ROOM_TOL_M: f64 = 0.1;

/// The step the water under a road is read in, in metres.
const STEP_M: f64 = 0.5;

/// How far beside its line a road may be built and still be the road of the crossing, in metres.
const BUILT_ASIDE_M: f64 = 4.0;

/// How far from the crossing the line of the stretch that is held for it may lie, in metres.
const ON_LINE_M: f64 = 1.0;

/// What keeps a crossing from the room a pipe needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// The bed would lie under the level of this lake, which the water flows into.
    Lake(String),
    /// The bed would lie under this larger water, which it flows into.
    River(String),
    /// The water came down as far as it may, and a track keeps its height.
    Railway,
    /// The water came down as far as it may, and the road cannot rise within its grade.
    Road,
}

/// A crossing that has no room for a pipe.
#[derive(Debug, Clone, PartialEq)]
pub struct Closed {
    /// The crossing.
    pub crossing: WaterCrossing,
    /// How much height is missing, in metres.
    pub missing_m: f64,
    /// What is in the way.
    pub cause: Cause,
}

/// The reaches of a network by id.
pub(super) type ById<'a> = BTreeMap<&'a str, (usize, &'a Reach)>;

pub(super) fn by_id(net: &FlowNetwork) -> ById<'_> {
    net.reaches
        .iter()
        .enumerate()
        .map(|(index, reach)| (reach.id.as_str(), (index, reach)))
        .collect()
}

/// The level the bank top of `reach` may not go under for a crossing, so that the water it flows into keeps its own, and
/// that water: the next lake, or the next reach of a larger class.
pub(super) fn held_by(reaches: &ById<'_>, levels: &Levels, reach: &Reach) -> Option<(f64, Cause)> {
    let mut at = reach;
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    while seen.insert(&at.id) && !at.cut {
        match at.downstream.as_ref()? {
            NodeRef::Lake(id) => {
                let level = levels.lake_level.get(id)?;
                return Some((level + BANK_FREEBOARD_M, Cause::Lake(id.clone())));
            }
            NodeRef::Reach(id, share) => {
                let &(_, next) = reaches.get(id.as_str())?;
                if next.class < at.class {
                    let top = levels.bank_top(id, share * next.length_m())?;
                    return Some((top, Cause::River(id.clone())));
                }
                at = next;
            }
        }
    }
    None
}

/// The places of `part` that lie under the road of `passage`, in metres along its reach, with where they are.
fn under_road(passage: &Passage, part: &Part, reach: &Reach) -> Vec<(f64, Pt)> {
    let steps = std::iter::successors(Some(part.from_m), |at| Some(at + STEP_M))
        .take_while(|at| *at < part.to_m)
        .chain([part.to_m]);
    let own = (part.reach == passage.crossing.reach)
        .then_some((passage.crossing.along_m, passage.crossing.at));
    steps
        .map(|at| (at, crate::rail::point_along(&reach.points, at)))
        .filter(|&(_, p)| distance_to_line(p, &passage.line) <= passage.half_m + SAME_PLACE_M)
        .chain(own)
        .collect()
}

/// The places of `part` under the road of `passage` where the road is built, in metres along its reach, with how high it
/// stands there. They are read one by one: a road that runs down beside the water is lower where the water is lower.
///
/// What else is built over the water there counts too, and as far up and down the water as it goes on without a gap, no
/// further than [`CROSSING_REACH_MAX_M`]: the pipe lies under all of it.
fn road_over(passage: &Passage, part: &Part, reach: &Reach, built: &Built) -> Vec<(f64, f64)> {
    let reach_m = passage.half_m + BUILT_ASIDE_M;
    let mut out: Vec<(f64, f64)> = under_road(passage, part, reach)
        .into_iter()
        .filter_map(|(along, p)| Some((along, built.near(p, reach_m)?)))
        .collect();
    let over = |along: f64| {
        let height = built.over(crate::rail::point_along(&reach.points, along))?;
        Some((along, height))
    };
    let steps = |from: f64| std::iter::successors(Some(from), |at| Some(at + STEP_M));
    out.extend(
        steps(part.from_m)
            .take_while(|at| *at < part.to_m)
            .filter_map(over),
    );
    let down = (part.to_m + CROSSING_REACH_MAX_M).min(reach.length_m());
    let up = (part.from_m - CROSSING_REACH_MAX_M).max(0.0);
    out.extend(
        steps(part.to_m)
            .take_while(|at| *at <= down)
            .map_while(over),
    );
    out.extend(
        steps(-part.from_m)
            .take_while(|at| -*at >= up)
            .map_while(|at| over(-at)),
    );
    out
}

/// The lowest of `road` from `from` to `to` metres along the water, else the height at the place next to them.
fn lowest_between(road: &[(f64, f64)], from: f64, to: f64) -> Option<f64> {
    let off = |along: f64| (from - along).max(along - to).max(0.0);
    let nearest = road.iter().map(|&(along, _)| off(along)).reduce(f64::min)?;
    road.iter()
        .filter(|&&(along, _)| off(along) <= nearest + SAME_PLACE_M)
        .map(|&(_, height)| height)
        .reduce(f64::min)
}

/// The caps at the knots of the reaches, with what they are made from.
pub(super) struct Lowered<'a> {
    net: &'a FlowNetwork,
    first: &'a Levels,
    arriving: Vec<Vec<usize>>,
    pub(super) caps: BTreeMap<String, Vec<f64>>,
}

impl<'a> Lowered<'a> {
    pub(super) fn of(net: &'a FlowNetwork, first: &'a Levels) -> Lowered<'a> {
        Lowered {
            net,
            first,
            arriving: arriving_at(net),
            caps: BTreeMap::new(),
        }
    }

    /// Caps the bank top of the reach `reach`, the one at `index` of the network, from `span.0` to `span.1` metres along it:
    /// each knot at what `wanted` gives for the metres between the knots beside it, by no more than
    /// [`CROSSING_LOWER_MAX_M`]. What lies up the water follows on a slope.
    pub(super) fn take_down(
        &mut self,
        (index, reach): (usize, &Reach),
        span: (f64, f64),
        wanted: &dyn Fn(f64, f64) -> f64,
    ) {
        // the knots on either side of the ends count too, so that the line between them lies low enough
        let knots = self.knots(&reach.id);
        let from = knots
            .partition_point(|&(at, _)| at <= span.0)
            .saturating_sub(1);
        let to = knots
            .partition_point(|&(at, _)| at < span.1)
            .min(knots.len().saturating_sub(1));
        let mut lowered_from = None;
        for knot in from..=to {
            let knots = self.knots(&reach.id);
            let Some(&(along, top)) = knots.get(knot) else {
                continue;
            };
            let before = knot.checked_sub(1).and_then(|k| knots.get(k));
            let after = knots.get(knot + 1);
            let wanted = wanted(before.map_or(along, |k| k.0), after.map_or(along, |k| k.0));
            let cap = wanted.max(top - CROSSING_LOWER_MAX_M);
            if self.cap(&reach.id, knot, cap) {
                lowered_from.get_or_insert((knot, cap));
            }
        }
        // what was low enough already asks for nothing up the water: an arm that ends higher keeps its fall
        if let Some((knot, top)) = lowered_from {
            self.slope_up(index, knot, top);
        }
    }

    fn knots(&self, reach: &str) -> &[(f64, f64)] {
        self.first
            .reach_bank_top
            .get(reach)
            .map_or(&[], Vec::as_slice)
    }

    /// Caps the knot `index` of `reach` at `top`: whether that is lower than what it had.
    fn cap(&mut self, reach: &str, index: usize, top: f64) -> bool {
        let knots = self.knots(reach);
        let Some(&(_, first)) = knots.get(index) else {
            return false;
        };
        if top >= first {
            return false;
        }
        let count = knots.len();
        let caps = self
            .caps
            .entry(reach.to_string())
            .or_insert_with(|| vec![f64::INFINITY; count]);
        match caps.get_mut(index) {
            Some(cap) if top < *cap => {
                *cap = top;
                true
            }
            _ => false,
        }
    }

    /// Caps what lies up the water of the knot `index` of the reach `reach`, which has the cap `top`, along a slope that rises
    /// until it meets the first level.
    fn slope_up(&mut self, reach: usize, index: usize, top: f64) {
        let steepest = CROSSING_RISE_DEG.to_radians().tan();
        let mut open = vec![(reach, index, top, MOUTH_FLAT_M)];
        while let Some((place, mut index, mut top, mut flat)) = open.pop() {
            let Some(reach) = self.net.reaches.get(place) else {
                continue;
            };
            let met = loop {
                let knots = self.knots(&reach.id);
                let Some(before) = index.checked_sub(1) else {
                    break false;
                };
                let (Some(&(from, high)), Some(&(to, low))) = (knots.get(before), knots.get(index))
                else {
                    break true;
                };
                let level = (to - from).clamp(0.0, flat);
                flat -= level;
                let run = (to - from - level).max(0.0);
                // the share of the water's own fall on the part that slopes
                let fall = if run > 0.0 {
                    (high - low) * run / (to - from)
                } else {
                    0.0
                };
                top += (run * steepest).max(fall + run * CUT_CLOSES);
                // and no cap asks for more than the limit under the water's own level
                top = top.max(high - CROSSING_LOWER_MAX_M);
                if !self.cap(&reach.id, before, top) {
                    break true;
                }
                index = before;
            };
            if met {
                continue;
            }
            for up in self.arriving.get(place).cloned().unwrap_or_default() {
                let Some(arrives) = self.net.reaches.get(up) else {
                    continue;
                };
                let knots = self.knots(&arrives.id);
                let (Some(last), Some(&(_, own))) = (knots.len().checked_sub(1), knots.last())
                else {
                    continue;
                };
                // the arms of a confluence may end at different heights, and each has the limit under its own
                let top = top.max(own - CROSSING_LOWER_MAX_M);
                if self.cap(&arrives.id, last, top) {
                    open.push((up, last, top, flat));
                }
            }
        }
    }
}

/// How high the bank tops of `net` may stand so that the water of every one of `passages` has room for a pipe under the road
/// or the track that is built there (`stands`): one cap for each knot of the `first` levels, by the id of the reach. A reach
/// nothing caps has no entry, and a road that is not built asks for nothing.
#[must_use]
pub fn pipe_caps(
    net: &FlowNetwork,
    first: &Levels,
    passages: &[Passage],
    stands: &[Stand],
) -> BTreeMap<String, Vec<f64>> {
    let _span = tracing::debug_span!("fn.water.pipe_caps").entered();
    let reaches = by_id(net);
    let built = Built::of(stands);
    let mut lowered = Lowered::of(net, first);
    for passage in passages {
        let parts: Vec<_> = passage
            .parts
            .iter()
            .filter_map(|part| {
                let &(index, reach) = reaches.get(part.reach.as_str())?;
                Some((part, index, reach, road_over(passage, part, reach, &built)))
            })
            .collect();
        // a part that only joins the others beside the road takes the lowest of it
        let Some(lowest) = parts
            .iter()
            .flat_map(|(_, _, _, road)| road.iter().map(|&(_, height)| height))
            .reduce(f64::min)
        else {
            continue;
        };
        for (part, index, reach, road) in parts {
            let floor = held_by(&reaches, first, reach).map_or(f64::NEG_INFINITY, |held| held.0);
            let places = || road.iter().map(|&(along, _)| along);
            let span = (
                places().fold(part.from_m, f64::min),
                places().fold(part.to_m, f64::max),
            );
            lowered.take_down((index, reach), span, &|before, after| {
                let over = lowest_between(&road, before, after).unwrap_or(lowest);
                (over - PIPE_ROOM_M + reach.channel.depth_m).max(floor)
            });
        }
    }
    lowered.caps
}

/// How high the road over `crossing` has to stand for a pipe over the lowest bed the water may have there
/// ([`CROSSING_LOWER_MAX_M`] under its `first` level, and not under the water it flows into).
#[must_use]
pub fn road_floor(net: &FlowNetwork, first: &Levels, crossing: &WaterCrossing) -> Option<f64> {
    floor_over(&by_id(net), first, crossing)
}

fn floor_over(reaches: &ById<'_>, first: &Levels, crossing: &WaterCrossing) -> Option<f64> {
    let &(_, reach) = reaches.get(crossing.reach.as_str())?;
    let top = first.bank_top(&crossing.reach, crossing.along_m)?;
    let held = held_by(reaches, first, reach).map_or(f64::NEG_INFINITY, |held| held.0.min(top));
    Some((top - CROSSING_LOWER_MAX_M).max(held) - reach.channel.depth_m + PIPE_ROOM_M)
}

/// The ties that ask the roads to leave room for a pipe over the lowest bed of the water ([`road_floor`]), one for each
/// culvert crossing of a road: a floor the road may stand over as high as it likes, and that gives way to the limits of
/// its grade as the other ties of the water do. Both height solves read it. `lines` are the stretches of the roads with
/// their lines as they are placed; the nearest one at the crossing is held. A track keeps its height and gets none.
#[must_use]
pub fn road_ties(
    net: &FlowNetwork,
    first: &Levels,
    crossings: &[WaterCrossing],
    lines: &[(String, Vec<Pt>)],
) -> Vec<BankTie> {
    let reaches = by_id(net);
    crossings
        .iter()
        .filter(|c| !c.rail && c.kind == CrossingKind::Culvert)
        .filter_map(|crossing| {
            let floor = floor_over(&reaches, first, crossing)?;
            let (_, line) = lines
                .iter()
                .filter(|(id, _)| of_one_road(id, &crossing.line))
                .map(|(id, points)| (distance_to(crossing.at, points), id))
                .filter(|(distance, _)| *distance <= ON_LINE_M)
                .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)))?;
            Some(BankTie {
                at_a: crossing.at,
                a: line.clone(),
                at_b: crossing.at,
                b: TieEnd::Fixed(floor),
                below_m: 0.0,
                above_m: WATER_TIE_ABOVE_M,
                water: true,
                soft: false,
            })
        })
        .collect()
}

/// Whether `id` is the stretch `of`, or a piece it was cut into for a bridge (`<of>/…`).
fn of_one_road(id: &str, of: &str) -> bool {
    id.strip_prefix(of)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn distance_to(p: Pt, points: &[Pt]) -> f64 {
    points
        .windows(2)
        .filter_map(|pair| match pair {
            &[a, b] => Some(nearest_on_segment(a, b, p).0),
            _ => None,
        })
        .map(|foot| (foot.0 - p.0).hypot(foot.1 - p.1))
        .fold(f64::INFINITY, f64::min)
}

/// The `passages` whose water has no room for a pipe under what is built (`stands`), with the `levels` the water ended up
/// with: how much height is missing, and what is in the way.
#[must_use]
pub fn closed(
    net: &FlowNetwork,
    levels: &Levels,
    passages: &[Passage],
    stands: &[Stand],
) -> Vec<Closed> {
    let _span = tracing::debug_span!("fn.water.closed_passages").entered();
    let reaches = by_id(net);
    let built = Built::of(stands);
    passages
        .iter()
        .filter_map(|passage| {
            let (missing_m, reach, top) = passage
                .parts
                .iter()
                .filter_map(|part| Some((part, reaches.get(part.reach.as_str())?.1)))
                .flat_map(|(part, reach)| {
                    road_over(passage, part, reach, &built)
                        .into_iter()
                        .filter_map(|(along, road)| {
                            let top = levels.bank_top(&part.reach, along)?;
                            let bed = top - reach.channel.depth_m;
                            Some((PIPE_ROOM_M - (road - bed), reach, top))
                        })
                        .collect::<Vec<_>>()
                })
                .max_by(|a, b| a.0.total_cmp(&b.0))?;
            let cause = held_by(&reaches, levels, reach)
                .filter(|(held, _)| top <= held + ROOM_TOL_M)
                .map_or(
                    if passage.crossing.rail {
                        Cause::Railway
                    } else {
                        Cause::Road
                    },
                    |(_, cause)| cause,
                );
            (missing_m > ROOM_TOL_M).then(|| Closed {
                crossing: passage.crossing.clone(),
                missing_m,
                cause,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corridor::WaterClass;

    #[test]
    fn a_larger_water_comes_first_in_the_order_of_the_classes() {
        assert!(WaterClass::River < WaterClass::Stream && WaterClass::Stream < WaterClass::Creek);
    }

    #[test]
    fn a_piece_of_a_road_is_told_from_another_road_whose_id_begins_the_same() {
        assert!(of_one_road("12#1", "12#1") && of_one_road("12#1/after0", "12#1"));
        assert!(!of_one_road("12#10", "12#1"));
    }
}
