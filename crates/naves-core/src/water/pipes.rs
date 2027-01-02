// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pipes that lead the water under the roads and the tracks (design 2027-01-02, water at roads, section 2).
//!
//! The terrain has no holes, so the bed of a stream ends on either side of a road. [`pipe_rows`] lays a row of concrete pipes
//! end to end from the one bed to the other: its bottom on the bed, its top [`COVER_M`] under the road as built, as wide as
//! that allows between [`PIPE_MIN_M`] and the model's own width. It reads what was built, the levels of the water and the
//! finished ground, and not the terrain the roads were planned on.
//!
//! **Where a row ends**: outside the span the crossing takes of the water, [`SHOWN_M`] beyond the place where the ground comes
//! down to the middle of the pipe. Where the ground does not come down before the next span it ends at the span's edge.
//!
//! **Its line** is straight from mouth to mouth where that is short, else it follows the water in straight legs. Where such a
//! row does not fit under what is built, or its upper end would have to go so low for it that it lies in the ground, the legs
//! follow the water more closely, and then its bed too. A row in a very long culvert is laid near its mouths only: nobody
//! sees the rest. What gets no row then is told ([`Rows::left`]).
//!
//! Spans that touch at a node are one way of the water; each arm that joins there has its own row up to the node. Where the
//! ground stays over the water from one span to the next, or to a node near the span, the row goes on through it.

use std::collections::{BTreeMap, BTreeSet};

use crate::bridgekind::COVER_M;
use crate::catalog::Pipe;
use crate::corridor::Pt;
use crate::culvert::{PIPE_PRESET, PlacedPipe, yaw_for};
use crate::objects::{ObjectId, PlacedObject};
use crate::rail::point_along;
use crate::water::crossings::{
    CROSSING_REACH_MAX_M, CrossingKind, Part, Passage, SpanKind, Spans, WaterCrossing,
};
use crate::water::levels::{Levels, arriving_at};
use crate::water::network::{FlowNetwork, NodeRef, Reach};
use crate::water::passages::{PIPE_MIN_M, ROOM_TOL_M};
use crate::water::stands::Built;

/// How much of a pipe shows outside the ground at a mouth, in metres.
pub const SHOWN_M: f64 = 0.5;

/// How far outside the span the ground is followed down to the bed, in metres: a road beside the water can keep it closed
/// for longer than its crossing.
const SEEK_M: f64 = CROSSING_REACH_MAX_M;

/// The step the ground and the road are read in, in metres.
const STEP_M: f64 = 0.25;

/// How near to the end of a reach a span ends that goes on in the next reach, in metres.
const AT_NODE_M: f64 = 0.3;

/// A row up to this long is one straight line from mouth to mouth, in metres.
const STRAIGHT_M: f64 = 24.0;

/// How far a leg of a longer row may lie beside the water's line, in metres.
const ASIDE_M: f64 = 1.0;

/// How much room under a road a leg may lack before the row gets a corner there, in metres.
const SAG_TOL_M: f64 = 0.02;

/// A row longer than this is laid near its mouths only, in metres, and how far in from each.
const LONG_M: f64 = 80.0;
const NEAR_MOUTH_M: f64 = 20.0;

/// A row of pipes end to end.
#[derive(Debug, Clone, PartialEq)]
pub struct PipeRow {
    /// The pipes, down the water.
    pub pipes: Vec<PlacedPipe>,
    /// The parts of the reaches the row goes through.
    pub taken: Vec<Part>,
    /// The roads and tracks it leads the water under, by the line of their crossings. The pipes are named after the first.
    pub serves: Vec<String>,
}

/// Why the water gets no pipes at a crossing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unlaid {
    /// The smallest pipe does not fit under what is built: how much height is missing, in metres.
    Room(f64),
    /// A pipe that fits under the road would end in the ground.
    Buried,
    /// The water has no bed there that a pipe could lie on.
    NoBed,
}

/// A crossing whose water gets no pipes.
#[derive(Debug, Clone, PartialEq)]
pub struct Left {
    /// The crossing.
    pub crossing: WaterCrossing,
    /// The reach that ends in the ground there: that of the crossing, or an arm that joins it under the road.
    pub reach: String,
    /// What is in the way.
    pub why: Unlaid,
}

