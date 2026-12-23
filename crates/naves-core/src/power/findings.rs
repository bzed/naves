// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The findings about the power lines as built.

use std::collections::{BTreeMap, BTreeSet};

use super::LineClass;
use super::clearance::{
    Under, arm_reach_m, cells_along, cross_cell, crossing_lowest, lowest, neighbouring,
};
use super::models::{HV_TOWER, pole_model};
use super::poles::{Crowded, JOINT_ENDS_MAX, Pole, PowerNet};
use super::wires::{Curve, span_conductors};
use crate::heightmap::Heightmap;
use crate::surround::{
    KeepKind, KeptShape, Outline, Surroundings, ring_contains, segment_distance,
};
use crate::validate::{Rule, Violation, sort_violations};

/// The longest span of the official maps; the margin is rounding.
const SPAN_MAX_M: f64 = 126.0 + 1e-3;
/// Placed models are looked for under a wire this often.
const SAMPLE_M: f64 = 1.0;
const SAMPLES_MAX: f64 = 10_000.0;
/// The most cells of one shape or span along an axis; a shape that needs more is looked at for every span.
const CELLS_MAX: i64 = 32;

type Point = (f64, f64);
/// South-west and north-east corner.
type Bounds = (Point, Point);

fn bounds(points: impl IntoIterator<Item = Point>) -> Option<Bounds> {
    points.into_iter().fold(None, |b, p| {
        let (low, high) = b.unwrap_or((p, p));
        Some((
            (low.0.min(p.0), low.1.min(p.1)),
            (high.0.max(p.0), high.1.max(p.1)),
        ))
    })
}

/// The cells under `b`, and whether they are all of them.
fn cells((low, high): Bounds) -> (Vec<(i64, i64)>, bool) {
    let range = |a: f64, b: f64| {
        let (a, b) = (cross_cell(a), cross_cell(b));
        (
            a..=b.min(a.saturating_add(CELLS_MAX - 1)),
            b - a < CELLS_MAX,
        )
    };
    let ((xs, all_x), (ys, all_y)) = (range(low.0, high.0), range(low.1, high.1));
    let cells = xs.flat_map(|x| ys.clone().map(move |y| (x, y))).collect();
    (cells, all_x && all_y)
}

/// Whether `p` is over the shape.
fn over(outline: &Outline, p: Point) -> bool {
    match outline {
        Outline::Ring { outer, holes } => {
            ring_contains(outer, p) && !holes.iter().any(|h| ring_contains(h, p))
        }
        Outline::Strip { line, half_m } => line
            .iter()
            .zip(line.iter().skip(1))
            .any(|(&a, &b)| segment_distance(p, a, b) < *half_m),
    }
}

/// The placed models by cell.
struct Models<'a> {
    shapes: Vec<(&'a KeptShape, Bounds)>,
    cells: BTreeMap<(i64, i64), Vec<usize>>,
    everywhere: Vec<usize>,
}

impl<'a> Models<'a> {
    fn new(surroundings: &'a Surroundings) -> Models<'a> {
        let mut models = Models {
            shapes: Vec::new(),
            cells: BTreeMap::new(),
            everywhere: Vec::new(),
        };
        for shape in &surroundings.kept {
            if shape.kind != KeepKind::PlacedModel {
                continue;
            }
            let (points, wide) = match &shape.outline {
                Outline::Ring { outer, .. } => (outer, 0.0),
                Outline::Strip { line, half_m } => (line, *half_m),
            };
            let Some((low, high)) = bounds(points.iter().copied()) else {
                continue;
            };
            let b = ((low.0 - wide, low.1 - wide), (high.0 + wide, high.1 + wide));
            let n = models.shapes.len();
            models.shapes.push((shape, b));
            match cells(b) {
                (under, true) => {
                    for cell in under {
                        models.cells.entry(cell).or_default().push(n);
                    }
                }
                _ => models.everywhere.push(n),
            }
        }
        models
    }

    /// The shapes whose bounds meet `b`.
    fn near(&self, b: Bounds) -> impl Iterator<Item = &'a KeptShape> {
        let mut found: BTreeSet<usize> = self.everywhere.iter().copied().collect();
        if !self.cells.is_empty() {
            for cell in cells(b).0 {
                found.extend(self.cells.get(&cell).into_iter().flatten());
            }
        }
        found
            .into_iter()
            .filter_map(|n| self.shapes.get(n))
            .filter(move |(_, (low, high))| {
                low.0 <= b.1.0 && high.0 >= b.0.0 && low.1 <= b.1.1 && high.1 >= b.0.1
            })
            .map(|&(shape, _)| shape)
    }
}

