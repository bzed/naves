// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The upper course of a river, and the bridges over it (design 2027-01-02, water at roads, section 3).
//!
//! The main stream of a valley carries a river's name further down, and OpenStreetMap draws it as a stream up to there. It
//! keeps the bridges the map has for it: [`upper_courses`] finds its reaches, and [`crate::bridgekind`] makes no fill over
//! pipes of a bridge over them.
//!
//! **Where such a bridge stands too low over its water the water comes down first**, as it does for a pipe and by as much:
//! the solve of the road heights asks the road only for what the water cannot give ([`give_way`]), and the levels are then
//! capped under the deck as it is built ([`deck_caps`]). Where the ground beside a short deck closes the stream all the same,
//! it is opened ([`bridged`]) or led through a row of pipes under the bridge ([`crate::water::pipes`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::corridor::{Pt, WaterClass};
use crate::rail::point_along;
use crate::water::beds::{Water, figures, nearest_on};
use crate::water::bridges::WaterUnderDeck;
use crate::water::crossings::{CrossingKind, Part, Passage, SpanKind, Spans, WaterCrossing};
use crate::water::levels::{Levels, arriving_at};
use crate::water::network::{FlowNetwork, Reach};
use crate::water::openings::Closed;
use crate::water::passages::{
    CROSSING_LOWER_MAX_M, Lowered, PIPE_ROOM_M, ROOM_TOL_M, by_id, held_by,
};
use crate::water::{BANK_FREEBOARD_M, WATER_CLEARANCE_ROW_M};

/// How far outside the channel of a reach a place on a deck still lies over it, in metres.
const OVER_M: f64 = 1.0;

/// How long the longest way of the water down to the end of each reach of `net` is, in metres. Reaches that lead into
/// themselves have only what is known of them.
fn lengths_down(net: &FlowNetwork, arriving: &[Vec<usize>]) -> Vec<f64> {
    let mut longest: Vec<f64> = net.reaches.iter().map(Reach::length_m).collect();
    let mut waits: Vec<usize> = arriving.iter().map(Vec::len).collect();
    // a reach that ends at a fork goes on in each of its arms
    let mut into: Vec<Vec<usize>> = vec![Vec::new(); net.reaches.len()];
    for (down, arms) in arriving.iter().enumerate() {
        for &arm in arms {
            if let Some(list) = into.get_mut(arm) {
                list.push(down);
            }
        }
    }
    let mut ready: VecDeque<usize> = waits
        .iter()
        .enumerate()
        .filter(|(_, left)| **left == 0)
        .map(|(index, _)| index)
        .collect();
    while let Some(at) = ready.pop_front() {
        let above = longest.get(at).copied().unwrap_or(0.0);
        for &down in into.get(at).into_iter().flatten() {
            let Some(own) = net.reaches.get(down).map(Reach::length_m) else {
                continue;
            };
            if let Some(length) = longest.get_mut(down) {
                *length = length.max(above + own);
            }
            if let Some(left) = waits.get_mut(down) {
                *left = left.saturating_sub(1);
                if *left == 0 {
                    ready.push_back(down);
                }
            }
        }
    }
    longest
}

/// The ids of the reaches of `net` that are the upper course of a river: from every place where a river begins, the longest
/// water that arrives there, up to its source or to the edge of the map.
#[must_use]
pub fn upper_courses(net: &FlowNetwork) -> BTreeSet<String> {
    let _span = tracing::debug_span!("fn.water.upper_courses").entered();
    let arriving = arriving_at(net);
    let lengths = lengths_down(net, &arriving);
    let class = |index: usize| net.reaches.get(index).map(|reach| reach.class);
    let arms = |index: usize| arriving.get(index).map_or(&[][..], Vec::as_slice);
    let longest = |index: usize| {
        arms(index).iter().copied().max_by(|&a, &b| {
            let length = |index: usize| lengths.get(index).copied().unwrap_or(0.0);
            // of two as long the first
            length(a).total_cmp(&length(b)).then_with(|| b.cmp(&a))
        })
    };
    let river = Some(WaterClass::River);
    let mut out = BTreeSet::new();
    for begins in 0..net.reaches.len() {
        if class(begins) != river || arms(begins).iter().any(|&arm| class(arm) == river) {
            continue;
        }
        let mut at = begins;
        while let Some(arm) = longest(at) {
            if !net
                .reaches
                .get(arm)
                .is_some_and(|reach| out.insert(reach.id.clone()))
            {
                break;
            }
            at = arm;
        }
    }
    out
}