/// What [`pipe_rows`] makes of the crossings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rows {
    /// The rows of pipes.
    pub rows: Vec<PipeRow>,
    /// The crossings whose water goes on neither in the open nor through a pipe.
    pub left: Vec<Left>,
}

/// A span by the place of its reach in the network and its place in the list of the reach.
type SpanAt = (usize, usize);

/// The left-out spans of a network, and how the water goes on from one to the next.
struct Ways<'a> {
    net: &'a FlowNetwork,
    levels: &'a Levels,
    spans: Vec<Vec<(f64, f64)>>,
    lengths: Vec<f64>,
    places: BTreeMap<&'a str, usize>,
    arriving: Vec<Vec<usize>>,
}

/// A place along a way: the reach and the metres along it.
type Along = (usize, f64);

impl<'a> Ways<'a> {
    fn of(
        net: &'a FlowNetwork,
        levels: &'a Levels,
        spans: &Spans,
        ground: &dyn Fn(Pt) -> f64,
    ) -> Ways<'a> {
        let lengths: Vec<f64> = net.reaches.iter().map(Reach::length_m).collect();
        let mut ways = Ways {
            net,
            levels,
            spans: net
                .reaches
                .iter()
                .zip(&lengths)
                .map(|(reach, length)| {
                    spans
                        .get(&reach.id)
                        .map_or(&[][..], Vec::as_slice)
                        .iter()
                        .filter(|span| span.kind == SpanKind::LeftOut)
                        .map(|span| (span.from_m.max(0.0), span.to_m.min(*length)))
                        .filter(|(from, to)| from <= to)
                        .collect()
                })
                .collect(),
            lengths,
            places: net
                .reaches
                .iter()
                .enumerate()
                .map(|(index, reach)| (reach.id.as_str(), index))
                .collect(),
            arriving: arriving_at(net),
        };
        for reach in 0..ways.spans.len() {
            ways.join_closed(reach, ground);
        }
        ways.go_over_nodes(ground);
        ways
    }

    /// Whether the ground stays over the middle of the smallest pipe from `from` to `to` metres along the reach `reach`.
    fn is_closed(&self, reach: usize, from: f64, to: f64, ground: &dyn Fn(Pt) -> f64) -> bool {
        shares((to - from).max(1e-6)).all(|share| {
            let place = (reach, from + (to - from) * share);
            self.opens(place, ground) == Some(false)
        })
    }

    /// Whether the ground at a place lies as low as the middle of the smallest pipe on the bed.
    fn opens(&self, place: Along, ground: &dyn Fn(Pt) -> f64) -> Option<bool> {
        Some(ground(self.point(place)?) <= self.bed(place)? + PIPE_MIN_M / 2.0)
    }

    /// Makes one of the spans of `reach` between which the water sees no daylight.
    fn join_closed(&mut self, reach: usize, ground: &dyn Fn(Pt) -> f64) {
        let Some(spans) = self.spans.get(reach).filter(|spans| spans.len() > 1) else {
            return;
        };
        let mut out: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
        for &(from, to) in spans {
            match out.last_mut() {
                Some(last)
                    if from <= last.1
                        || (from - last.1 <= 2.0 * SEEK_M
                            && self.is_closed(reach, last.1, from, ground)) =>
                {
                    last.1 = last.1.max(to);
                }
                _ => out.push((from, to)),
            }
        }
        if let Some(spans) = self.spans.get_mut(reach) {
            *spans = out;
        }
    }

    /// Takes the spans that end in the ground near a node up to it, and the reaches the water comes from or goes on into
    /// from its other side, no further than [`SEEK_M`] from a span in all.
    fn go_over_nodes(&mut self, ground: &dyn Fn(Pt) -> f64) {
        // each end of a span that may go on: the span, whether down the water, and the metres left
        let mut open: Vec<(SpanAt, bool, f64)> = self
            .spans
            .iter()
            .enumerate()
            .flat_map(|(reach, spans)| (0..spans.len()).map(move |n| (reach, n)))
            .flat_map(|at| [(at, true, SEEK_M), (at, false, SEEK_M)])
            .collect();
        while let Some((at, down, left)) = open.pop() {
            let Some((from, to)) = self.span(at) else {
                continue;
            };
            let length = self.length(at.0);
            let (edge, end) = if down { (to, length) } else { (from, 0.0) };
            let way = (end - edge).abs();
            // the span of the reach that is next to its end
            let last = self
                .spans
                .get(at.0)
                .map_or(0, |s| s.len().saturating_sub(1));
            if at.1 != if down { last } else { 0 }
                || way > left
                || !self.is_closed(at.0, edge.min(end), edge.max(end), ground)
            {
                continue;
            }
            if let Some(span) = self.spans.get_mut(at.0).and_then(|s| s.get_mut(at.1)) {
                if down {
                    span.1 = length;
                } else {
                    span.0 = 0.0;
                }
            }
            let down_to = match self
                .net
                .reaches
                .get(at.0)
                .and_then(|r| r.downstream.as_ref())
            {
                Some(NodeRef::Reach(id, share)) if down && *share <= 0.0 => {
                    self.places.get(id.as_str()).copied()
                }
                _ => None,
            };
            let others: Vec<(usize, f64, bool)> = if down {
                down_to.into_iter().map(|next| (next, 0.0, true)).collect()
            } else {
                let arms = self.arriving.get(at.0).cloned().unwrap_or_default();
                arms.into_iter()
                    .map(|up| (up, self.length(up), false))
                    .collect()
            };
            for (reach, place, down) in others {
                if self.holding(reach, place).is_some() {
                    continue;
                }
                let Some(spans) = self.spans.get_mut(reach) else {
                    continue;
                };
                // the one before the others, or behind them: the places of the others move up by one
                let n = if down { 0 } else { spans.len() };
                spans.insert(n, (place, place));
                for (other, _, _) in &mut open {
                    if other.0 == reach && other.1 >= n {
                        other.1 += 1;
                    }
                }
                open.push(((reach, n), down, left - way));
            }
        }
    }

    fn span(&self, at: SpanAt) -> Option<(f64, f64)> {
        self.spans.get(at.0)?.get(at.1).copied()
    }

    fn length(&self, reach: usize) -> f64 {
        self.lengths.get(reach).copied().unwrap_or(0.0)
    }

    /// The span of `reach` that holds the place `along`.
    fn holding(&self, reach: usize, along: f64) -> Option<SpanAt> {
        let index = self
            .spans
            .get(reach)?
            .iter()
            .position(|&(from, to)| along >= from - AT_NODE_M && along <= to + AT_NODE_M)?;
        Some((reach, index))
    }

    /// The span the water of the span `at` goes on into at the end of its reach.
    fn next(&self, at: SpanAt) -> Option<SpanAt> {
        let (_, to) = self.span(at)?;
        if to < self.length(at.0) - AT_NODE_M {
            return None;
        }
        let Some(NodeRef::Reach(id, _)) = &self.net.reaches.get(at.0)?.downstream else {
            return None;
        };
        self.holding(*self.places.get(id.as_str())?, 0.0)
    }

    /// The spans whose water arrives in the span `at` at the start of its reach, the largest water first, then the longest.
    fn before(&self, at: SpanAt) -> Vec<SpanAt> {
        if self.span(at).is_none_or(|(from, _)| from > AT_NODE_M) {
            return Vec::new();
        }
        let mut arms: Vec<usize> = self.arriving.get(at.0).cloned().unwrap_or_default();
        arms.sort_by(|&a, &b| {
            let class = |index: usize| self.net.reaches.get(index).map(|r| r.class);
            class(a)
                .cmp(&class(b))
                .then_with(|| self.length(b).total_cmp(&self.length(a)))
                .then_with(|| a.cmp(&b))
        });
        arms.into_iter()
            .filter_map(|up| self.holding(up, self.length(up)))
            .collect()
    }

    /// How high the bed of the water lies at a place.
    fn bed(&self, (reach, along): Along) -> Option<f64> {
        let reach = self.net.reaches.get(reach)?;
        Some(self.levels.bank_top(&reach.id, along)? - reach.channel.depth_m)
    }

    fn point(&self, (reach, along): Along) -> Option<Pt> {
        Some(point_along(&self.net.reaches.get(reach)?.points, along))
    }

    /// How far outside the span `at` its mouth may be looked for: [`SEEK_M`], the end of the reach, or half the way to the next
    /// span.
    fn room(&self, at: SpanAt, down: bool) -> f64 {
        let Some((from, to)) = self.span(at) else {
            return 0.0;
        };
        let spans = self.spans.get(at.0).map_or(&[][..], Vec::as_slice);
        let (end, other) = if down {
            let next = spans.iter().map(|s| s.0).filter(|&s| s > to);
            (
                self.length(at.0) - to,
                next.fold(f64::INFINITY, f64::min) - to,
            )
        } else {
            let last = spans.iter().map(|s| s.1).filter(|&s| s < from);
            (from, from - last.fold(f64::NEG_INFINITY, f64::max))
        };
        SEEK_M.min(end).min(other / 2.0).max(0.0)
    }
}

