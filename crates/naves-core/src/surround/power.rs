// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The strip through the forest follows the power lines as built (power line design 5.7).
//!
//! The OpenStreetMap strip of a way is replaced only where wires hang. Each line of the net carries its course, the
//! OpenStreetMap line with the way of every piece; a wired span covers the course between the places nearest to its
//! two poles, and is cut where the course changes its way. What no span covers stays as a strip of the old kind,
//! named by its own way, but for what lies along a wire anyway. A way that lies nowhere on a covered stretch keeps
//! its OpenStreetMap strip untouched.

use std::collections::{BTreeMap, BTreeSet};

use super::segments::Segments;
use super::{
    KeepKind, KeptShape, Outline, Surroundings, keep_free_m, segment_distance, shape, strip,
    way_strip,
};
use crate::fill::Form;
use crate::power::LineClass;
use crate::power::poles::{Course, PowerNet, Span};

/// The air a crown keeps from a small line: its radius and this far from the centre line (1.5 m to the outer wire,
/// 1 m of air).
const CROWN_AIR_M: f64 = 2.5;
/// A piece of a course shorter than this is none.
const SLIVER_M: f64 = 0.5;
/// What runs this near to a wire or a covered course, and about parallel to it, lies along it.
const ALONG_M: f64 = 1.0;
/// How far beyond its ends a segment still counts as running beside something.
const END_M: f64 = 0.01;
/// The sine of the largest angle at which two segments still run about parallel (20 degrees).
const PARALLEL_SIN: f64 = 0.342;
/// A way is on a covered course if it runs along one for this long at least.
const OVERLAP_M: f64 = 1.0;
/// The longest stub between a joint and the end pole beside it (beside a tower: 6 m).
const STUB_M: f64 = 6.5;

type Point = (f64, f64);
type Way = (KeepKind, i64);

const fn kind_of(class: LineClass) -> KeepKind {
    match class {
        LineClass::Minor => KeepKind::MinorPowerLine,
        LineClass::High => KeepKind::PowerLine,
    }
}

fn length(a: Point, b: Point) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn between(a: Point, b: Point, t: f64) -> Point {
    (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
}

/// Sorted stretches with those that touch made one.
fn merged(mut list: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (low, high) in list {
        match out.last_mut() {
            Some(tail) if low <= tail.1 + 1e-6 => tail.1 = tail.1.max(high),
            _ => out.push((low, high)),
        }
    }
    out
}

/// The parts of `from..to` that none of the [`merged`] `covered` takes.
fn uncovered(covered: &[(f64, f64)], from: f64, to: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut here = from;
    let first = covered.partition_point(|c| c.1 <= from);
    for &(low, high) in covered.iter().skip(first) {
        if low >= to {
            break;
        }
        if low > here {
            out.push((here, low));
        }
        here = here.max(high);
    }
    if here < to {
        out.push((here, to));
    }
    out
}

/// The parts (as shares) of the segment `ends` that run along one of `others`.
fn along((head, tail): (Point, Point), others: &Segments) -> Vec<(f64, f64)> {
    let long = length(head, tail);
    if !(long > 0.0 && long.is_finite()) {
        return Vec::new();
    }
    let step = (tail.0 - head.0, tail.1 - head.1);
    let mut out = Vec::new();
    for index in others.near(head, tail) {
        let Some((from, to)) = others.get(index) else {
            continue;
        };
        let other = length(from, to);
        if !(other > 0.0 && other.is_finite()) {
            continue;
        }
        let dir = ((to.0 - from.0) / other, (to.1 - from.1) / other);
        if (step.0 * dir.1 - step.1 * dir.0).abs() > PARALLEL_SIN * long {
            continue;
        }
        let off = (head.0 - from.0, head.1 - from.1);
        // along the other one and off it, both linear in the share
        let (mut low, mut high) = (0.0_f64, 1.0_f64);
        for (at, rate, min, max) in [
            (
                off.0 * dir.0 + off.1 * dir.1,
                step.0 * dir.0 + step.1 * dir.1,
                -END_M,
                other + END_M,
            ),
            (
                off.1 * dir.0 - off.0 * dir.1,
                step.1 * dir.0 - step.0 * dir.1,
                -ALONG_M,
                ALONG_M,
            ),
        ] {
            if rate.abs() < 1e-12 {
                if !(min..=max).contains(&at) {
                    high = -1.0;
                }
            } else {
                let (enter, leave) = ((min - at) / rate, (max - at) / rate);
                low = low.max(enter.min(leave));
                high = high.min(enter.max(leave));
            }
        }
        if low < high {
            out.push((low, high));
        }
    }
    merged(out)
}

/// A course of the net, made ready for questions about places on it.
struct Line<'a> {
    course: &'a Course,
    /// The length up to the start of each segment.
    starts: Vec<f64>,
    total: f64,
    closed: bool,
    /// The lengths at which the way changes.
    changes: Vec<f64>,
    index: Segments,
}