/// The lines of the upper courses of the rivers of `net` ([`upper_courses`]), in the order of the reaches.
#[must_use]
pub fn upper_lines(net: &FlowNetwork) -> Vec<Vec<Pt>> {
    let upper = upper_courses(net);
    net.reaches
        .iter()
        .filter(|reach| upper.contains(&reach.id))
        .map(|reach| reach.points.clone())
        .collect()
}

/// Whether the water along `line` runs through the place `p` of a water line that may have been drawn with fewer points.
pub(crate) fn runs_through(line: &[Pt], p: Pt) -> bool {
    nearest_on(line, p).is_some_and(|(distance, _)| distance <= OVER_M)
}

/// The reach of `upper` that lies under the place `p` of a deck, by its place in the network, and how far along it.
fn under<'a>(
    net: &'a FlowNetwork,
    upper: &BTreeSet<String>,
    p: Pt,
) -> Option<(usize, &'a Reach, f64)> {
    net.reaches
        .iter()
        .enumerate()
        .filter(|(_, reach)| upper.contains(&reach.id))
        .filter_map(|(index, reach)| {
            let (bed_m, depth_m, slope) = figures(reach.channel);
            let (distance, along) = nearest_on(&reach.points, p)?;
            (distance <= bed_m / 2.0 + depth_m / slope + OVER_M)
                .then_some((distance, (index, reach, along)))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, found)| found)
}

/// How far to either side of its bridge a stream is kept open, in metres along it.
pub const KEPT_OPEN_M: f64 = 20.0;

/// The parts of the streams of `net` that are the upper course of a river and go under one of the bridges among
/// `crossings`: [`KEPT_OPEN_M`] to either side, but not into what the `spans` leave out. The ground of the road is opened
/// there where it closes them ([`crate::water::openings`]). Parts of one reach do not overlap.
#[must_use]
pub fn bridged(net: &FlowNetwork, crossings: &[WaterCrossing], spans: &Spans) -> Vec<Part> {
    let upper = upper_courses(net);
    let mut out: Vec<Part> = Vec::new();
    for reach in &net.reaches {
        if reach.class != WaterClass::Stream || !upper.contains(&reach.id) {
            continue;
        }
        let shut: Vec<(f64, f64)> = spans
            .get(&reach.id)
            .into_iter()
            .flatten()
            .filter(|span| span.kind == SpanKind::LeftOut)
            .map(|span| (span.from_m, span.to_m))
            .collect();
        let mut at: Vec<f64> = crossings
            .iter()
            .filter(|c| c.reach == reach.id && matches!(c.kind, CrossingKind::Bridge { .. }))
            .map(|c| c.along_m)
            .filter(|at| !shut.iter().any(|(from, to)| (*from..=*to).contains(at)))
            .collect();
        at.sort_by(f64::total_cmp);
        let first = out.len();
        for at in at {
            let before = shut.iter().map(|s| s.1).filter(|to| *to < at);
            let behind = shut.iter().map(|s| s.0).filter(|from| *from > at);
            let from_m = before.fold((at - KEPT_OPEN_M).max(0.0), f64::max);
            let to_m = behind.fold((at + KEPT_OPEN_M).min(reach.length_m()), f64::min);
            match out.get_mut(first..).and_then(<[Part]>::last_mut) {
                Some(last) if from_m <= last.to_m => last.to_m = last.to_m.max(to_m),
                _ => out.push(Part {
                    reach: reach.id.clone(),
                    from_m,
                    to_m,
                }),
            }
        }
    }
    out
}