/// One way of the water through the ground: the spans down it, and whether it ends where another way goes on.
struct Through {
    spans: Vec<SpanAt>,
    joins: bool,
}

/// The ways through the span `at`: the one of the largest water that comes down there, and one for each arm that joins it,
/// whichever of them `at` is a part of.
fn ways_through(ways: &Ways<'_>, at: SpanAt, done: &mut BTreeSet<SpanAt>) -> Vec<Through> {
    // down to the end, and from there up the largest water
    let mut last = at;
    let mut met = BTreeSet::from([at]);
    while let Some(next) = ways
        .next(last)
        .filter(|next| !done.contains(next) && met.insert(*next))
    {
        last = next;
    }
    let mut main = vec![last];
    done.insert(last);
    let mut first = last;
    while let Some(up) = ways.before(first).into_iter().find(|up| !done.contains(up)) {
        done.insert(up);
        main.insert(0, up);
        first = up;
    }
    // each other arm waits for a way of its own
    let arms: Vec<SpanAt> = main.iter().flat_map(|&span| ways.before(span)).collect();
    let mut out = vec![Through {
        spans: main,
        joins: ways.next(last).is_some(),
    }];
    for arm in arms {
        if !done.contains(&arm) {
            out.extend(ways_through(ways, arm, done));
        }
    }
    // a fork can lead away from the span the way was looked for from
    if !done.contains(&at) {
        out.extend(ways_through(ways, at, done));
    }
    out
}