impl<'a> Line<'a> {
    fn new(course: &'a Course) -> Line<'a> {
        let mut starts = Vec::with_capacity(course.segments.len());
        let mut changes = Vec::new();
        let mut total = 0.0;
        let closed = course
            .segments
            .first()
            .zip(course.segments.last())
            .is_some_and(|(first, last)| length(first.from, last.to) < SLIVER_M);
        let mut before = course.segments.last().filter(|_| closed).map(|s| s.way);
        for segment in &course.segments {
            if before.is_some_and(|way| way != segment.way) {
                changes.push(total);
            }
            before = Some(segment.way);
            starts.push(total);
            total += length(segment.from, segment.to);
        }
        let index = Segments::new(course.segments.iter().map(|s| (s.from, s.to)).collect());
        Line {
            course,
            starts,
            total,
            closed,
            changes,
            index,
        }
    }

    /// The segments from the one that holds the length `s` on, each with its start.
    fn segments_after(
        &self,
        s: f64,
    ) -> impl Iterator<Item = (f64, &'a crate::power::lines::CourseSegment)> {
        let first = self.starts.partition_point(|&at| at <= s).saturating_sub(1);
        self.starts
            .iter()
            .copied()
            .zip(&self.course.segments)
            .skip(first)
    }

    /// Where on the course the point nearest to `at` lies, as the length up to it, and how far off it is.
    fn station(&self, at: Point) -> Option<(f64, f64)> {
        let nearest = |of: &mut dyn Iterator<Item = usize>| {
            let mut best: Option<(f64, f64)> = None;
            for i in of {
                let (Some(segment), Some(&start)) =
                    (self.course.segments.get(i), self.starts.get(i))
                else {
                    continue;
                };
                let (a, b) = (segment.from, segment.to);
                let long = length(a, b);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let t = if long > 0.0 {
                    (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (long * long)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let off = segment_distance(at, a, b);
                if best.is_none_or(|(_, o)| off < o) {
                    best = Some((start + t * long, off));
                }
            }
            best
        };
        nearest(&mut self.index.near(at, at).into_iter())
            .filter(|&(_, off)| off <= super::segments::REACH_M)
            .or_else(|| nearest(&mut (0..self.course.segments.len())))
    }

    /// The place at the length `s`, brought onto the course of a ring.
    fn wrapped(&self, s: f64) -> f64 {
        if self.closed && self.total > 0.0 {
            s.rem_euclid(self.total)
        } else {
            s
        }
    }

    fn way_at(&self, s: f64) -> Option<i64> {
        self.segments_after(self.wrapped(s))
            .next()
            .map(|(_, c)| c.way)
    }

    /// The stretches of the course from the length `from` on over `run` (which may point back, or over the start of
    /// a ring).
    fn stretches(&self, from: f64, run: f64) -> Vec<(f64, f64)> {
        let (low, high) = (from.min(from + run), from.max(from + run));
        if self.closed && low < 0.0 {
            vec![(0.0, high), (low + self.total, self.total)]
        } else if self.closed && high > self.total {
            vec![(low, self.total), (0.0, high - self.total)]
        } else {
            vec![(low, high)]
        }
    }

    /// The shares of the run from `from` over `run` at which the way changes, none nearer than a sliver to another
    /// or to an end.
    fn cuts(&self, from: f64, run: f64) -> Vec<f64> {
        let turns: &[f64] = if self.closed {
            &[-1.0, 0.0, 1.0]
        } else {
            &[0.0]
        };
        let (low, high) = (from.min(from + run), from.max(from + run));
        let mut at: Vec<f64> = turns
            .iter()
            .flat_map(|turn| self.changes.iter().map(move |c| c + turn * self.total))
            .filter(|&s| s - low >= SLIVER_M && high - s >= SLIVER_M)
            .collect();
        at.sort_by(f64::total_cmp);
        at.dedup_by(|a, b| (*a - *b).abs() < SLIVER_M);
        let mut shares: Vec<f64> = at.iter().map(|s| (s - from) / run).collect();
        shares.sort_by(f64::total_cmp);
        shares
    }
}

/// An end of a built piece: a pole, or the place where a span changes its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum End {
    Pole(usize),
    Cut(usize, usize),
}

/// A piece of a wired span that belongs to one way.
struct Piece {
    class: LineClass,
    way: i64,
    ends: [(End, Point); 2],
}

/// What the wired spans make of the courses.
#[derive(Default)]
struct Hung {
    pieces: Vec<Piece>,
    /// Per course, the covered stretches.
    covered: Vec<Vec<(f64, f64)>>,
    /// The ways of spans without a course (a net made by hand): their strips go as a whole.
    whole: BTreeSet<Way>,
}

fn hang(net: &PowerNet, lines: &[Line<'_>]) -> Hung {
    let mut of_way: BTreeMap<(LineClass, i64), Vec<usize>> = BTreeMap::new();
    for (i, line) in lines.iter().enumerate() {
        of_way
            .entry((line.course.class, line.course.way))
            .or_default()
            .push(i);
    }
    let mut out = Hung {
        covered: vec![Vec::new(); lines.len()],
        ..Hung::default()
    };
    for (n, span) in net.spans.iter().enumerate().filter(|(_, s)| s.wired) {
        let (Some(a), Some(b)) = (net.poles.get(span.from.0), net.poles.get(span.to.0)) else {
            continue;
        };
        // lines split at a joint share their way: the course that both poles are nearest to
        let best = of_way
            .get(&(span.class, span.way))
            .into_iter()
            .flatten()
            .filter_map(|&i| {
                let line = lines.get(i)?;
                let (from, off_from) = line.station(a.at)?;
                let (to, off_to) = line.station(b.at)?;
                Some((i, from, to, off_from + off_to))
            })
            .min_by(|x, y| x.3.total_cmp(&y.3));
        let found = best.and_then(|(i, from, to, _)| Some((i, lines.get(i)?, from, to)));
        let Some((i, line, from, to)) = found else {
            out.whole.insert((kind_of(span.class), span.way));
            out.pieces.push(Piece {
                class: span.class,
                way: span.way,
                ends: [(End::Pole(span.from.0), a.at), (End::Pole(span.to.0), b.at)],
            });
            continue;
        };
        let mut run = to - from;
        // on a ring the shorter way round may lead over its start
        if line.closed && run.abs() > line.total / 2.0 {
            run -= line.total * run.signum();
        }
        if let Some(list) = out.covered.get_mut(i) {
            list.extend(line.stretches(from, run));
        }
        out.pieces
            .extend(split(line, span, n, (a.at, b.at), (from, run)));
    }
    out.covered = out.covered.into_iter().map(merged).collect();
    out
}

/// Span `n`, which runs along `line` from the length `run.0` over `run.1`, cut where the way changes: the cuts are
/// put onto the straight line between the poles in the same shares.
fn split(
    line: &Line<'_>,
    span: &Span,
    n: usize,
    (a, b): (Point, Point),
    (from, run): (f64, f64),
) -> Vec<Piece> {
    let cuts = line.cuts(from, run);
    let mut shares = vec![0.0];
    shares.extend(&cuts);
    shares.push(1.0);
    let end = |k: usize| {
        if k == 0 {
            (End::Pole(span.from.0), a)
        } else if k > cuts.len() {
            (End::Pole(span.to.0), b)
        } else {
            let share = shares.get(k).copied().unwrap_or_default();
            (End::Cut(n, k), between(a, b, share))
        }
    };
    shares
        .windows(2)
        .enumerate()
        .filter_map(|(k, w)| {
            let [low, high] = *w else { return None };
            Some(Piece {
                class: span.class,
                way: line.way_at(from + run * f64::midpoint(low, high))?,
                ends: [end(k), end(k + 1)],
            })
        })
        .collect()
}

/// The ways of which some stretch is covered, and the covered pieces of the courses by kind.
fn covered_ground(
    lines: &[Line<'_>],
    covered: &[Vec<(f64, f64)>],
) -> (BTreeSet<Way>, BTreeMap<KeepKind, Segments>) {
    let mut length_of: BTreeMap<Way, f64> = BTreeMap::new();
    let mut ground: BTreeMap<KeepKind, Vec<(Point, Point)>> = BTreeMap::new();
    for (line, covered) in lines.iter().zip(covered) {
        let kind = kind_of(line.course.class);
        for &(low, high) in covered {
            for (start, segment) in line.segments_after(low) {
                if start >= high {
                    break;
                }
                let long = length(segment.from, segment.to);
                let (from, to) = (low.max(start), high.min(start + long));
                if to > from {
                    *length_of.entry((kind, segment.way)).or_default() += to - from;
                    ground.entry(kind).or_default().push((
                        between(segment.from, segment.to, (from - start) / long),
                        between(segment.from, segment.to, (to - start) / long),
                    ));
                }
            }
        }
    }
    let ways = length_of
        .into_iter()
        .filter(|&(_, long)| long >= SLIVER_M)
        .map(|(way, _)| way)
        .collect();
    let ground = ground
        .into_iter()
        .map(|(kind, list)| (kind, Segments::new(list)))
        .collect();
    (ways, ground)
}

/// Whether the uncovered stretch of `line` is the stub between a joint, where a wire passes, and the end pole beside
/// it.
fn is_stub(line: &Line<'_>, (low, high): (f64, f64), wires: &BTreeMap<KeepKind, Segments>) -> bool {
    let at_start = low <= 0.0;
    let at_end = high >= line.total;
    if line.closed || at_start == at_end || high - low > STUB_M {
        return false;
    }
    let node = if at_start {
        line.course.segments.first().map(|s| s.from)
    } else {
        line.course.segments.last().map(|s| s.to)
    };
    node.is_some_and(|node| {
        // of every class: the end pole may stand beside a tower
        wires.values().any(|w| {
            w.near(node, node)
                .into_iter()
                .filter_map(|i| w.get(i))
                .any(|(u, v)| segment_distance(node, u, v) < SLIVER_M)
        })
    })
}

/// The pieces of `line` that no span covers and that lie along no wire, one line for each run along one way of
/// `ways`.
fn left_over(
    line: &Line<'_>,
    covered: &[(f64, f64)],
    ways: &BTreeSet<Way>,
    wires: &BTreeMap<KeepKind, Segments>,
) -> Vec<(i64, Vec<Point>)> {
    let kind = kind_of(line.course.class);
    let mut runs: Vec<(i64, f64, Vec<Point>)> = Vec::new();
    for (low, high) in uncovered(covered, 0.0, line.total) {
        if is_stub(line, (low, high), wires) {
            continue;
        }
        for (start, segment) in line.segments_after(low) {
            if start >= high {
                break;
            }
            let long = length(segment.from, segment.to);
            let (from, to) = (low.max(start), high.min(start + long));
            if to <= from || !ways.contains(&(kind, segment.way)) {
                continue;
            }
            let at = |s: f64| between(segment.from, segment.to, (s - start) / long);
            let (p, q) = (at(from), at(to));
            let beside = wires
                .get(&kind)
                .map(|w| along((p, q), w))
                .unwrap_or_default();
            for (a, b) in uncovered(&beside, 0.0, 1.0) {
                let (first, last) = (from + a * (to - from), from + b * (to - from));
                match runs.last_mut() {
                    Some((way, end, points))
                        if *way == segment.way && (first - *end).abs() < 1e-6 =>
                    {
                        *end = last;
                        points.push(at(last));
                    }
                    _ => runs.push((segment.way, last, vec![at(first), at(last)])),
                }
            }
        }
    }
    runs.into_iter()
        .map(|(way, _, points)| (way, points))
        .filter(|(_, points)| {
            points
                .windows(2)
                .map(|w| match w {
                    [a, b] => length(*a, *b),
                    _ => 0.0,
                })
                .sum::<f64>()
                >= SLIVER_M
        })
        .collect()
}

/// Whether `points` run along covered courses for [`OVERLAP_M`] at least.
fn on_covered(points: &[Point], ground: &Segments) -> bool {
    points
        .windows(2)
        .map(|w| match w {
            [a, b] => {
                let share: f64 = along((*a, *b), ground).iter().map(|(x, y)| y - x).sum();
                share * length(*a, *b)
            }
            _ => 0.0,
        })
        .sum::<f64>()
        >= OVERLAP_M
}

/// The pieces of each way as lines, through their poles.
fn built_lines(pieces: &[Piece]) -> Vec<(LineClass, i64, Vec<Point>)> {
    let mut groups: BTreeMap<(LineClass, i64), Vec<&Piece>> = BTreeMap::new();
    for piece in pieces {
        groups
            .entry((piece.class, piece.way))
            .or_default()
            .push(piece);
    }
    let mut out = Vec::new();
    for ((class, way), pieces) in groups {
        let mut at: BTreeMap<End, (Point, Vec<usize>)> = BTreeMap::new();
        for (i, piece) in pieces.iter().enumerate() {
            for (end, place) in piece.ends {
                at.entry(end).or_insert((place, Vec::new())).1.push(i);
            }
        }
        let mut used = vec![false; pieces.len()];
        // from the ends and branches first, then what is left are rings
        let ends = at.iter().filter(|(_, (_, s))| s.len() != 2);
        let rings = at.iter().filter(|(_, (_, s))| s.len() == 2);
        for (&start, (place, first)) in ends.chain(rings) {
            for &first in first {
                let mut here = start;
                let mut onward = Some(first);
                let mut line = vec![*place];
                while let Some(i) = onward {
                    let (Some(seen), Some(piece)) = (used.get_mut(i), pieces.get(i)) else {
                        break;
                    };
                    if *seen {
                        break;
                    }
                    *seen = true;
                    let [a, b] = piece.ends;
                    let (next, place) = if a.0 == here { b } else { a };
                    here = next;
                    line.push(place);
                    onward = at
                        .get(&here)
                        .filter(|(_, s)| s.len() == 2)
                        .and_then(|(_, s)| {
                            s.iter().copied().find(|&j| used.get(j) == Some(&false))
                        });
                }
                if line.len() > 1 {
                    out.push((class, way, line));
                }
            }
        }
    }
    out
}

/// Replaces the strips of the lines that were built by the poles as they stand: `half_m` 0, 4 m for trees and a crown
/// kept 2.5 m away for a small line, 15 m for one of high voltage. A stretch without wires keeps the strip of the
/// OpenStreetMap line between its two neighbours. Every pole keeps trees and bushes 1 m from its foot.
///
/// The built strips carry the way of the piece of the line they follow, so that the scrub of a way keeps its name.
///
/// Call it once, on the surroundings with the OpenStreetMap strips: a second call adds every shape again.
pub fn power_surroundings(around: &mut Surroundings, net: &PowerNet) {
    let lines: Vec<Line<'_>> = net.courses.iter().map(Line::new).collect();
    let hung = hang(net, &lines);
    let (ways, ground) = covered_ground(&lines, &hung.covered);
    let mut wires: BTreeMap<KeepKind, Vec<(Point, Point)>> = BTreeMap::new();
    for piece in &hung.pieces {
        let [(_, a), (_, b)] = piece.ends;
        wires.entry(kind_of(piece.class)).or_default().push((a, b));
    }
    let wires: BTreeMap<KeepKind, Segments> = wires
        .into_iter()
        .map(|(kind, list)| (kind, Segments::new(list)))
        .collect();

    let mut ways = ways;
    ways.extend(hung.whole.iter().copied());
    // a way drawn over a built one, wholly or in part, goes too: what is left of it comes from the courses
    for kept in &around.kept {
        if let (Some(way), Outline::Strip { line, .. }) = (kept.way, &kept.outline)
            && ground.get(&kept.kind).is_some_and(|g| on_covered(line, g))
        {
            ways.insert((kept.kind, way));
        }
    }
    around.kept.retain(|kept| {
        !(matches!(kept.kind, KeepKind::PowerLine | KeepKind::MinorPowerLine)
            && kept.way.is_some_and(|way| ways.contains(&(kept.kind, way))))
    });
    for (class, way, line) in built_lines(&hung.pieces) {
        let kind = kind_of(class);
        around.kept.push(KeptShape {
            trees_m: keep_free_m(kind, Form::Tree),
            bushes_m: keep_free_m(kind, Form::Bush),
            crown_air_m: (class == LineClass::Minor).then_some(CROWN_AIR_M),
            way: Some(way),
            ..strip(kind, line, 0.0)
        });
    }
    for (line, covered) in lines.iter().zip(&hung.covered) {
        for (way, points) in left_over(line, covered, &ways, &wires) {
            around
                .kept
                .push(way_strip(kind_of(line.course.class), points, way));
        }
    }
    for pole in &net.poles {
        around.kept.push(shape(
            KeepKind::PowerPole,
            Outline::Strip {
                line: vec![pole.at],
                half_m: 0.0,
            },
        ));
    }
}