/// The shares of the way from `a` to `b` at which the segment may enter or leave the outline: where it crosses an
/// edge, and where it passes an end of one.
fn marks(outline: &Outline, a: Point, b: Point) -> Vec<f64> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    let mut out = Vec::new();
    let mut edge = |p: Point, q: Point| {
        let (ex, ey) = (q.0 - p.0, q.1 - p.1);
        let across = dx * ey - dy * ex;
        if across.abs() > 1e-9 {
            let share = ((p.0 - a.0) * ey - (p.1 - a.1) * ex) / across;
            let other = ((p.0 - a.0) * dy - (p.1 - a.1) * dx) / across;
            if (0.0..=1.0).contains(&other) {
                out.push(share);
            }
        }
        if long > 0.0 {
            for end in [p, q] {
                out.push(((end.0 - a.0) * dx + (end.1 - a.1) * dy) / long);
            }
        }
    };
    match outline {
        Outline::Ring { outer, holes } => {
            for ring in std::iter::once(outer).chain(holes) {
                for (&p, &q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    edge(p, q);
                }
            }
        }
        Outline::Strip { line, .. } => {
            for (&p, &q) in line.iter().zip(line.iter().skip(1)) {
                edge(p, q);
            }
        }
    }
    out.retain(|share| (0.0..=1.0).contains(share));
    out
}

/// The lowest height of the wires of span `i` over the ground where they pass over `outline`, and the place. Each
/// conductor is looked at every metre and at every place where it meets the outline, and between those, so that no
/// narrow model is passed over.
fn over_model(
    net: &PowerNet,
    i: usize,
    outline: &Outline,
    heightmap: &Heightmap,
) -> Option<(f64, Point)> {
    let class = net.spans.get(i)?.class;
    let mut found: Option<(f64, Point)> = None;
    for [a, b] in span_conductors(net, i)? {
        let (from, to) = ((a[0], a[2]), (b[0], b[2]));
        let place = |t: f64| (from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1));
        let steps = ((to.0 - from.0).hypot(to.1 - from.1) / SAMPLE_M)
            .ceil()
            .clamp(1.0, SAMPLES_MAX);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a whole number from 1 to SAMPLES_MAX"
        )]
        let steps = steps as u32;
        let mut shares = marks(outline, from, to);
        shares.extend((0..=steps).map(|k| f64::from(k) / f64::from(steps)));
        shares.sort_by(f64::total_cmp);
        let curve = Curve::new(a, b, class);
        let mut look = |t: f64| {
            let at = place(t);
            let height = curve.height(t) - heightmap.sample_game(at.0, at.1);
            if found.is_none_or(|(h, _)| height < h) {
                found = Some((height, at));
            }
        };
        for &t in shares.iter().filter(|&&t| over(outline, place(t))) {
            look(t);
        }
        for (&t0, &t1) in shares.iter().zip(shares.iter().skip(1)) {
            let middle = t0.midpoint(t1);
            if over(outline, place(middle)) {
                for t in [t0, middle, t1] {
                    look(t);
                }
            }
        }
    }
    found
}

fn violation(rule: Rule, at: Point, message: String) -> Violation {
    Violation { rule, at, message }
}

/// A height for a finding, rounded down to a decimal, so that one that is too low never reads as enough.
fn down(height: f64) -> f64 {
    (height * 10.0).floor() / 10.0
}

/// A length for a finding, rounded up to a decimal, so that one that is too long never reads as the longest; the margin
/// is rounding.
fn up(length: f64) -> f64 {
    ((length - 1e-6) * 10.0).ceil() / 10.0
}

/// What the findings call the pole of a line of `class`.
fn pole_word(class: LineClass) -> &'static str {
    match class {
        LineClass::Minor => "pole",
        LineClass::High => "tower",
    }
}

/// How many ways the findings of a crowded joint and of wires through a tower name.
const NAMED_WAYS: usize = 20;

/// The first [`NAMED_WAYS`] of `ways`, then how many more there are.
fn named(ways: &[i64]) -> String {
    let first: Vec<String> = ways
        .iter()
        .take(NAMED_WAYS)
        .map(ToString::to_string)
        .collect();
    let first = first.join(", ");
    match ways.len().checked_sub(NAMED_WAYS) {
        Some(more @ 1..) => format!("{first} and {more} more"),
        _ => first,
    }
}