/// A corner of a row: where it is, and how high the lowest line of the pipe lies there.
type Corner = (Pt, f64);

fn apart(a: Pt, b: Pt) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// The place on a leg at the share `t` of it.
fn between(a: Corner, b: Corner, t: f64) -> Corner {
    (
        (a.0.0 + (b.0.0 - a.0.0) * t, a.0.1 + (b.0.1 - a.0.1) * t),
        a.1 + (b.1 - a.1) * t,
    )
}

/// The shares of a leg of `length` metres at which the road over it is read.
fn shares(length: f64) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(0.0), |at| Some(at + STEP_M))
        .take_while(move |at| *at < length)
        .map(move |at| at / length)
        .chain([1.0])
}

/// The mouth of a row outside the span `at`: where the ground has come down to the middle of the smallest pipe, and
/// [`SHOWN_M`] more, or the edge of the span; and whether it opens there. A road beside the crossing that leaves no room for
/// the pipe ends it before.
fn mouth(
    ways: &Ways<'_>,
    at: SpanAt,
    down: bool,
    built: &Built,
    ground: &dyn Fn(Pt) -> f64,
) -> Option<(Along, bool)> {
    let (from, to) = ways.span(at)?;
    let (edge, way) = if down { (to, 1.0) } else { (from, -1.0) };
    let room = ways.room(at, down);
    let mut out = 0.0;
    while out <= room {
        let place = (at.0, edge + way * out);
        if ways.opens(place, ground)? {
            return Some(((at.0, edge + way * (out + SHOWN_M).min(room)), true));
        }
        let over = built.over(ways.point(place)?);
        if over.is_some_and(|road| {
            road - COVER_M - PIPE_MIN_M < ways.bed(place).unwrap_or(road) - ROOM_TOL_M
        }) {
            return Some(((at.0, edge + way * (out - 2.0 * STEP_M).max(0.0)), false));
        }
        out += STEP_M;
    }
    Some(((at.0, edge), false))
}

