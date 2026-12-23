// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The strip through the forest follows the power lines as built (power line design 5.7).
//!
//! The OpenStreetMap strip of a way is replaced only where wires hang. Each line of the net carries its course, the
//! OpenStreetMap line with the way of every piece; a wired span covers the course between the places nearest to its
//! two poles. What no span covers stays as a strip of the old kind, named by its own way. A way that no span covers
//! anywhere keeps its OpenStreetMap strip untouched.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    KeepKind, KeptShape, Outline, Surroundings, keep_free_m, segment_distance, shape, strip,
};
use crate::fill::Form;
use crate::power::LineClass;
use crate::power::poles::{Course, PowerNet, Span};

/// The air a crown keeps from a small line: its radius and this far from the centre line (1.5 m to the outer wire,
/// 1 m of air).
const CROWN_AIR_M: f64 = 2.5;
/// A piece of a course shorter than this is none.
const SLIVER_M: f64 = 0.5;
/// A way that lies this near to built courses everywhere was drawn twice: nodes that near are one.
const SAME_LINE_M: f64 = 0.6;

type Point = (f64, f64);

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

/// Where on `course` the point nearest to `at` lies, as the length up to it, and how far off it is.
fn station(course: &Course, at: Point) -> Option<(f64, f64)> {
    let mut start = 0.0;
    let mut best: Option<(f64, f64)> = None;
    for segment in &course.segments {
        let (a, b) = (segment.from, segment.to);
        let long = length(a, b);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = if long > 0.0 {
            (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (long * long)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let off = segment_distance(at, a, b);
        if best.is_none_or(|(_, nearest)| off < nearest) {
            best = Some((start + t * long, off));
        }
        start += long;
    }
    best
}

fn total(course: &Course) -> f64 {
    course.segments.iter().map(|s| length(s.from, s.to)).sum()
}

/// The course that `span` runs along, and the stretches of it that it covers.
fn cover(net: &PowerNet, span: &Span) -> Option<(usize, Vec<(f64, f64)>)> {
    let (a, b) = (net.poles.get(span.from.0)?, net.poles.get(span.to.0)?);
    // lines split at a joint share their way: the course that both poles are nearest to
    let (index, from, to) = net
        .courses
        .iter()
        .enumerate()
        .filter(|(_, c)| c.way == span.way && c.class == span.class)
        .filter_map(|(i, c)| {
            let (from, off_from) = station(c, a.at)?;
            let (to, off_to) = station(c, b.at)?;
            Some((i, from, to, off_from + off_to))
        })
        .min_by(|x, y| x.3.total_cmp(&y.3))
        .map(|(i, from, to, _)| (i, from, to))?;
    let course = net.courses.get(index)?;
    let (low, high) = (from.min(to), from.max(to));
    let whole = total(course);
    let closed = course
        .segments
        .first()
        .zip(course.segments.last())
        .is_some_and(|(first, last)| length(first.from, last.to) < SLIVER_M);
    // on a ring the shorter way round may lead over its start
    let stretches = if closed && high - low > whole / 2.0 {
        vec![(0.0, low), (high, whole)]
    } else {
        vec![(low, high)]
    };
    Some((index, stretches))
}

/// The parts of `from..to` that none of `covered` (sorted) takes.
fn uncovered(covered: &[(f64, f64)], from: f64, to: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut here = from;
    for &(low, high) in covered {
        if low > here && here < to {
            out.push((here, low.min(to)));
        }
        here = here.max(high);
    }
    if here < to {
        out.push((here, to));
    }
    out
}

/// The pieces of the courses that no span covers, one line for each run along one way.
fn left_over(courses: &[Course], covered: &[Vec<(f64, f64)>]) -> Vec<(KeepKind, i64, Vec<Point>)> {
    let mut out: Vec<(KeepKind, i64, Vec<Point>)> = Vec::new();
    for (course, covered) in courses.iter().zip(covered) {
        let kind = kind_of(course.class);
        let mut start = 0.0;
        // whether the last line of `out` may go on
        let mut open = false;
        for segment in &course.segments {
            let (a, b) = (segment.from, segment.to);
            let long = length(a, b);
            let end = start + long;
            let mut reaches_end = false;
            for (low, high) in uncovered(covered, start, end) {
                let from = between(a, b, (low - start) / long);
                let to = between(a, b, (high - start) / long);
                match out.last_mut() {
                    Some((_, way, line)) if open && *way == segment.way && low <= start => {
                        line.push(to);
                    }
                    _ => out.push((kind, segment.way, vec![from, to])),
                }
                reaches_end = high >= end;
            }
            open = reaches_end;
            start = end;
        }
    }
    out.retain(|(_, _, line)| {
        line.windows(2)
            .map(|w| match w {
                [a, b] => length(*a, *b),
                _ => 0.0,
            })
            .sum::<f64>()
            >= SLIVER_M
    });
    out
}

/// The ways of which some stretch is covered.
fn covered_ways(courses: &[Course], covered: &[Vec<(f64, f64)>]) -> BTreeSet<(KeepKind, i64)> {
    let mut out = BTreeSet::new();
    for (course, covered) in courses.iter().zip(covered) {
        let mut start = 0.0;
        for segment in &course.segments {
            let end = start + length(segment.from, segment.to);
            if covered
                .iter()
                .any(|&(low, high)| high.min(end) - low.max(start) >= SLIVER_M)
            {
                out.insert((kind_of(course.class), segment.way));
            }
            start = end;
        }
    }
    out
}

/// Whether the whole of `line` lies on covered stretches of courses of its kind.
fn drawn_twice(
    line: &[Point],
    kind: KeepKind,
    courses: &[Course],
    covered: &[Vec<(f64, f64)>],
) -> bool {
    let on_built = |p: Point| {
        courses.iter().zip(covered).any(|(c, covered)| {
            kind_of(c.class) == kind
                && station(c, p).is_some_and(|(at, off)| {
                    off < SAME_LINE_M && covered.iter().any(|&(low, high)| low <= at && at <= high)
                })
        })
    };
    line.len() > 1
        && line.iter().all(|&p| on_built(p))
        && line.windows(2).all(|w| match w {
            [a, b] => on_built(between(*a, *b, 0.5)),
            _ => true,
        })
}

/// The wired spans of each way as lines through their poles.
fn built_lines(net: &PowerNet) -> Vec<(LineClass, i64, Vec<Point>)> {
    let mut groups: BTreeMap<(LineClass, i64), Vec<(usize, usize)>> = BTreeMap::new();
    for span in net.spans.iter().filter(|s| s.wired) {
        groups
            .entry((span.class, span.way))
            .or_default()
            .push((span.from.0, span.to.0));
    }
    let mut out = Vec::new();
    for ((class, way), spans) in groups {
        let mut at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, &(a, b)) in spans.iter().enumerate() {
            at.entry(a).or_default().push(i);
            at.entry(b).or_default().push(i);
        }
        let mut used = vec![false; spans.len()];
        // from the ends and branches first, then what is left are rings
        let ends = at.iter().filter(|(_, s)| s.len() != 2);
        let rings = at.iter().filter(|(_, s)| s.len() == 2);
        for (&start, first) in ends.chain(rings) {
            for &first in first {
                let mut here = start;
                let mut onward = Some(first);
                let mut poles = vec![start];
                while let Some(i) = onward {
                    let (Some(seen), Some(&(a, b))) = (used.get_mut(i), spans.get(i)) else {
                        break;
                    };
                    if *seen {
                        break;
                    }
                    *seen = true;
                    here = if a == here { b } else { a };
                    poles.push(here);
                    onward = at
                        .get(&here)
                        .filter(|s| s.len() == 2)
                        .and_then(|s| s.iter().copied().find(|&j| used.get(j) == Some(&false)));
                }
                let line: Vec<Point> = poles
                    .iter()
                    .filter_map(|&p| net.poles.get(p).map(|p| p.at))
                    .collect();
                if poles.len() > 1 {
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
/// The built strips carry the way of their line, ahead of what is left of that way, so that the first scrub fill of
/// a way keeps its name.
pub fn power_surroundings(around: &mut Surroundings, net: &PowerNet) {
    let mut covered: Vec<Vec<(f64, f64)>> = vec![Vec::new(); net.courses.len()];
    // the ways of spans without a course (a net made by hand): their strips go as a whole
    let mut whole: BTreeSet<(KeepKind, i64)> = BTreeSet::new();
    for span in net.spans.iter().filter(|s| s.wired) {
        match cover(net, span) {
            Some((course, stretches)) => {
                if let Some(list) = covered.get_mut(course) {
                    list.extend(stretches);
                }
            }
            None => {
                whole.insert((kind_of(span.class), span.way));
            }
        }
    }
    for list in &mut covered {
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    }
    let touched = covered_ways(&net.courses, &covered);
    let on_course: BTreeSet<(KeepKind, i64)> = net
        .courses
        .iter()
        .flat_map(|c| c.segments.iter().map(|s| (kind_of(c.class), s.way)))
        .collect();
    // the strips that go, by kind and way: what is left of a way is like its old strip
    let mut old: BTreeMap<(KeepKind, i64), KeptShape> = BTreeMap::new();
    around.kept.retain(|kept| {
        let (Some(way), Outline::Strip { line, .. }) = (kept.way, &kept.outline) else {
            return true;
        };
        if !matches!(kept.kind, KeepKind::PowerLine | KeepKind::MinorPowerLine) {
            return true;
        }
        let key = (kept.kind, way);
        if touched.contains(&key) || whole.contains(&key) {
            old.insert(key, kept.clone());
            return false;
        }
        on_course.contains(&key) || !drawn_twice(line, kept.kind, &net.courses, &covered)
    });
    for (class, way, line) in built_lines(net) {
        let kind = kind_of(class);
        around.kept.push(KeptShape {
            trees_m: keep_free_m(kind, Form::Tree),
            bushes_m: keep_free_m(kind, Form::Bush),
            crown_air_m: (class == LineClass::Minor).then_some(CROWN_AIR_M),
            way: Some(way),
            ..strip(kind, line, 0.0)
        });
    }
    for (kind, way, line) in left_over(&net.courses, &covered) {
        if let Some(like) = old.get(&(kind, way)) {
            around.kept.push(KeptShape {
                outline: Outline::Strip { line, half_m: 0.0 },
                ..like.clone()
            });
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