/// Whether the conductor from `a` to `b` with the heights of `curve` passes through the box of `tower`: its model's
/// half box, turned with it, from its foot to its tip.
fn runs_through(tower: &Pole, a: [f64; 3], b: [f64; 3], curve: &Curve) -> bool {
    let (sin, cos) = tower.yaw.sin_cos();
    let local = |[x, _, y]: [f64; 3]| {
        let (dx, dy) = (x - tower.at.0, y - tower.at.1);
        [dx * cos - dy * sin, dx * sin + dy * cos]
    };
    let [half_x, _, half_z] = HV_TOWER.half_box_m;
    // the share of the way from a to b that lies over the box
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for ((start, end), half) in local(a).into_iter().zip(local(b)).zip([half_x, half_z]) {
        let step = end - start;
        if step.abs() < 1e-9 {
            if start.abs() > half {
                return false;
            }
            continue;
        }
        let (one, other) = ((-half - start) / step, (half - start) / step);
        from = from.max(one.min(other));
        to = to.min(one.max(other));
    }
    if from > to {
        return false;
    }
    // the box is a few metres across, so the wire is all but straight over it
    let heights = [from, from.midpoint(to), to].map(|t| curve.height(t));
    let top = tower.foot_m + 2.0 * HV_TOWER.half_height_m;
    heights.iter().any(|&h| h <= top) && heights.iter().any(|&h| h >= tower.foot_m)
}

/// One finding for each tower that wires of spans which do not end at it pass through.
fn through_towers(net: &PowerNet) -> Vec<Violation> {
    let [half_x, _, half_z] = HV_TOWER.half_box_m;
    let reach = half_x.hypot(half_z);
    let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (n, pole) in net.poles.iter().enumerate() {
        if pole_model(&pole.model).is_some_and(|m| m.path == HV_TOWER.path) {
            for cell in cells_along(pole.at, pole.at, reach) {
                cells.entry(cell).or_default().push(n);
            }
        }
    }
    if cells.is_empty() {
        return Vec::new();
    }
    let mut own: BTreeMap<usize, BTreeSet<i64>> = BTreeMap::new();
    let mut others: BTreeMap<usize, BTreeSet<i64>> = BTreeMap::new();
    for (i, span) in net.spans.iter().enumerate() {
        let ends = [span.from.0, span.to.0];
        for end in ends {
            own.entry(end).or_default().insert(span.way);
        }
        let Some((a, b)) = net.poles.get(span.from.0).zip(net.poles.get(span.to.0)) else {
            continue;
        };
        if !span.wired {
            continue;
        }
        let near: BTreeSet<usize> = cells_along(a.at, b.at, arm_reach_m(span.class))
            .filter_map(|cell| cells.get(&cell))
            .flatten()
            .copied()
            .filter(|n| !ends.contains(n))
            .collect();
        if near.is_empty() {
            continue;
        }
        let wires: Vec<_> = span_conductors(net, i)
            .into_iter()
            .flatten()
            .map(|[a, b]| (a, b, Curve::new(a, b, span.class)))
            .collect();
        for n in near {
            let told = others.get(&n).is_some_and(|w| w.contains(&span.way));
            let hit = !told
                && net.poles.get(n).is_some_and(|tower| {
                    wires
                        .iter()
                        .any(|(a, b, curve)| runs_through(tower, *a, *b, curve))
                });
            if hit {
                others.entry(n).or_default().insert(span.way);
            }
        }
    }
    let lines = |ways: &BTreeSet<i64>| {
        let ways: Vec<i64> = ways.iter().copied().collect();
        let word = if ways.len() == 1 { "way" } else { "ways" };
        format!("{word} {}", named(&ways))
    };
    others
        .into_iter()
        .filter_map(|(n, ways)| {
            let tower = net.poles.get(n)?;
            let of = own
                .get(&n)
                .map_or_else(String::new, |w| format!(" of {}", lines(w)));
            let line = if ways.len() == 1 { "line" } else { "lines" };
            Some(violation(
                Rule::PowerWireThroughTower,
                tower.at,
                format!(
                    "The wires of the power {line} of {} run through the tower {}{of}; move the tower or edit the line",
                    lines(&ways),
                    tower.id
                ),
            ))
        })
        .collect()
}

/// The lines a joint of too many does not build.
fn crowded(joint: &Crowded) -> Violation {
    let count = joint.ways.len();
    let (lines, are, ways) = if count == 1 {
        ("line", "is", "way")
    } else {
        ("lines", "are", "ways")
    };
    let named = named(&joint.ways);
    violation(
        Rule::PowerLineInterrupted,
        joint.at,
        format!(
            "{count} power {lines} {are} not built here, as more than {JOINT_ENDS_MAX} ends of large lines meet: {ways} {named}"
        ),
    )
}