/// The line of a row.
struct Line {
    /// The places along it from the upper mouth to the lower one, a step apart, each with the bed there. At a mouth it is the
    /// ground where that was dug lower. The lowest bed so far counts, so that no place lies higher than one before it.
    places: Vec<Corner>,
    /// How low the row may begin for its upper mouth to show, in metres, where it has one.
    shows_from: Option<f64>,
}

/// The line of the row through a way, where its water has a bed.
fn line_of(
    ways: &Ways<'_>,
    through: &Through,
    built: &Built,
    ground: &dyn Fn(Pt) -> f64,
) -> Option<Line> {
    let (&first, &last) = (through.spans.first()?, through.spans.last()?);
    let (upper, opens) = mouth(ways, first, false, built, ground)?;
    let lower = if through.joins {
        (last.0, ways.span(last)?.1)
    } else {
        mouth(ways, last, true, built, ground)?.0
    };
    let dug = |place: Along| Some(ways.bed(place)?.min(ground(ways.point(place)?)));
    let (lowest, highest) = (ways.bed(lower)?, dug(upper)?);
    let lowest = if through.joins {
        lowest
    } else {
        dug(lower).unwrap_or(lowest)
    };
    let mut out: Vec<Corner> = Vec::new();
    for (index, &at) in through.spans.iter().enumerate() {
        let Some((mut from, mut to)) = ways.span(at) else {
            continue;
        };
        if index == 0 {
            from = upper.1;
        }
        if index + 1 == through.spans.len() {
            to = lower.1;
        }
        for share in shares((to - from).max(1e-6)) {
            let place = (at.0, from + (to - from) * share);
            if let (Some(p), Some(bed)) = (ways.point(place), ways.bed(place))
                && p.0.is_finite()
                && p.1.is_finite()
                && bed.is_finite()
            {
                let before = out.last().map_or(highest, |last| last.1);
                out.push((p, bed.min(before).max(lowest)));
            }
        }
    }
    out.last_mut()?.1 = lowest;
    let over = ground(ways.point(upper)?);
    Some(Line {
        places: out,
        shows_from: opens.then_some(over - PIPE_MIN_M / 2.0 - ROOM_TOL_M),
    })
}

/// The corners of the legs that stay within [`ASIDE_M`] beside the places of `line` (Douglas and Peucker's way).
fn corners(line: &[Corner]) -> Vec<Corner> {
    let mut kept: BTreeSet<usize> = BTreeSet::from([0, line.len().saturating_sub(1)]);
    let mut open = vec![(0, line.len().saturating_sub(1))];
    while let Some((from, to)) = open.pop() {
        let (Some(&a), Some(&b)) = (line.get(from), line.get(to)) else {
            continue;
        };
        let worst = line
            .iter()
            .enumerate()
            .take(to)
            .skip(from + 1)
            .map(|(index, place)| {
                let foot = crate::railgraph::nearest_on_segment(a.0, b.0, place.0).0;
                (apart(foot, place.0), index)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, index)) = worst.filter(|(beside, _)| *beside > ASIDE_M) {
            kept.insert(index);
            open.extend([(from, index), (index, to)]);
        }
    }
    kept.into_iter()
        .filter_map(|index| line.get(index).copied())
        .collect()
}

/// The ways the row along `line` may be laid, each as runs of straight legs: straight, where it is short, and along the water.
fn layouts(line: &[Corner]) -> Vec<Vec<Vec<Corner>>> {
    let length: f64 = line
        .windows(2)
        .map(|pair| match pair {
            &[a, b] => apart(a.0, b.0),
            _ => 0.0,
        })
        .sum();
    let straight = match (line.first(), line.last()) {
        (Some(&first), Some(&last)) if length <= STRAIGHT_M => Some(vec![vec![first, last]]),
        _ => None,
    };
    straight.into_iter().chain([legs(line, length)]).collect()
}

/// The runs of straight legs along `line`, which is `length` metres long.
fn legs(line: &[Corner], length: f64) -> Vec<Vec<Corner>> {
    if length <= LONG_M {
        return vec![corners(line)];
    }
    let mut met = 0.0;
    let (mut head, mut tail) = (line.iter().take(1).copied().collect::<Vec<_>>(), Vec::new());
    for pair in line.windows(2) {
        let &[a, b] = pair else { continue };
        met += apart(a.0, b.0);
        if met <= NEAR_MOUTH_M {
            head.push(b);
        } else if met >= length - NEAR_MOUTH_M {
            tail.push(b);
        }
    }
    vec![corners(&head), corners(&tail)]
}

