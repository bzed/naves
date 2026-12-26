// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Step 5 of the road simplification: a side road that meets a through road at a flat angle has its end bent by a
//! fillet arc so that it arrives square (see `docs/superpowers/specs/2026-12-08-road-simplification-design.md`,
//! "Step 5: square joins").
//!
//! The angles are measured with the T rule's own [`junction_angles`], the measure the placement uses to decide
//! whether a junction piece fits. A node is a candidate when it has three arms, two of which continue each other
//! (the chain rule), and the side arm is of the same or a lower rank and leaves outside
//! [`T_ARM_MIN_DEG`] to [`T_ARM_MAX_DEG`]. The side road keeps its line, then one arc of the radius of its family's
//! tightest arc piece turns it square, then a short straight lead-in at a right angle ends on the through road (the
//! placement measures the side arm 12.5 m out, so the arc alone would not read square there); the node slides along
//! the through road to where the lead-in ends. A place that cannot be done stays as it was and is reported.

use std::collections::BTreeSet;

use crate::catalog::Family;
use crate::roadnet::{
    RoadGraph, Stretch, T_ARM_MAX_DEG, T_ARM_MIN_DEG, T_ARM_REACH_M, T_BEND_REACH_M,
    T_THROUGH_BEND_MAX_DEG, bounds, crossings_of, heading_between, junction_angles, line_crossings,
    polyline_length, reach_point, slice_points, stretch_rank, through_arms,
};
use crate::roadplace::JUNCTION_SPACING_M;

/// The sharpest bend, in degrees, a through road may have at a node that is squared. A through road that bends
/// this much or more gets no T piece under the T rule ([`T_THROUGH_BEND_MAX_DEG`]), so squaring the side road there
/// would gain nothing: it is the same number.
pub const SQUARE_THROUGH_MAX_DEG: f64 = T_THROUGH_BEND_MAX_DEG;

/// The furthest, in metres, a node moves along the through road.
pub const SQUARE_SHIFT_MAX_M: f64 = 30.0;

/// How far from a straight line the through road and the side road may lie where the arc and the new node are put
/// on them, in metres.
const STRAIGHT_TOL_M: f64 = 1.0;

/// The longest step of the sampled arc in its middle, in metres.
const ARC_STEP_M: f64 = 1.0;

/// The length of the first and the last step of the sampled arc, in metres: short, so that the line leaves the
/// arc's ends in the direction of the roads there (within about a degree at a radius of 10 m).
const ARC_END_STEP_M: f64 = 0.3;

/// The largest radius a fillet is made with, in metres (a bound on the number of points).
const RADIUS_MAX_M: f64 = 1000.0;

type Point = (f64, f64);

/// The new end of a side road: where the node is and the arc that takes the side road to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Fillet {
    /// The new node, on the through road.
    pub node: Point,
    /// Where the side road leaves its own line to curve, the first point of `arc`.
    pub leaves_at: Point,
    /// The new end from `leaves_at` to `node`: the arc, sampled (never more than a metre between points), and the
    /// lead-in's end, the node.
    pub arc: Vec<Point>,
    /// The length of the straight lead-in at the node, square to the through road, in metres.
    pub lead_m: f64,
    /// How far the node moved from the crossing of the two lines, in metres (the lead-in included).
    pub shift_m: f64,
}

/// The unit vector of `v`, or `None` for a vector that is not finite or has no length.
fn unit(v: Point) -> Option<Point> {
    let len = v.0.hypot(v.1);
    (len.is_finite() && len > 1e-12).then(|| (v.0 / len, v.1 / len))
}

/// The distances along an arc of length `total` at which it is sampled: short steps at both ends, steps of at most
/// [`ARC_STEP_M`] between.
fn arc_distances(total: f64) -> Vec<f64> {
    let mut at = vec![0.0];
    if total > 2.0 * ARC_END_STEP_M {
        at.push(ARC_END_STEP_M);
        let middle = total - 2.0 * ARC_END_STEP_M;
        let mut parts = 1_u32;
        while middle / f64::from(parts) > ARC_STEP_M {
            parts += 1;
        }
        for j in 1..=parts {
            at.push(ARC_END_STEP_M + middle * f64::from(j) / f64::from(parts));
        }
    }
    at.push(total);
    at
}

/// How far above [`T_ARM_MIN_DEG`] the side arm has to read at the T rule's measuring distance after the bend, in
/// degrees: the margin of the lead-in's length.
const LEAD_MARGIN_DEG: f64 = 5.0;

