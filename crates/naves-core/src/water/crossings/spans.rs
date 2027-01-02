// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the culverts and the fords take of the reaches (water plan Task 7).

use super::fords::ford_zone;
use super::{
    BTreeMap, BTreeSet, CROSSING_REACH_MAX_M, CULVERT_CLEAR_M, CrossLine, CrossingKind, Feature,
    FlowNetwork, FordZone, LeftOut, NO_NODE, Part, Passage, Pt, RAIL_BED_DOUBLE_M,
    RAIL_BED_SINGLE_M, Rails, Reach, ReachSpan, RoadGraph, SpanKind, Stretch, TRACKBED_PATH_M,
    WALK_STEP_M, WaterCrossing, cross_lines, segment_at,
};

/// A reach's line with the metres along it of each of its points.
pub(super) struct Walk {
    points: Vec<Pt>,
    along: Vec<f64>,
}

impl Walk {
    pub(super) fn of(reach: &Reach) -> Walk {
        let mut along = Vec::with_capacity(reach.points.len());
        let mut met = 0.0;
        let mut before: Option<Pt> = None;
        for &p in &reach.points {
            if let Some(a) = before {
                let step = (p.0 - a.0).hypot(p.1 - a.1);
                met += if step.is_finite() { step } else { 0.0 };
            }
            along.push(met);
            before = Some(p);
        }
        Walk {
            points: reach.points.clone(),
            along,
        }
    }

    fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or(0.0)
    }

    pub(super) fn at(&self, s: f64) -> Option<Pt> {
        let after = self.along.partition_point(|&a| a <= s);
        let index = after.saturating_sub(1);
        let &a = self.points.get(index)?;
        let (Some(&b), Some(&from), Some(&to)) = (
            self.points.get(index + 1),
            self.along.get(index),
            self.along.get(index + 1),
        ) else {
            return Some(a);
        };
        if to <= from {
            return Some(a);
        }
        let t = ((s - from) / (to - from)).clamp(0.0, 1.0);
        Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
    }
}

/// The reaches that end at each node, with the end (0 the start, 1 the end).
type Joins = BTreeMap<i64, Vec<(usize, usize)>>;

/// The walk reaches its limits exactly where a crossing is square: a difference under this is none, so that the last
/// bits of the maths library do not decide where a span ends.
const TIE_M: f64 = 1e-6;

/// The walk along the water from a crossing: every interval of a reach within `limit` of the line `near`.
struct Span<'a> {
    walks: &'a [Walk],
    net: &'a FlowNetwork,
    joins: &'a Joins,
    near: &'a [(Pt, Pt)],
    limit: f64,
    found: Vec<(usize, f64, f64)>,
    capped: bool,
    seen: BTreeSet<(usize, usize)>,
}

impl Span<'_> {
    fn within(&self, p: Pt) -> bool {
        self.near
            .iter()
            .any(|&(a, b)| segment_at(p, a, b).0 <= self.limit + TIE_M)
    }

    /// Walks from `start` metres of the reach `index` in direction `dir` (1 or -1), with `budget` metres left.
    fn walk(&mut self, index: usize, start: f64, dir: f64, budget: f64) {
        let Some(walk) = self.walks.get(index) else {
            return;
        };
        let length = walk.length();
        let mut s = start;
        let mut left = budget;
        let end = loop {
            let next = (s + dir * WALK_STEP_M).clamp(0.0, length);
            let step = (next - s).abs();
            if step < 1e-9 {
                break true;
            }
            if step > left + TIE_M {
                self.capped = true;
                break false;
            }
            if !walk.at(next).is_some_and(|p| self.within(p)) {
                break false;
            }
            left -= step;
            s = next;
        };
        self.found.push((index, start.min(s), start.max(s)));
        if !end {
            return;
        }
        // the water goes on in the reaches that join at this end
        let which = usize::from(dir > 0.0);
        let node = self
            .net
            .reaches
            .get(index)
            .and_then(|r| r.nodes.get(which).copied())
            .unwrap_or(NO_NODE);
        if node == NO_NODE {
            return;
        }
        let joined = self.joins.get(&node).cloned().unwrap_or_default();
        for (other, at_end) in joined {
            if other == index || !self.seen.insert((other, at_end)) {
                continue;
            }
            let other_length = self.walks.get(other).map_or(0.0, Walk::length);
            let (from, way) = if at_end == 0 {
                (0.0, 1.0)
            } else {
                (other_length, -1.0)
            };
            self.walk(other, from, way, left);
        }
    }
}

