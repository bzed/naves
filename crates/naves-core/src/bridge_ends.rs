// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The holes at the ends of the bridges: the places of a carriageway that have neither a deck nor ground under them,
//! measured on what was built (the placed decks and the finished ground, as the game reads both).
//!
//! The terrain is a grid of some metres a cell. Where a road ends at a deck that crosses the grid at an angle, the cell
//! under the end of the road has corners under the deck, and a corner that is cut for the deck or for the water below it
//! takes the ground under the road down with it.

use std::collections::BTreeMap;

use crate::bridgeground::BridgeSpan;
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::lot::segment_distance;
use crate::profile::RoadStrip;

/// How far under a carriageway the ground may lie before a car falls into it, in metres.
pub const HOLE_MIN_M: f64 = 0.3;

/// How much of a carriageway must be open before it is told, in square metres: less than a wheel does not fall into.
pub const HOLE_MIN_M2: f64 = 0.5;

/// How far from the end of a deck, along the road, the carriageway is read, in metres.
const END_M: f64 = 8.0;

/// How far apart the places are that are read, along the road and across it, in metres.
const STEP_M: f64 = 0.25;

/// The most places read along one segment of a road.
const STEPS_MAX: f64 = 10_000.0;

/// How far beside the edge of a deck a place still counts as on it, in metres: the rounding of the ports.
const DECK_EDGE_M: f64 = 0.05;

/// How far above or below a road a deck may lie and still carry it, in metres.
const DECK_STEP_M: f64 = 1.0;

/// A hole in the road at the end of a bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct EndHole {
    /// The bridge, by its stretch.
    pub bridge: String,
    /// The deepest place.
    pub at: Pt,
    /// How much of the carriageway is open, in square metres.
    pub area_m2: f64,
    /// How far under the road the ground lies at the deepest place, in metres.
    pub depth_m: f64,
}

/// How far under a deck the ground is raised to, in metres: it carries the road up to the deck and does not show through it.
const UNDER_DECK_M: f64 = 0.05;

/// How far beside another road the ground is that road's, in cells of the terrain: its pieces read the cells they touch.
const OTHER_ROAD_CELLS: f64 = 1.0;

/// The middles of steps of at most [`STEP_M`] over `length`, as shares of it, with the length of a step.
fn shares(length: f64) -> (f64, impl Iterator<Item = f64>) {
    let count = if length.is_finite() && length > 0.0 {
        (length / STEP_M).ceil().clamp(1.0, STEPS_MAX)
    } else {
        0.0
    };
    let places = std::iter::successors(Some(0.0_f64), |k| Some(k + 1.0))
        .take_while(move |k| *k < count)
        .map(move |k| (k + 0.5) / count);
    (length / count.max(1.0), places)
}

/// The ends of the bridges a road goes on from: where two steps of a grid meet the road does not end.
struct Ends<'a> {
    spans: &'a [BridgeSpan],
    /// Each free end: its span, its place and the height of the deck there.
    at: Vec<(usize, Pt, f64)>,
}

/// A place of a carriageway at the end of a bridge that no deck carries.
struct Open {
    /// The end, by its number in [`Ends::at`].
    end: usize,
    /// The place.
    at: Pt,
    /// The height of the road there.
    road: f64,
    /// The segment of the road, from its start to its end.
    line: ((f64, f64, f64), (f64, f64, f64)),
    /// How much of the carriageway it stands for, in square metres.
    area_m2: f64,
}