/// The steps in which the lead-in's length is searched, in metres.
const LEAD_STEP_M: f64 = 0.5;

/// The angle in degrees from the through road's direction at which the new end of the side road reads
/// [`T_ARM_REACH_M`] out from the node: a lead-in of `lead_m`, an arc of `radius` that turns by `turn` radians
/// (from square towards the arm, whose angle to the through road is `theta`), then the side road's line.
fn measured_deg(lead_m: f64, radius: f64, turn: f64, theta: f64) -> f64 {
    let rest = T_ARM_REACH_M - lead_m;
    let (through, along) = if rest <= 0.0 {
        (0.0, T_ARM_REACH_M)
    } else if rest <= radius * turn {
        let a = rest / radius;
        (radius * (1.0 - a.cos()), lead_m + radius * a.sin())
    } else {
        let straight = rest - radius * turn;
        (
            radius * (1.0 - turn.cos()) + straight * theta.cos(),
            lead_m + radius * turn.sin() + straight * theta.sin(),
        )
    };
    along.atan2(through).to_degrees()
}

/// The shortest lead-in (in steps of [`LEAD_STEP_M`], at most [`T_ARM_REACH_M`], where the arm reads exactly square)
/// for which the arm reads at least [`T_ARM_MIN_DEG`] plus [`LEAD_MARGIN_DEG`] at the distance the T rule measures it.
fn lead_for(radius: f64, theta: f64) -> f64 {
    let turn = std::f64::consts::FRAC_PI_2 - theta;
    let mut steps = 0_u32;
    loop {
        let lead = LEAD_STEP_M * f64::from(steps);
        if lead >= T_ARM_REACH_M
            || measured_deg(lead, radius, turn, theta) >= T_ARM_MIN_DEG + LEAD_MARGIN_DEG
        {
            return lead.min(T_ARM_REACH_M);
        }
        steps += 1;
    }
}

/// The fillet that bends the end of a side road to meet a through road square, with the shortest straight lead-in
/// that makes the T rule accept the junction (the assistant's ruling, 2026-12-09): the placement measures the side
/// arm [`T_ARM_REACH_M`] out from the node, and an arc that starts at the node is already turning there (about 55
/// degrees at 30 degrees and a radius of 10 m), so the road first runs straight and square for `lead_m` metres,
/// the smallest length in steps of half a metre for which the arm reads at least [`T_ARM_MIN_DEG`] plus 5 degrees
/// there. See [`fillet_with_lead`] for the geometry.
///
/// `None` as for [`fillet_with_lead`].
#[must_use]
pub fn fillet(x: Point, through: Point, arm: Point, radius: f64) -> Option<Fillet> {
    let (t, a) = (unit(through)?, unit(arm)?);
    let sin = (t.0 * a.1 - t.1 * a.0).abs();
    let theta = sin.atan2(t.0 * a.0 + t.1 * a.1);
    if !(radius.is_finite() && radius > 0.0 && radius <= RADIUS_MAX_M && theta.is_finite()) {
        return None;
    }
    fillet_with_lead(x, through, arm, radius, lead_for(radius, theta))
}