/// The run through the corners of `run` from the height of its first to that of its last that sags under the roads like a
/// string: it gets a corner where the smallest pipe has no room under one, and is straight between those.
fn sagging(run: &[Corner], built: &Built) -> Vec<Corner> {
    let (Some(&(_, begin)), Some(&(_, end))) = (run.first(), run.last()) else {
        return Vec::new();
    };
    // the places along it: how far, where, and how high a pipe may lie there
    let mut places: Vec<(f64, Pt, f64)> = Vec::new();
    let (mut met, mut turns) = (0.0, Vec::new());
    for pair in run.windows(2) {
        let &[a, b] = pair else { continue };
        let length = apart(a.0, b.0);
        turns.push(places.len());
        places.extend(shares(length).map(|t| {
            let p = between(a, b, t).0;
            let highest = built
                .over(p)
                .map_or(f64::INFINITY, |road| (road - COVER_M - PIPE_MIN_M).max(end));
            (met + t * length, p, highest)
        }));
        met += length;
    }
    let last = places.len().saturating_sub(1);
    let begin = places.first().map_or(begin, |first| begin.min(first.2));
    let on = |(from, high): (f64, f64), (to, low): (f64, f64), at: f64| {
        high + (low - high) * (at - from) / (to - from).max(1e-9)
    };
    let mut kept: BTreeMap<usize, f64> = BTreeMap::from([(0, begin), (last, end)]);
    let mut open = vec![(0, last)];
    while let Some((from, to)) = open.pop() {
        let corner = |index: usize| Some((places.get(index)?.0, *kept.get(&index)?));
        let (Some(a), Some(b)) = (corner(from), corner(to)) else {
            continue;
        };
        let worst = (from + 1..to)
            .filter_map(|index| {
                let &(at, _, highest) = places.get(index)?;
                Some((on(a, b, at) - highest, index, highest))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, index, highest)) = worst.filter(|worst| worst.0 > SAG_TOL_M) {
            kept.insert(index, highest);
            open.extend([(from, index), (index, to)]);
        }
    }
    // the turns of the way lie on the string
    for turn in turns {
        let at = places.get(turn).map_or(0.0, |place| place.0);
        let corner = |(&index, &height): (&usize, &f64)| Some((places.get(index)?.0, height));
        if let (Some(a), Some(b)) = (
            kept.range(..=turn).next_back().and_then(corner),
            kept.range(turn + 1..).next().and_then(corner),
        ) {
            kept.insert(turn, on(a, b, at));
        }
    }
    kept.into_iter()
        .filter_map(|(index, height)| Some((places.get(index)?.1, height)))
        .collect()
}

/// Takes the corners of `run` down where the road over a leg leaves no room for the smallest pipe on it, and never under the
/// corner after them.
fn lowered(mut run: Vec<Corner>, built: &Built) -> Vec<Corner> {
    for index in (1..run.len()).rev() {
        let (Some(&a), Some(&b)) = (run.get(index - 1), run.get(index)) else {
            continue;
        };
        let highest = shares(apart(a.0, b.0))
            .filter(|t| *t < 1.0 - 1e-6)
            .filter_map(|t| {
                let room = built.over(between(a, b, t).0)? - COVER_M - PIPE_MIN_M;
                Some((room - b.1 * t) / (1.0 - t))
            })
            .fold(a.1, f64::min);
        if let Some(corner) = run.get_mut(index - 1) {
            corner.1 = highest.max(b.1);
        }
    }
    run
}

/// How wide a pipe fits under all of what is built over `run`, in metres, `widest` at most.
fn room_over(run: &[Corner], built: &Built, widest: f64) -> f64 {
    run.windows(2)
        .filter_map(|pair| match pair {
            &[a, b] => Some((a, b)),
            _ => None,
        })
        .flat_map(|(a, b)| {
            let length = apart(a.0, b.0);
            let lean = ((a.1 - b.1) / length.max(1e-6)).atan().cos();
            shares(length).filter_map(move |t| {
                let (p, bottom) = between(a, b, t);
                Some((built.over(p)? - COVER_M - bottom) * lean)
            })
        })
        .fold(widest, f64::min)
}