/// Two crossings with less open water than this between them share one culvert, in metres.
const OPEN_MIN_M: f64 = 6.0;

/// The cosine of the most a road may turn at a node and still go straight on (60 degrees).
const THROUGH_COS: f64 = 0.5;

/// The half width of what the line of a crossing takes: half the road, or half the rail bed.
fn half_width(line: &CrossLine<'_>, tracks: &dyn Fn(&Stretch) -> u8) -> f64 {
    if !line.rail {
        line.stretch.family.width_m() / 2.0
    } else if line.trackbed {
        TRACKBED_PATH_M / 2.0
    } else if tracks(line.stretch) >= 2 {
        RAIL_BED_DOUBLE_M / 2.0
    } else {
        RAIL_BED_SINGLE_M / 2.0
    }
}

/// The lines and the water [`leave_out`] reads: what [`classify`](super::classify) read, and the measures of the build.
pub struct Crossed<'a> {
    /// The roads [`classify`](super::classify) read.
    pub graph: &'a RoadGraph,
    /// The railways [`classify`](super::classify) read.
    pub rails: &'a Rails,
    /// The water.
    pub net: &'a FlowNetwork,
    /// The map's roads, rails and water.
    pub features: &'a [Feature],
    /// How many tracks a rail stretch has.
    pub tracks: &'a dyn Fn(&Stretch) -> u8,
    /// The size of a cell of the terrain, in metres.
    pub cell_m: f64,
}

/// The spans the culverts and the fords of `crossings` take of the reaches (water plan Task 7, ruling 4).
///
/// At a culvert it is the part of the water's line around the crossing that lies within half the road's width (half
/// the rail bed's) plus [`CULVERT_CLEAR_M`] of the line of the road or rail, going on into the reaches that join,
/// and no further than [`CROSSING_REACH_MAX_M`] to each side. A ford takes the part within half the road's width
/// plus a cell of the terrain, which is what the road's footprint reads. The `tunnel=culvert` runs of the reaches
/// are left out whether or not a road crosses them.
///
/// `covered` says that a crossing was bridged later (a dip), so that it takes no span.
#[must_use]
pub fn leave_out(
    crossings: &[WaterCrossing],
    crossed: &Crossed<'_>,
    covered: &dyn Fn(&WaterCrossing) -> bool,
) -> LeftOut {
    let _span = tracing::debug_span!("fn.water.leave_out").entered();
    let index = LineIndex::of(crossed);
    let net = crossed.net;
    let mut out = LeftOut::default();
    // for each culvert crossing, the water under the road itself
    let mut own: Vec<(String, ReachSpan)> = Vec::new();
    for crossing in crossings {
        if !covered(crossing) {
            take(&mut out, &mut own, crossed, &index, crossing);
        }
    }
    for spans in out.spans.values_mut() {
        join_spans(spans, Some(2.0 * CROSSING_REACH_MAX_M), OPEN_MIN_M);
    }
    // a road past the cap of a chain of crossings is not dug through: it keeps the water under itself out
    let beyond: Vec<(String, ReachSpan)> = own
        .into_iter()
        .filter(|(reach, part)| {
            !out.spans.get(reach).is_some_and(|spans| {
                spans.iter().any(|s| {
                    s.kind == part.kind
                        && s.from_m <= part.from_m + TIE_M
                        && s.to_m + TIE_M >= part.to_m
                })
            })
        })
        .collect();
    out.capped += beyond.len();
    for (reach, part) in beyond {
        out.spans.entry(reach).or_default().push(part);
    }
    // the runs OpenStreetMap draws in a culvert, however long
    for reach in &net.reaches {
        let length = reach.length_m();
        for &(from, to) in &reach.culverts {
            out.spans
                .entry(reach.id.clone())
                .or_default()
                .push(ReachSpan::left_out(from * length, to * length));
        }
    }
    for spans in out.spans.values_mut() {
        join_spans(spans, None, 0.01);
    }
    out
}