/// The fillet with a lead-in of `lead_m` metres.
///
/// `x`: where the two lines cross; `through`: the direction of the through road towards the side the arm leans
/// to; `arm`: the direction out along the side road from `x`. With `θ` the angle between them (0 to 90 degrees,
/// both excluded) and `L` the lead-in: the side road keeps its line up to `leaves_at`, an arc of `radius` `R` turns
/// it square, a straight lead-in of `L` metres at a right angle to the through road ends at the new node on the
/// through road. Seen along (`through`, square to it): the arc's centre is at (`s + R`, `L`), the arc's end at
/// (`s`, `L`), the node at (`s`, 0), and the centre is `R` from the side road's line, so
/// `s = (R + L cos θ) / sin θ - R`, which is the shift. The arc leaves the line `(s + R) cos θ + L sin θ` from `x`.
/// With `L` = 0 that is `R / sin θ - R` and `R / tan θ`.
///
/// `None` for lines along each other or leaning away, a radius or lead-in that is not a number, negative or above
/// 1000 m, or a point that is not a number.
#[must_use]
pub fn fillet_with_lead(
    x: Point,
    through: Point,
    arm: Point,
    radius: f64,
    lead_m: f64,
) -> Option<Fillet> {
    let (through, arm) = (unit(through)?, unit(arm)?);
    let sane = radius.is_finite()
        && radius > 0.0
        && radius <= RADIUS_MAX_M
        && lead_m.is_finite()
        && (0.0..=RADIUS_MAX_M).contains(&lead_m)
        && x.0.is_finite()
        && x.1.is_finite();
    if !sane {
        return None;
    }
    let cross = through.0 * arm.1 - through.1 * arm.0;
    let (sin, cos) = (cross.abs(), through.0 * arm.0 + through.1 * arm.1);
    if sin <= 1e-9 || cos <= 1e-9 {
        return None;
    }
    // the unit vector square to the through road on the side of the arm
    let side = if cross < 0.0 { -1.0 } else { 1.0 };
    let square = (-through.1 * side, through.0 * side);
    let at = |along: f64, up: f64| {
        (
            x.0 + through.0 * along + square.0 * up,
            x.1 + through.1 * along + square.1 * up,
        )
    };
    let shift_m = (radius + lead_m * cos) / sin - radius;
    let back = (shift_m + radius) * cos + lead_m * sin;
    let centre = at(shift_m + radius, lead_m);
    let node = at(shift_m, 0.0);
    let arc_end = at(shift_m, lead_m);
    let leaves_at = (x.0 + arm.0 * back, x.1 + arm.1 * back);
    if ![
        centre.0,
        centre.1,
        node.0,
        node.1,
        arc_end.0,
        arc_end.1,
        leaves_at.0,
        leaves_at.1,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return None;
    }
    let from = (leaves_at.1 - centre.1).atan2(leaves_at.0 - centre.0);
    let to = (arc_end.1 - centre.1).atan2(arc_end.0 - centre.0);
    let mut turn = to - from;
    while turn > std::f64::consts::PI {
        turn -= std::f64::consts::TAU;
    }
    while turn <= -std::f64::consts::PI {
        turn += std::f64::consts::TAU;
    }
    let total = radius * turn.abs();
    let mut arc: Vec<Point> = arc_distances(total)
        .into_iter()
        .map(|d| {
            let a = from + turn * (d / total);
            (centre.0 + radius * a.cos(), centre.1 + radius * a.sin())
        })
        .collect();
    // the ends are the points themselves, not their sampled neighbours
    if let Some(first) = arc.first_mut() {
        *first = leaves_at;
    }
    if let Some(last) = arc.last_mut() {
        *last = arc_end;
    }
    if lead_m > 0.0 {
        arc.push(node);
    }
    Some(Fillet {
        node,
        leaves_at,
        arc,
        lead_m,
        shift_m,
    })
}

/// The sampled end of a side road moved so that its first point goes by `d0` and its last by `d1` (the offset
/// fades in along the arc; the lead-in, the last point when `lead` is set, moves whole with the end).
fn blend_arc(arc: &[Point], lead: bool, d0: Point, d1: Point) -> Vec<Point> {
    let arc_len = arc.len() - usize::from(lead && arc.len() > 1);
    let mut cum = vec![0.0];
    for w in arc.iter().take(arc_len).collect::<Vec<_>>().windows(2) {
        let (Some(p), Some(q)) = (w.first(), w.get(1)) else {
            continue;
        };
        let last = cum.last().copied().unwrap_or(0.0);
        cum.push(last + (q.0 - p.0).hypot(q.1 - p.1));
    }
    let total = cum.get(arc_len.saturating_sub(1)).copied().unwrap_or(0.0);
    arc.iter()
        .enumerate()
        .map(|(i, p)| {
            let w = if i >= arc_len || total <= 0.0 {
                1.0
            } else {
                cum.get(i).copied().unwrap_or(total) / total
            };
            (
                p.0 + d0.0 * (1.0 - w) + d1.0 * w,
                p.1 + d0.1 * (1.0 - w) + d1.1 * w,
            )
        })
        .collect()
}

/// A side road whose end was bent to meet a through road square.
#[derive(Debug, Clone, PartialEq)]
pub struct SquaredJoin {
    /// The id of the side road.
    pub stretch: String,
    /// The id of the through road's stretch the node moved onto.
    pub onto: String,
    /// The angle between the two roads before, in degrees (0 to 90).
    pub angle_deg: f64,
    /// How far the node moved along the through road, in metres.
    pub shift_m: f64,
    /// The new node, in map metres.
    pub at: Point,
}