/// A passage for each of the `closed` places of the streams of `net`, under the nearest of the bridges among `crossings`:
/// its deck is too short for an opening on this terrain, and the water goes through a row of pipes there. Its only part is
/// the closed place, and its crossing lies in it. A river gets none, and nor does a place with no bridge over its reach.
#[must_use]
pub fn closed_passages(
    net: &FlowNetwork,
    crossings: &[WaterCrossing],
    closed: &[Closed],
) -> Vec<Passage> {
    let reaches = by_id(net);
    closed
        .iter()
        .filter_map(|place| {
            let &(_, reach) = reaches.get(place.reach.as_str())?;
            if reach.class == WaterClass::River {
                return None;
            }
            let beside = |along: f64| (place.from_m - along).max(along - place.to_m).max(0.0);
            let crossing = crossings
                .iter()
                .filter(|c| matches!(c.kind, CrossingKind::Bridge { .. }) && c.reach == place.reach)
                .min_by(|a, b| beside(a.along_m).total_cmp(&beside(b.along_m)))?;
            // the row is looked for from there: beside the bridge the water may be open
            let along_m = crossing
                .along_m
                .clamp(place.from_m, place.to_m.max(place.from_m));
            Some(Passage {
                crossing: WaterCrossing {
                    along_m,
                    at: point_along(&reach.points, along_m),
                    ..crossing.clone()
                },
                parts: vec![Part {
                    reach: place.reach.clone(),
                    from_m: place.from_m,
                    to_m: place.to_m,
                }],
                line: Vec::new(),
                half_m: 0.0,
            })
        })
        .collect()
}

/// Takes the surface under the `decks` over the upper course of a river to where the water may come down for them
/// ([`CROSSING_LOWER_MAX_M`], and not under the lake or the larger water it flows into): a road has to rise only for the
/// rest.
pub fn give_way(water: &Water<'_>, decks: &mut [WaterUnderDeck]) {
    let (net, levels) = water.parts();
    let upper = upper_courses(net);
    if upper.is_empty() {
        return;
    }
    let reaches = by_id(net);
    for deck in decks {
        let Some((_, reach, along)) = under(net, &upper, deck.at) else {
            continue;
        };
        let Some(top) = levels.bank_top(&reach.id, along) else {
            continue;
        };
        let held =
            held_by(&reaches, levels, reach).map_or(f64::NEG_INFINITY, |held| held.0.min(top));
        let lowest = (top - CROSSING_LOWER_MAX_M).max(held) - BANK_FREEBOARD_M;
        deck.surface = deck.surface.min(lowest);
    }
}

/// A place of a bridge as it is built over water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckOver {
    /// The place on the line of the bridge.
    pub at: Pt,
    /// How high the underside of the deck is there, in metres.
    pub underside_m: f64,
    /// How high the road or the track on it is, in metres.
    pub road_m: f64,
}

/// How high the bank tops of `net` may stand so that the upper courses of its rivers have [`WATER_CLEARANCE_ROW_M`] of air
/// under their bridges, in the form of [`crate::water::passages::pipe_caps`] and within the same limits. `decks` are places
/// of the bridges over the water. Under a thin deck there is room for a pipe as well: the ground under a short one may stay
/// closed, and the road beside it stands over the pipe.
#[must_use]
pub fn deck_caps(
    net: &FlowNetwork,
    first: &Levels,
    decks: &[DeckOver],
) -> BTreeMap<String, Vec<f64>> {
    let _span = tracing::debug_span!("fn.water.deck_caps").entered();
    let upper = upper_courses(net);
    let reaches = by_id(net);
    let mut lowered = Lowered::of(net, first);
    for deck in decks {
        let Some((index, reach, along)) = under(net, &upper, deck.at) else {
            continue;
        };
        let floor = held_by(&reaches, first, reach).map_or(f64::NEG_INFINITY, |held| held.0);
        let air = deck.underside_m - WATER_CLEARANCE_ROW_M + BANK_FREEBOARD_M;
        // the grid solve may lay the road a little lower than the one that is read here
        let pipe = deck.road_m - PIPE_ROOM_M - ROOM_TOL_M + reach.channel.depth_m;
        let wanted = air.min(pipe).max(floor);
        lowered.take_down((index, reach), (along, along), &|_, _| wanted);
    }
    lowered.caps
}