/// A wire too low over `what`; `edited` is what the user's edit is of.
fn low(at: Point, height: f64, what: &str, need: f64, edited: &str) -> Violation {
    let height = down(height);
    let message = if height.is_finite() && height < 0.0 {
        let below = -height;
        format!(
            "The wires run {below:.1} m below the top of {what}, {need} m over it are needed; an edited {edited} is why"
        )
    } else if height.is_finite() {
        format!(
            "The wires hang {height:.1} m over {what}, {need} m are needed; an edited {edited} is why"
        )
    } else {
        format!("The wires over {what} have no known height; an edited {edited} is why")
    };
    violation(Rule::PowerWireLow, at, message)
}

/// Where a line is not built through, spans without wires, and wires that are too low, too long or over a placed
/// model, sorted. The build leaves no wired span too low or too long, so each such one is the work of an edit.
pub(super) fn findings(
    net: &PowerNet,
    under: &Under<'_>,
    surroundings: &Surroundings,
    heightmap: &Heightmap,
) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut places = BTreeSet::new();
    for i in &net.interruptions {
        if places.insert((i.at.0.to_bits(), i.at.1.to_bits())) {
            out.push(violation(
                Rule::PowerLineInterrupted,
                i.at,
                format!("The power line of way {} is interrupted here", i.way),
            ));
        }
    }
    // its own place in the list: another interruption there must not hide it
    out.extend(net.crowded.iter().map(crowded));
    let models = Models::new(surroundings);
    for (i, span) in net.spans.iter().enumerate() {
        let Some((a, b)) = net.poles.get(span.from.0).zip(net.poles.get(span.to.0)) else {
            continue;
        };
        let length = (b.at.0 - a.at.0).hypot(b.at.1 - a.at.1);
        let middle = (a.at.0.midpoint(b.at.0), a.at.1.midpoint(b.at.1));
        if !span.wired {
            // one at a model without attachment points is told of as an interruption
            let fits = |model: &str| pole_model(model).is_some_and(|m| m.carries(span.class));
            if fits(&a.model) && fits(&b.model) {
                out.push(violation(
                    Rule::PowerSpanWithoutWires,
                    middle,
                    format!(
                        "The span of {:.1} m from {} to {} gets no wires",
                        up(length),
                        a.id,
                        b.id
                    ),
                ));
            }
            continue;
        }
        if let Some((margin, at)) = lowest(net, i, under).filter(|&(m, _)| m < 0.0) {
            let (_, need) = under.need(at);
            let edited = pole_word(span.class);
            out.push(low(at, need + margin, under.name(at, need), need, edited));
        } else if span.class == LineClass::Minor && length > SPAN_MAX_M {
            out.push(violation(
                Rule::PowerWireLow,
                middle,
                format!(
                    "The wires span {:.1} m, more than the 126 m of the official maps; an edited pole is why",
                    up(length)
                ),
            ));
        }
        let arm = arm_reach_m(span.class);
        let reach = bounds([a.at, b.at])
            .map(|(low, high)| ((low.0 - arm, low.1 - arm), (high.0 + arm, high.1 + arm)));
        for shape in reach.into_iter().flat_map(|b| models.near(b)) {
            if let Some((height, at)) = over_model(net, i, &shape.outline, heightmap) {
                let height = down(height);
                let side = if height < 0.0 { "below" } else { "above" };
                out.push(violation(
                    Rule::PowerWireLow,
                    at,
                    format!(
                        "The wires pass over a placed model, {:.1} m {side} the ground; check that they clear it",
                        height.abs()
                    ),
                ));
            }
        }
    }
    for (a, b) in neighbouring(net) {
        if let Some((room, at)) = crossing_lowest(net, a, b).filter(|&(m, _)| m < 0.0) {
            let class = |i: usize| net.spans.get(i).map(|s| s.class);
            let edited = match (class(a), class(b)) {
                (Some(x), Some(y)) if x == y => pole_word(x),
                _ => "pole or tower",
            };
            out.push(low(at, room + 1.0, "another power line", 1.0, edited));
        }
    }
    out.extend(through_towers(net));
    sort_violations(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::low;

    #[test]
    fn a_height_is_rounded_down() {
        assert_eq!(
            low((0.0, 0.0), 4.97, "the ground", 5.0, "pole").message,
            "The wires hang 4.9 m over the ground, 5 m are needed; an edited pole is why"
        );
        assert_eq!(
            low((0.0, 0.0), -4.04, "a bridge deck", 6.0, "pole").message,
            "The wires run 4.1 m below the top of a bridge deck, 6 m over it are needed; an edited pole is why"
        );
    }
}