/// A side road that meets a through road at a flat angle and was left as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct NotSquared {
    /// The id of the side road.
    pub stretch: String,
    /// The angle between the two roads, in degrees (0 to 90).
    pub angle_deg: f64,
    /// Why it stays: `through_not_straight` (the through road bends by [`SQUARE_THROUGH_MAX_DEG`] or more, or is
    /// not straight where the arc ends), `fixed_roads` (a held, bridge, tunnel or roundabout stretch would have
    /// to change), `no_arc` (the family has no arc piece), `too_far` (the node would move more than
    /// [`SQUARE_SHIFT_MAX_M`]), `too_short` (the side road is shorter than the bend needs, or the through stretch behind the new node is shorter
    /// than half a junction piece), `side_not_straight` (it
    /// does not run straight to where the bend starts), `junction_near` (the new node would be within
    /// 12.5 m of another junction or a deck end), `would_cross` (the arc would cross a third road)
    /// or `loop` (two of the arms are one stretch).
    pub reason: &'static str,
    /// The node, in map metres.
    pub at: Point,
}

/// A stretch end at a node.
type Arm = (usize, bool);

/// What became of one node.
enum Verdict {
    /// Not a candidate.
    Skip,
    /// A candidate that stays as it is.
    Kept(NotSquared),
    /// The graph with the node squared.
    Done(Box<RoadGraph>, SquaredJoin),
}

/// The stretch ends of the graph at `node` (`crossing_stretches`: the stretches that reach it).
fn arms_at(graph: &RoadGraph, node: i64, crossing_stretches: &[usize]) -> Vec<Arm> {
    let mut arms = Vec::new();
    for &i in crossing_stretches {
        if let Some(s) = graph.stretches.get(i) {
            if s.start == node {
                arms.push((i, true));
            }
            if s.end == node {
                arms.push((i, false));
            }
        }
    }
    arms
}

/// The line of the stretch end seen from its node outwards.
fn line_out(graph: &RoadGraph, arm: Arm) -> Option<Vec<Point>> {
    let s = graph.stretches.get(arm.0)?;
    let mut line = s.points.clone();
    if !arm.1 {
        line.reverse();
    }
    Some(line)
}

/// The distance of `p` from the line through `from` along the unit `dir`.
fn off_line(p: Point, from: Point, dir: Point) -> f64 {
    ((p.0 - from.0) * dir.1 - (p.1 - from.1) * dir.0).abs()
}

/// Whether the first `reach` metres of `line` stay within [`STRAIGHT_TOL_M`] of the line from `from` along `dir`.
fn runs_straight(line: &[Point], from: Point, dir: Point, reach: f64) -> bool {
    let end = slice_points(line, 0.0, reach);
    end.iter()
        .all(|&p| off_line(p, from, dir) <= STRAIGHT_TOL_M)
}

/// The nodes that are the end of a bridge or a tunnel.
fn deck_nodes(graph: &RoadGraph) -> BTreeSet<i64> {
    graph
        .stretches
        .iter()
        .filter(|s| s.bridge || s.tunnel)
        .flat_map(|s| [s.start, s.end])
        .collect()
}

/// Whether the stretch may not be changed by a clean-up step.
fn is_fixed(s: &Stretch) -> bool {
    s.held || s.bridge || s.tunnel || s.roundabout
}

/// The new line of a stretch end, given from the node outwards, in the stored direction of the stretch. The far end
/// stays where it was, exactly.
fn with_line_out(s: &Stretch, at_start: bool, mut out: Vec<Point>) -> Stretch {
    let before = polyline_length(&s.points);
    let mut s = s.clone();
    // the far end is not touched, not even by a rounding error
    let far = if at_start {
        s.points.last().copied()
    } else {
        s.points.first().copied()
    };
    if let (Some(far), Some(last)) = (far, out.last_mut()) {
        *last = far;
    }
    if !at_start {
        out.reverse();
    }
    s.points = out;
    s.rescaled(before)
}