/// What the walk from a crossing looks up.
struct LineIndex<'a> {
    lines: Vec<CrossLine<'a>>,
    by_id: BTreeMap<(bool, &'a str), usize>,
    at_node: BTreeMap<(bool, i64), Vec<usize>>,
    walks: Vec<Walk>,
    reaches: BTreeMap<&'a str, usize>,
    joins: Joins,
    cell: f64,
}

impl<'a> LineIndex<'a> {
    fn of(crossed: &Crossed<'a>) -> LineIndex<'a> {
        let (net, cell_m) = (crossed.net, crossed.cell_m);
        let lines = cross_lines(crossed.graph, crossed.rails, crossed.features);
        let cell = if cell_m.is_finite() && cell_m > 0.0 {
            cell_m
        } else {
            0.0
        };
        let by_id: BTreeMap<(bool, &str), usize> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| ((l.rail, l.stretch.id.as_str()), i))
            .collect();
        let mut at_node: BTreeMap<(bool, i64), Vec<usize>> = BTreeMap::new();
        for (i, l) in lines.iter().enumerate() {
            for node in [l.stretch.start, l.stretch.end] {
                if node != NO_NODE {
                    at_node.entry((l.rail, node)).or_default().push(i);
                }
            }
        }
        let walks: Vec<Walk> = net.reaches.iter().map(Walk::of).collect();
        let reaches: BTreeMap<&str, usize> = net
            .reaches
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.as_str(), i))
            .collect();
        let mut joins: Joins = BTreeMap::new();
        for (i, reach) in net.reaches.iter().enumerate() {
            for (end, &node) in reach.nodes.iter().enumerate() {
                if node != NO_NODE {
                    joins.entry(node).or_default().push((i, end));
                }
            }
        }
        LineIndex {
            lines,
            by_id,
            at_node,
            walks,
            reaches,
            joins,
            cell,
        }
    }
}

/// The spans (and the ford) of one crossing, added to `out`.
fn take(
    out: &mut LeftOut,
    own: &mut Vec<(String, ReachSpan)>,
    crossed: &Crossed<'_>,
    index: &LineIndex<'_>,
    crossing: &WaterCrossing,
) {
    let LineIndex {
        lines,
        by_id,
        at_node,
        walks,
        reaches,
        joins,
        cell,
    } = index;
    let cell = *cell;
    let kind = match crossing.kind {
        // a bridge that was not built is a causeway, left out like a culvert
        CrossingKind::Culvert | CrossingKind::Bridge { added: true } => SpanKind::LeftOut,
        CrossingKind::Ford => SpanKind::Ford,
        // an OpenStreetMap bridge leaves the water open
        CrossingKind::Bridge { added: false } => return,
    };
    let (Some(&line), Some(&reach_index)) = (
        by_id.get(&(crossing.rail, crossing.line.as_str())),
        reaches.get(crossing.reach.as_str()),
    ) else {
        return;
    };
    let Some(l) = lines.get(line) else {
        return;
    };
    let half = half_width(l, crossed.tracks);
    let limit = half
        + match kind {
            SpanKind::LeftOut => CULVERT_CLEAR_M,
            SpanKind::Ford => cell,
        };
    let clear_m = half + cell;
    // the line of the crossing and, where it lies on or next to an end of the line, the lines that carry the road on
    // from there, as far as the span can reach
    let far = CROSSING_REACH_MAX_M + clear_m + cell;
    let members = crossing_road(lines, at_node, line, crossing.at, clear_m + cell);
    let near: Vec<(Pt, Pt)> = members
        .iter()
        .filter_map(|&i| lines.get(i))
        .flat_map(|m| m.stretch.points.windows(2))
        .filter_map(|pair| match pair {
            &[a, b] => Some((a, b)),
            _ => None,
        })
        .filter(|&(a, b)| segment_at(crossing.at, a, b).0 <= far)
        .collect();
    let walk = |limit: f64| {
        let mut span = Span {
            walks,
            net: crossed.net,
            joins,
            near: &near,
            limit,
            found: Vec::new(),
            capped: false,
            seen: BTreeSet::from([(reach_index, 0), (reach_index, 1)]),
        };
        span.walk(reach_index, crossing.along_m, 1.0, CROSSING_REACH_MAX_M);
        span.walk(reach_index, crossing.along_m, -1.0, CROSSING_REACH_MAX_M);
        span
    };
    let span = walk(limit);
    if kind == SpanKind::LeftOut {
        for (index, from_m, to_m) in walk(half).found {
            let Some(reach) = crossed.net.reaches.get(index) else {
                continue;
            };
            let part = ReachSpan {
                from_m,
                to_m,
                kind,
                line: near.clone(),
                clear_m,
            };
            own.push((reach.id.clone(), part));
        }
    }
    out.capped += usize::from(span.capped);
    let found = span.found;
    if crossing.kind == CrossingKind::Culvert {
        let passage = passage_of(crossing, crossed.net, &found, &near, half);
        out.passages.push(passage);
    }
    for &(index, from_m, to_m) in &found {
        let Some(reach) = crossed.net.reaches.get(index) else {
            continue;
        };
        out.spans
            .entry(reach.id.clone())
            .or_default()
            .push(ReachSpan {
                from_m,
                to_m,
                kind,
                line: near.clone(),
                clear_m,
            });
    }
    if kind == SpanKind::Ford
        && let Some(zone) = ford_zone(crossing, crossed.net, walks, &found, &near, clear_m, cell)
    {
        out.fords.push(zone);
    }
}