impl<'a> Ends<'a> {
    fn of(spans: &'a [BridgeSpan]) -> Ends<'a> {
        let at = crate::conform::free_ends(spans)
            .into_iter()
            .zip(spans)
            .enumerate()
            .flat_map(|(index, (free, span))| {
                [(free.0, span.first), (free.1, span.second)]
                    .into_iter()
                    .filter_map(move |(free, at)| free.then_some((index, (at.0, at.1), at.2)))
            })
            .collect();
        Ends { spans, at }
    }

    /// Calls `visit` for every place of the carriageway of `strips` within 8 m of the end of a deck that lies on no deck
    /// at the road's height: of the roads that lead over the bridge, and of those that meet them at its end. `width_share` is the part of the road's width that is read; on a bridge it is
    /// no wider than the deck, whose own width that is.
    fn open(&self, strips: &[RoadStrip], width_share: f64, visit: &mut dyn FnMut(&Open)) {
        for (index, strip) in strips.iter().enumerate() {
            for (segment, pair) in strip.joints.windows(2).enumerate() {
                let &[a, b] = pair else { continue };
                let length = (b.0 - a.0).hypot(b.1 - a.1);
                // a road under or over the bridge is none that meets it
                let meets = |deck: f64| (deck - a.2).abs().min((deck - b.2).abs()) <= DECK_STEP_M;
                let close: Vec<(usize, &BridgeSpan, Pt)> = self
                    .at
                    .iter()
                    .enumerate()
                    .filter_map(|(end, &(span, at, deck))| {
                        let span = self.spans.get(span)?;
                        ((span.own_strips.contains(&index) || meets(deck))
                            && segment_distance(at, (a.0, a.1), (b.0, b.1)) <= END_M)
                            .then_some((end, span, at))
                    })
                    .collect();
                if close.is_empty() || !(length.is_finite() && length > 0.0) {
                    continue;
                }
                let on_bridge = strip.bridge.get(segment).copied().unwrap_or(false);
                let left = (-(b.1 - a.1) / length, (b.0 - a.0) / length);
                let (step, along) = shares(length);
                for t in along {
                    let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    let road = a.2 + (b.2 - a.2) * t;
                    let Some((end, span, _)) = close
                        .iter()
                        .map(|&(end, span, at)| (end, span, (at.0 - p.0).hypot(at.1 - p.1)))
                        .filter(|&(_, _, distance)| distance <= END_M)
                        .min_by(|x, y| x.2.total_cmp(&y.2))
                    else {
                        continue;
                    };
                    let mut half = strip.half_width * width_share;
                    if on_bridge {
                        half = half.min(span.shape.deck_half_width);
                    }
                    let (wide, places) = shares(2.0 * half);
                    for s in places {
                        let off = (2.0 * s - 1.0) * half;
                        let at = (p.0 + left.0 * off, p.1 + left.1 * off);
                        if !self.spans.iter().any(|span| on_deck(span, at, road)) {
                            visit(&Open {
                                end,
                                at,
                                road,
                                line: (a, b),
                                area_m2: step * wide,
                            });
                        }
                    }
                }
            }
        }
    }
}

/// The holes at the ends of the bridges `spans` in the carriageways of `strips`, one for each end with one, in the order of
/// the spans: `ground` is the finished ground as the game reads it, and `width_share` the part of the road's width that is
/// read. A road is read within 8 m of the end of a deck, before it and on it, wherever no deck lies at its height.
#[must_use]
pub fn end_holes(
    strips: &[RoadStrip],
    spans: &[BridgeSpan],
    ground: &dyn Fn(Pt) -> f64,
    width_share: f64,
) -> Vec<EndHole> {
    let ends = Ends::of(spans);
    let mut holes: Vec<Option<EndHole>> = vec![None; ends.at.len()];
    ends.open(strips, width_share, &mut |open| {
        let depth = open.road - ground(open.at);
        if !depth.is_finite() || depth <= HOLE_MIN_M {
            return;
        }
        let Some(slot) = holes.get_mut(open.end) else {
            return;
        };
        let hole = slot.get_or_insert_with(|| EndHole {
            bridge: ends
                .at
                .get(open.end)
                .and_then(|(span, ..)| spans.get(*span))
                .map_or_else(String::new, |span| span.stretch.clone()),
            at: open.at,
            area_m2: 0.0,
            depth_m: 0.0,
        });
        hole.area_m2 += open.area_m2;
        if depth > hole.depth_m {
            hole.depth_m = depth;
            hole.at = open.at;
        }
    });
    holes
        .into_iter()
        .flatten()
        .filter(|hole| hole.area_m2 >= HOLE_MIN_M2)
        .collect()
}

/// Raises `ground` under the ends of the bridges `spans`, so that a carriageway of `strips` has ground at its own height up to
/// the deck: every vertex of a cell that such a place reads comes up to the road, carried on in its own grade, and under a
/// deck to just below it. Nothing is lowered. A vertex that another road beside or under the bridge reads comes up to no more
/// than the height of that road, and ground shaped by hand (`held`) stays as it is.
/// Returns the vertices that were raised, with the height each had, in ascending order.
pub fn close_ends(
    ground: &mut Heightmap,
    strips: &[RoadStrip],
    spans: &[BridgeSpan],
    held: &[bool],
) -> BTreeMap<usize, f32> {
    let size = usize::try_from(ground.size).unwrap_or(0).max(1);
    let cell = f64::from(ground.cell_m);
    let place = |vertex: usize| {
        let at = |index: usize| f64::from(u32::try_from(index).unwrap_or(u32::MAX)) * cell;
        (at(vertex % size), at(vertex / size))
    };
    let ends = Ends::of(spans);
    // what each vertex is wanted at: by the nearest open place that reads it
    let mut wanted: BTreeMap<usize, (f64, f64, usize)> = BTreeMap::new();
    ends.open(strips, 1.0, &mut |open| {
        for (vertex, _) in ground.game_weights(open.at.0, open.at.1) {
            let p = place(vertex);
            let distance = (p.0 - open.at.0).hypot(p.1 - open.at.1);
            if wanted
                .get(&vertex)
                .is_some_and(|&(have, _, _)| have <= distance)
            {
                continue;
            }
            let (a, b) = open.line;
            let run2 = (b.0 - a.0).powi(2) + (b.1 - a.1).powi(2);
            let grade = ((p.0 - open.at.0) * (b.0 - a.0) + (p.1 - open.at.1) * (b.1 - a.1)) / run2;
            wanted.insert(
                vertex,
                (distance, open.road + (b.2 - a.2) * grade, open.end),
            );
        }
    });
    let mut raised = BTreeMap::new();
    for (vertex, (_, height, end)) in wanted {
        if held.get(vertex).copied().unwrap_or(false) {
            continue;
        }
        let p = place(vertex);
        let under = spans
            .iter()
            .filter_map(|span| {
                let (along, across) = span.locate(p)?;
                ((0.0..=span.length()).contains(&along)
                    && across.abs() <= span.shape.deck_half_width + cell)
                    .then(|| span.deck_at(along) - UNDER_DECK_M)
            })
            .fold(height, f64::min);
        let own = ends.at.get(end).and_then(|(span, ..)| spans.get(*span));
        let up_to = strips
            .iter()
            .enumerate()
            .filter(|(index, _)| own.is_none_or(|span| !span.own_strips.contains(index)))
            .filter_map(|(_, strip)| road_at(strip, p, OTHER_ROAD_CELLS * cell))
            .fold(under, f64::min);
        if let Some(h) = ground.h.get_mut(vertex)
            && up_to.is_finite()
            && up_to > f64::from(*h)
        {
            #[expect(clippy::cast_possible_truncation, reason = "heights are stored as f32")]
            let up = up_to as f32;
            raised.insert(vertex, *h);
            *h = up;
        }
    }
    raised
}

/// The lowest height of the road `strip` on the ground where `p` lies within `beside_m` of its edge.
fn road_at(strip: &RoadStrip, p: Pt, beside_m: f64) -> Option<f64> {
    strip
        .joints
        .windows(2)
        .enumerate()
        .filter(|(segment, _)| !strip.bridge.get(*segment).copied().unwrap_or(false))
        .filter_map(|(_, pair)| {
            let &[a, b] = pair else { return None };
            let run = (b.0 - a.0, b.1 - a.1);
            let length2 = run.0 * run.0 + run.1 * run.1;
            (segment_distance(p, (a.0, a.1), (b.0, b.1)) <= strip.half_width + beside_m).then(
                || {
                    let t = if length2 > 0.0 {
                        (((p.0 - a.0) * run.0 + (p.1 - a.1) * run.1) / length2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    a.2 + (b.2 - a.2) * t
                },
            )
        })
        .min_by(f64::total_cmp)
}

/// Whether the deck of `span` lies at `p` at about the height `road`.
pub(crate) fn on_deck(span: &BridgeSpan, p: Pt, road: f64) -> bool {
    span.locate(p).is_some_and(|(along, across)| {
        along >= -DECK_EDGE_M
            && along <= span.length() + DECK_EDGE_M
            && across.abs() <= span.shape.deck_half_width + DECK_EDGE_M
            && (span.deck_at(along) - road).abs() <= DECK_STEP_M
    })
}