/// Squares the node `node` if it is a candidate. `pairs` are the arms that continue each other, from the graph
/// at the start of the round (a squared node changes lines, never which stretch ends where).
#[expect(
    clippy::too_many_lines,
    reason = "one decision, the checks in the order of the specification"
)]
fn consider(
    graph: &RoadGraph,
    pairs: &std::collections::BTreeMap<Arm, Arm>,
    crossing: (i64, &[usize]),
    radius: &dyn Fn(Family) -> Option<f64>,
) -> Verdict {
    let (node, stretches) = crossing;
    let arms = arms_at(graph, node, stretches);
    if arms.len() != 3 {
        return Verdict::Skip;
    }
    let Some((a, b)) = arms.iter().find_map(|&a| {
        pairs
            .get(&a)
            .copied()
            .filter(|b| arms.contains(b) && a < *b)
            .map(|b| (a, b))
    }) else {
        return Verdict::Skip;
    };
    let Some(&side) = arms.iter().find(|&&x| x != a && x != b) else {
        return Verdict::Skip;
    };
    let (Some(line_a), Some(line_b), Some(line_s)) = (
        line_out(graph, a),
        line_out(graph, b),
        line_out(graph, side),
    ) else {
        return Verdict::Skip;
    };
    let Some(angles) = junction_angles(&line_a, &line_b, &[&line_s]) else {
        return Verdict::Skip;
    };
    let Some(&arm_deg) = angles.arm_deg.first() else {
        return Verdict::Skip;
    };
    if (T_ARM_MIN_DEG..=T_ARM_MAX_DEG).contains(&arm_deg) {
        return Verdict::Skip;
    }
    let (Some(sa), Some(sb), Some(ss)) = (
        graph.stretches.get(a.0),
        graph.stretches.get(b.0),
        graph.stretches.get(side.0),
    ) else {
        return Verdict::Skip;
    };
    // the side road must be of the same or a lower rank than the through road, which counts by its better arm: the two
    // are of one family, but one of them may be a street made small
    if stretch_rank(ss) < stretch_rank(sa).min(stretch_rank(sb)) {
        return Verdict::Skip;
    }
    let at = line_a.first().copied().unwrap_or_default();
    // the arm leans towards b if it leaves within 90 degrees of the axis from a to b, else towards a
    let (lean, other, lean_line, other_line) = if arm_deg <= 90.0 {
        (b, a, &line_b, &line_a)
    } else {
        (a, b, &line_a, &line_b)
    };
    let (Some(back), Some(ahead), Some(far)) = (
        reach_point(other_line, T_BEND_REACH_M),
        reach_point(lean_line, T_BEND_REACH_M),
        reach_point(&line_s, T_ARM_REACH_M),
    ) else {
        return Verdict::Skip;
    };
    let (Some(axis), Some(arm)) = (
        unit((ahead.0 - back.0, ahead.1 - back.1)),
        heading_between(at, far).map(|h| (h.cos(), h.sin())),
    ) else {
        return Verdict::Skip;
    };
    let angle_deg = if arm_deg <= 90.0 {
        arm_deg
    } else {
        180.0 - arm_deg
    };
    let kept = |reason: &'static str| {
        Verdict::Kept(NotSquared {
            stretch: ss.id.clone(),
            angle_deg,
            reason,
            at,
        })
    };
    if a.0 == b.0 || a.0 == side.0 || b.0 == side.0 {
        return kept("loop");
    }
    if angles.bend_deg >= SQUARE_THROUGH_MAX_DEG {
        return kept("through_not_straight");
    }
    if [sa, sb, ss].into_iter().any(is_fixed) {
        return kept("fixed_roads");
    }
    let Some(r) = radius(ss.family).filter(|r| r.is_finite() && *r > 0.0) else {
        return kept("no_arc");
    };
    let Some(f) = fillet(at, axis, arm, r) else {
        return kept("too_far");
    };
    if f.shift_m > SQUARE_SHIFT_MAX_M {
        return kept("too_far");
    }
    let to_bend = (f.leaves_at.0 - at.0).hypot(f.leaves_at.1 - at.1);
    if polyline_length(&line_s) < to_bend {
        return kept("too_short");
    }
    if !runs_straight(&line_s, at, arm, to_bend) {
        return kept("side_not_straight");
    }
    if !runs_straight(lean_line, at, axis, f.shift_m + r) {
        return kept("through_not_straight");
    }
    let lean_len = polyline_length(lean_line);
    let decks = deck_nodes(graph);
    let near = graph.crossings.iter().any(|c| {
        c.node != node
            && (c.stretches.len() >= 3 || decks.contains(&c.node))
            && (c.point.0 - f.node.0).hypot(c.point.1 - f.node.1) < JUNCTION_SPACING_M
    });
    if near {
        return kept("junction_near");
    }
    // the through stretch behind the new node has to hold the T piece's half length
    if lean_len - f.shift_m < JUNCTION_SPACING_M / 2.0 {
        return kept("too_short");
    }
    // the node is on the through road's own line, `shift_m` along it; the arc moves with it
    let cut = slice_points(lean_line, f.shift_m, lean_len);
    let Some(&node_at) = cut.first() else {
        return Verdict::Skip;
    };
    // the arc starts where the side road's own line is `to_bend` out, not on the ideal line beside it
    let side_len = polyline_length(&line_s);
    let rest = slice_points(&line_s, to_bend, side_len);
    let Some(&tangent_at) = rest.first() else {
        return Verdict::Skip;
    };
    let mut arc = blend_arc(
        &f.arc,
        f.lead_m > 0.0,
        (tangent_at.0 - f.leaves_at.0, tangent_at.1 - f.leaves_at.1),
        (node_at.0 - f.node.0, node_at.1 - f.node.1),
    );
    if let Some(first) = arc.first_mut() {
        *first = tangent_at;
    }
    let (lo, hi) = bounds(&arc);
    let crosses = graph.stretches.iter().enumerate().any(|(i, o)| {
        if [a.0, b.0, side.0].contains(&i) {
            return false;
        }
        let (olo, ohi) = bounds(&o.points);
        olo.0 <= hi.0 + 1.0
            && ohi.0 >= lo.0 - 1.0
            && olo.1 <= hi.1 + 1.0
            && ohi.1 >= lo.1 - 1.0
            && !line_crossings(&arc, &o.points).is_empty()
    });
    if crosses {
        return kept("would_cross");
    }
    // the new lines
    let mut new_side: Vec<Point> = arc.iter().rev().copied().collect();
    new_side.extend(rest.into_iter().skip(1));
    // the through road keeps every point: the cut at the node only splits its line there
    let new_lean = cut;
    let mut new_other: Vec<Point> = slice_points(lean_line, 0.0, f.shift_m)
        .into_iter()
        .rev()
        .collect();
    new_other.extend(other_line.iter().copied().skip(1));
    let Some(lean_stretch) = graph.stretches.get(lean.0) else {
        return Verdict::Skip;
    };
    let Some(other_stretch) = graph.stretches.get(other.0) else {
        return Verdict::Skip;
    };
    let mut next = graph.clone();
    for (arm, stretch, line) in [
        (side, ss, new_side),
        (lean, lean_stretch, new_lean),
        (other, other_stretch, new_other),
    ] {
        if let Some(slot) = next.stretches.get_mut(arm.0) {
            *slot = with_line_out(stretch, arm.1, line);
        }
    }
    next.crossings = crossings_of(&next.stretches);
    let join = SquaredJoin {
        stretch: ss.id.clone(),
        onto: lean_stretch.id.clone(),
        angle_deg,
        shift_m: f.shift_m,
        at: node_at,
    };
    Verdict::Done(Box::new(next), join)
}