/// The first way to lay the row along `line` that the smallest pipe fits in under what is built and whose upper mouth shows,
/// with how wide a pipe fits, `widest` at most. Each of the [`layouts`] is tried with its upper end taken down for the roads
/// first, and then [`sagging`] under them.
fn fitted(line: &Line, built: &Built, widest: f64) -> Result<(Vec<Vec<Corner>>, f64), Unlaid> {
    let begins = line.places.first().map_or(f64::NAN, |place| place.1);
    let layouts = layouts(&line.places);
    let straight = layouts.iter().map(|runs| {
        let runs = runs.iter().cloned();
        runs.map(|run| lowered(run, built)).collect()
    });
    let sagging = layouts
        .iter()
        .map(|runs| runs.iter().map(|run| sagging(run, built)).collect());
    let (mut room, mut buried) = (f64::NEG_INFINITY, false);
    for runs in straight.chain(sagging) {
        let runs: Vec<Vec<Corner>> = runs;
        let width = runs
            .iter()
            .map(|run| room_over(run, built, widest))
            .fold(widest, f64::min);
        if width < PIPE_MIN_M - ROOM_TOL_M {
            room = room.max(width);
            continue;
        }
        let now = runs.first().and_then(|run| run.first());
        let under = now.filter(|now| now.1 < begins - ROOM_TOL_M);
        if under.is_some_and(|now| line.shows_from.is_some_and(|from| now.1 < from)) {
            buried = true;
            continue;
        }
        return Ok((runs, width.max(PIPE_MIN_M)));
    }
    Err(if buried {
        Unlaid::Buried
    } else {
        Unlaid::Room(PIPE_MIN_M - room)
    })
}

/// A pipe of a leg: the place of its middle, the height of its origin, its turns and its scale.
struct LegPipe {
    at: Pt,
    height: f64,
    yaw: f64,
    pitch: f64,
    roll: f64,
    scale: f64,
}

/// The pipes of one straight leg from `a` to `b`, `width` metres wide at most and [`PIPE_MIN_M`] at least, which meet end to
/// end and cover it.
fn leg_pipes(a: Corner, b: Corner, width: f64, pipe: &Pipe) -> Vec<LegPipe> {
    let plan = apart(a.0, b.0);
    if plan < 1e-6 {
        return Vec::new();
    }
    let whole = plan.hypot(a.1 - b.1);
    let each = pipe.length / pipe.diameter;
    let mut count = 1_u32;
    while f64::from(count) * each * width < whole - 1e-6 {
        count += 1;
    }
    // a little narrower, so that the row is as long as the leg; the smallest pipe stands out at both ends instead
    let width = (whole / (f64::from(count) * each))
        .max(PIPE_MIN_M)
        .min(width);
    let scale = width / pipe.diameter;
    let length = pipe.length * scale;
    let lean = ((b.1 - a.1) / plan).atan();
    let heading = ((b.0.0 - a.0.0) / plan, (b.0.1 - a.0.1) / plan);
    let over = (f64::from(count) * length - whole) / 2.0;
    (0..count)
        .map(|n| {
            let middle = (f64::from(n) + 0.5) * length - over;
            let (at, bottom) = between(a, b, middle / whole);
            // the right side of a model that lies along its x axis points down the water
            let (pitch, roll) = if pipe.axis_x {
                (0.0, -lean)
            } else {
                (lean, 0.0)
            };
            LegPipe {
                at,
                height: bottom - pipe.bottom * scale / lean.cos(),
                yaw: yaw_for(pipe, heading),
                pitch,
                roll,
                scale,
            }
        })
        .collect()
}