/// The way of the water under the line of a culvert `crossing`: the pieces of the reaches `found`, the segments `near` of the
/// line and its half width.
fn passage_of(
    crossing: &WaterCrossing,
    net: &FlowNetwork,
    found: &[(usize, f64, f64)],
    near: &[(Pt, Pt)],
    half_m: f64,
) -> Passage {
    let parts = found
        .iter()
        .filter_map(|&(index, from_m, to_m)| {
            let reach = net.reaches.get(index)?;
            Some((reach.id.clone(), from_m, to_m))
        })
        .collect();
    Passage {
        crossing: crossing.clone(),
        parts: joined_parts(parts),
        line: near.to_vec(),
        half_m,
    }
}

/// The pieces of the reaches `found`, those of one reach that touch made one, in the order they were found.
fn joined_parts(found: Vec<(String, f64, f64)>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for (reach, from_m, to_m) in found {
        let touches = |part: &&mut Part| {
            part.reach == reach && from_m <= part.to_m + TIE_M && to_m + TIE_M >= part.from_m
        };
        if let Some(part) = out.iter_mut().find(touches) {
            part.from_m = part.from_m.min(from_m);
            part.to_m = part.to_m.max(to_m);
        } else {
            out.push(Part {
                reach,
                from_m,
                to_m,
            });
        }
    }
    out
}