/// How often the nodes are looked at again: squaring a node moves its junction away from the next, which may then
/// have room.
pub const SQUARE_ROUNDS: usize = 3;

/// Bends the end of every side road that meets a through road at a flat angle so that it meets it square (see the
/// module). `radius` is the radius of the tightest arc piece of a family, in metres, `None` for a family without
/// an arc. The node of the junction slides along the through road; no stretch is added or dropped, so the
/// connected components stay as they are. Each node is decided on a copy of the graph and taken over whole. The
/// nodes are looked at again, up to [`SQUARE_ROUNDS`] times, while a round squares one: moving a junction away can
/// make room for the next. The refusals are those of the last round.
#[must_use]
pub fn square_joins(
    graph: &RoadGraph,
    radius: &dyn Fn(Family) -> Option<f64>,
) -> (RoadGraph, Vec<SquaredJoin>, Vec<NotSquared>) {
    let mut now = graph.clone();
    let mut done = Vec::new();
    let mut kept = Vec::new();
    for _ in 0..SQUARE_ROUNDS {
        let pairs = through_arms(&now);
        let nodes = now.crossings.clone();
        let before = done.len();
        kept.clear();
        for c in &nodes {
            // squaring a node moves no other node, so the stretches at a node are those of the round's start
            match consider(&now, &pairs, (c.node, &c.stretches), radius) {
                Verdict::Skip => {}
                Verdict::Kept(n) => kept.push(n),
                Verdict::Done(next, join) => {
                    now = *next;
                    done.push(join);
                }
            }
        }
        if done.len() == before {
            break;
        }
    }
    (now, done, kept)
}