/// The pipes along `runs`, `width` metres wide at most, named after the line `named` from its number `slot` on.
fn pipes_along(
    runs: &[Vec<Corner>],
    width: f64,
    pipe: &Pipe,
    (named, slot): (&str, &mut u32),
) -> Vec<PlacedPipe> {
    runs.iter()
        .flat_map(|run| run.windows(2))
        .filter_map(|pair| match pair {
            &[a, b] => Some(leg_pipes(a, b, width, pipe)),
            _ => None,
        })
        .flatten()
        .map(|laid| {
            let id = ObjectId {
                feature: named.to_string(),
                preset: PIPE_PRESET.to_string(),
                slot: *slot,
            };
            *slot = slot.saturating_add(1);
            PlacedPipe {
                object: PlacedObject {
                    id: Some(id),
                    model: pipe.model.clone(),
                    x: laid.at.0,
                    y: laid.at.1,
                    yaw: laid.yaw,
                    scale: laid.scale,
                },
                height: laid.height,
                pitch: laid.pitch,
                roll: laid.roll,
            }
        })
        .collect()
}

/// The rows of pipes under the roads and tracks of `passages`, whose water the `spans` leave out: one for each way of the
/// water, in the order of the passages. `built` is where the roads, tracks and lots stand, `ground` the finished terrain and
/// `seen` whether water is seen at a place: where it is under the road itself the water goes through in the open, and no
/// pipe is laid (a bridge among them is there because its water is closed). Every other crossing that gets no row is among
/// [`Rows::left`], with what is in the way.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the water, what is built over it and the model that is laid"
)]
pub fn pipe_rows(
    net: &FlowNetwork,
    levels: &Levels,
    passages: &[Passage],
    spans: &Spans,
    pipe: &Pipe,
    built: &Built,
    ground: &dyn Fn(Pt) -> f64,
    seen: &dyn Fn(Pt) -> bool,
) -> Rows {
    let _span = tracing::debug_span!("fn.water.pipe_rows").entered();
    let sound = |v: f64| v.is_finite() && v > 0.0;
    if !(sound(pipe.length) && sound(pipe.diameter) && pipe.bottom.is_finite()) {
        return Rows::default();
    }
    let ways = Ways::of(net, levels, spans, ground);
    // the crossings whose water is shut, by the span that holds them
    let mut shut: Vec<(SpanAt, &WaterCrossing)> = Vec::new();
    for passage in passages {
        let crossing = &passage.crossing;
        let at = ways
            .places
            .get(crossing.reach.as_str())
            .and_then(|&reach| ways.holding(reach, crossing.along_m));
        let open = crossing.kind == CrossingKind::Culvert && seen(crossing.at);
        if let Some(at) = at.filter(|_| !open) {
            shut.push((at, crossing));
        }
    }
    let name = |reach: usize| net.reaches.get(reach).map_or("", |reach| &reach.id);
    let mut done: BTreeSet<SpanAt> = BTreeSet::new();
    let mut slots: BTreeMap<&str, u32> = BTreeMap::new();
    let mut out = Rows::default();
    for &(at, crossing) in &shut {
        if done.contains(&at) {
            continue;
        }
        for through in ways_through(&ways, at, &mut done) {
            let mut over: Vec<&WaterCrossing> = shut
                .iter()
                .filter(|(at, _)| through.spans.contains(at))
                .map(|&(_, crossing)| crossing)
                .collect();
            if over.is_empty() {
                // an arm that joins the water under the road
                over.push(crossing);
            }
            let named = over.first().map_or("", |first| &first.line);
            let laid = line_of(&ways, &through, built, ground)
                .ok_or(Unlaid::NoBed)
                .and_then(|line| fitted(&line, built, pipe.diameter))
                .and_then(|(runs, width)| {
                    let slot = slots.entry(named).or_insert(0);
                    let pipes = pipes_along(&runs, width, pipe, (named, slot));
                    (!pipes.is_empty()).then_some(pipes).ok_or(Unlaid::NoBed)
                });
            match laid {
                Ok(pipes) => out.rows.push(PipeRow {
                    pipes,
                    taken: through
                        .spans
                        .iter()
                        .filter_map(|&at| {
                            let (from_m, to_m) = ways.span(at)?;
                            Some(Part {
                                reach: name(at.0).to_string(),
                                from_m,
                                to_m,
                            })
                        })
                        .collect(),
                    serves: over.iter().map(|crossing| crossing.line.clone()).collect(),
                }),
                Err(why) => out.left.extend(over.into_iter().map(|crossing| {
                    Left {
                        crossing: crossing.clone(),
                        reach: through
                            .spans
                            .first()
                            .map_or_else(String::new, |first| name(first.0).to_string()),
                        why,
                    }
                })),
            }
        }
    }
    out
}