/// The line `line` and the lines that carry its road on through an end node at most `next_m` from the crossing `at`:
/// those that go straight on there, and the only other line of the same family at a node, however it bends. A road or
/// path that leaves the node to run beside the water is none of them.
fn crossing_road(
    lines: &[CrossLine<'_>],
    at_node: &BTreeMap<(bool, i64), Vec<usize>>,
    line: usize,
    at: Pt,
    next_m: f64,
) -> BTreeSet<usize> {
    let mut members = BTreeSet::from([line]);
    let Some(l) = lines.get(line) else {
        return members;
    };
    for (node, from_start) in [(l.stretch.start, true), (l.stretch.end, false)] {
        let Some(next) = at_node.get(&(l.rail, node)) else {
            continue;
        };
        let points = &l.stretch.points;
        let Some(&end) = (if from_start {
            points.first()
        } else {
            points.last()
        }) else {
            continue;
        };
        if (end.0 - at.0).hypot(end.1 - at.1) > next_m {
            continue;
        }
        let Some(back) = heading_from(points, from_start, next_m) else {
            continue;
        };
        let others: Vec<usize> = next.iter().copied().filter(|&i| i != line).collect();
        for &i in &others {
            let Some(other) = lines.get(i) else {
                continue;
            };
            let only = others.len() == 1 && other.stretch.family == l.stretch.family;
            let straight = heading_from(&other.stretch.points, other.stretch.start == node, next_m)
                .is_some_and(|out| -(out.0 * back.0 + out.1 * back.1) >= THROUGH_COS);
            if only || straight {
                members.insert(i);
            }
        }
    }
    members
}

/// The unit heading in which a line leaves its first (`from_start`) or last point, read to the first point `reach_m`
/// away, or to its other end.
fn heading_from(points: &[Pt], from_start: bool, reach_m: f64) -> Option<Pt> {
    let mut ordered: Vec<Pt> = points.to_vec();
    if !from_start {
        ordered.reverse();
    }
    let (&first, rest) = ordered.split_first()?;
    let far = rest
        .iter()
        .find(|p| (p.0 - first.0).hypot(p.1 - first.1) >= reach_m)
        .or_else(|| rest.last())?;
    let (dx, dy) = (far.0 - first.0, far.1 - first.1);
    let length = dx.hypot(dy);
    (length > 0.0).then(|| (dx / length, dy / length))
}

/// Joins the spans of one reach that overlap or touch, each kind apart. With `cap_m` a joined span reaches at most
/// that far from where it starts: what crossings beyond it would take stays water. Spans a culvert leaves less than `open_m`
/// of water between are one as well.
fn join_spans(spans: &mut Vec<ReachSpan>, cap_m: Option<f64>, open_m: f64) {
    spans.retain(|s| s.from_m.is_finite() && s.to_m.is_finite() && s.from_m <= s.to_m);
    spans.sort_by(|a, b| {
        (a.kind == SpanKind::Ford)
            .cmp(&(b.kind == SpanKind::Ford))
            .then_with(|| a.from_m.total_cmp(&b.from_m))
    });
    let mut out: Vec<ReachSpan> = Vec::with_capacity(spans.len());
    // where the spans joined into the last one end before the cap, and the segments it has
    let mut reached = 0.0_f64;
    let mut segments: BTreeSet<[u64; 4]> = BTreeSet::new();
    let bits = |&((ax, ay), (bx, by)): &(Pt, Pt)| [ax, ay, bx, by].map(f64::to_bits);
    for mut next in spans.drain(..) {
        match out.last_mut() {
            Some(last)
                if last.kind == next.kind
                    && next.from_m
                        <= reached
                            + match next.kind {
                                SpanKind::LeftOut => open_m,
                                SpanKind::Ford => 0.01,
                            } =>
            {
                reached = reached.max(next.to_m);
                let end = cap_m.map_or(f64::INFINITY, |cap| last.from_m + cap);
                if next.from_m > end {
                    continue;
                }
                last.to_m = last.to_m.max(next.to_m.min(end));
                last.clear_m = last.clear_m.max(next.clear_m);
                for segment in next.line {
                    if segments.insert(bits(&segment)) {
                        last.line.push(segment);
                    }
                }
            }
            _ => {
                reached = next.to_m;
                if let Some(cap) = cap_m {
                    next.to_m = next.to_m.min(next.from_m + cap);
                }
                segments = next.line.iter().map(bits).collect();
                out.push(next);
            }
        }
    }
    *spans = out;
}

/// The fords of `crossings`: [`leave_out`]'s zones, without the spans of the culverts.
#[must_use]
pub fn fords(crossings: &[WaterCrossing], crossed: &Crossed<'_>) -> Vec<FordZone> {
    let _span = tracing::debug_span!("fn.water.fords").entered();
    let index = LineIndex::of(crossed);
    let mut out = LeftOut::default();
    for crossing in crossings.iter().filter(|c| c.kind == CrossingKind::Ford) {
        take(&mut out, &mut Vec::new(), crossed, &index, crossing);
    }
    out.fords
}
