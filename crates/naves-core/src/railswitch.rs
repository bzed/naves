// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Turnouts at the switches of a railway (spec 5.2, design call 6).
//!
//! A **switch** is a node where exactly three rail stretches meet, tagged `railway=switch` or not (an untagged
//! three-way node is treated as one: the data has no other reading of it). Of the three, the two that lie closest to a
//! straight line through the node are the **through** pair and the third is the **diverging** stretch. The through
//! stretch that is on the side the diverging one leaves to is the **heel** side, the other is the **toe** side (the
//! single side of the turnout). The branch is to the right of the direction from toe to heel when the diverging
//! stretch's direction lies right of it (`Rail_TrackE_TurnOutR`), else to the left (`Rail_TrackE_TurnOutL`).
//!
//! Where the turnout stands is decided by whichever stretch of the through pair the track fitting reaches first: the
//! turnout starts where that stretch ends (its toe at the end of a stretch that arrives from the toe side, its heel
//! end at the end of one that arrives from the heel side), so there is no kink; the turnout then lies on the far side
//! of the node and the stretches after it start at its ports (the through route, the branch end), trimmed to begin
//! there. A switch that does not fit a turnout stays plain track.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use crate::catalog::{Family, PieceCatalog, RailPart};
use crate::roadfit::{FitPiece, Pose};
use crate::roadnet::{Stretch, polyline_length};

/// How far from the node the direction of a stretch is measured, in map metres.
const PROBE_M: f64 = 20.0;
/// The two stretches of the through pair are at least this far from each other's direction, in degrees (180 is a
/// straight line).
const THROUGH_MIN_DEG: f64 = 150.0;
/// The diverging stretch may leave at this fraction of the turnout's branch angle at least ...
const ANGLE_MIN_RATIO: f64 = 0.4;
/// ... and at this multiple of it at most.
const ANGLE_MAX_RATIO: f64 = 2.0;
/// The stretch that arrives may be this many degrees off the direction the switch geometry gives it.
const HEADING_TOLERANCE_DEG: f64 = 30.0;
/// What a stretch has to keep beyond the turnout's length so that track can follow it, in metres.
const MARGIN_M: f64 = 3.0;

/// One end of a stretch at a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EndAt {
    /// The stretch, an index into the stretches.
    pub stretch: usize,
    /// Whether the node is the stretch's last point.
    pub at_end: bool,
}

/// A node where three rail stretches meet, read as a switch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Switch {
    /// The single side of the turnout.
    pub toe: EndAt,
    /// The through stretch on the diverging side.
    pub heel: EndAt,
    /// The diverging stretch.
    pub diverging: EndAt,
    /// Whether the branch leaves to the right of the direction from toe to heel.
    pub right: bool,
    /// The direction from toe to heel as a unit vector (east, north).
    pub direction: (f64, f64),
    /// The angle between the diverging stretch and `direction`, in radians.
    pub angle: f64,
}

/// A turnout placed at a switch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Turnout {
    /// The piece as the last of the stretch that arrives.
    pub piece: FitPiece,
    /// Where the through route leaves the turnout, with the heading of the line: where the next stretch of the line
    /// starts.
    pub exit: Pose,
    /// The branch end with the heading it leaves in (an estimate: the model's branch end tangent is not known).
    pub branch: Pose,
}

fn wrap(a: f64) -> f64 {
    let r = a.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}

/// A vector rotated clockwise by `theta` (model x across, z along, to the world).
fn rotate(dx: f64, dz: f64, theta: f64) -> (f64, f64) {
    let (s, c) = theta.sin_cos();
    (dx * c + dz * s, -dx * s + dz * c)
}

/// The unit direction in which the stretch leaves the node at its `at_end`, measured over [`PROBE_M`].
fn leaving(stretch: &Stretch, at_end: bool) -> Option<(f64, f64)> {
    let points: Vec<(f64, f64)> = if at_end {
        stretch.points.iter().rev().copied().collect()
    } else {
        stretch.points.clone()
    };
    let origin = *points.first()?;
    let mut run = 0.0;
    let mut far = origin;
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !length.is_finite() {
            return None;
        }
        if run + length >= PROBE_M && length > 0.0 {
            let t = (PROBE_M - run) / length;
            far = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
            break;
        }
        run += length;
        far = *b;
    }
    let v = (far.0 - origin.0, far.1 - origin.1);
    let norm = v.0.hypot(v.1);
    (norm > 1e-6 && norm.is_finite()).then_some((v.0 / norm, v.1 / norm))
}

fn angle_between(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0).acos()
}

/// The switches among the nodes of `at_node` (the stretches that end at each node, with whether it is their last
/// point): nodes where three different stretches meet, none of them in `skipped`, a bridge or a tunnel. A node
/// whose three stretches do not make a through pair and a diverging one (no two lie within [`THROUGH_MIN_DEG`] of a
/// straight line, or the diverging one leaves on no side of the heel) is no switch.
pub(crate) fn find_switches(
    stretches: &[Stretch],
    at_node: &BTreeMap<i64, Vec<(usize, bool)>>,
    skipped: &[bool],
) -> BTreeMap<i64, Switch> {
    let mut out = BTreeMap::new();
    for (&node, ends) in at_node {
        let [a, b, c] = ends.as_slice() else { continue };
        let (a, b, c) = (*a, *b, *c);
        let ends = [a, b, c].map(|(stretch, at_end)| EndAt { stretch, at_end });
        let plain = |e: &EndAt| {
            stretches
                .get(e.stretch)
                .is_some_and(|s| !s.bridge && !s.tunnel)
                && skipped.get(e.stretch) == Some(&false)
        };
        if node == crate::roadnet::NO_NODE
            || !ends.iter().all(plain)
            || a.0 == b.0
            || a.0 == c.0
            || b.0 == c.0
        {
            continue;
        }
        let dir_of = |e: &EndAt| stretches.get(e.stretch).and_then(|s| leaving(s, e.at_end));
        let [Some(d0), Some(d1), Some(d2)] = ends.map(|e| dir_of(&e)) else {
            continue;
        };
        let [e0, e1, e2] = ends;
        if let Some(switch) = classify([(e0, d0), (e1, d1), (e2, d2)]) {
            out.insert(node, switch);
        }
    }
    out
}

/// The switch the three ends with their directions leaving the node make, `None` when they make none.
type Arm = (EndAt, (f64, f64));

fn classify(ends: [Arm; 3]) -> Option<Switch> {
    let [first, second, third] = ends;
    // the through pair: the two whose directions are farthest apart (the first of equals)
    let mut best: Option<(Arm, Arm, Arm, f64)> = None;
    for (one, two, other) in [
        (first, second, third),
        (first, third, second),
        (second, third, first),
    ] {
        let angle = angle_between(one.1, two.1);
        if best.is_none_or(|(_, _, _, g)| angle > g + 1e-9) {
            best = Some((one, two, other, angle));
        }
    }
    let (one, two, other, angle) = best?;
    if angle.to_degrees() < THROUGH_MIN_DEG {
        return None;
    }
    // the heel is the through stretch nearer to the diverging one
    let (heel, toe) = if angle_between(one.1, other.1) <= angle_between(two.1, other.1) {
        (one, two)
    } else {
        (two, one)
    };
    let toward = (heel.1.0 - toe.1.0, heel.1.1 - toe.1.1);
    let norm = toward.0.hypot(toward.1);
    if norm < 1e-6 {
        return None;
    }
    let direction = (toward.0 / norm, toward.1 / norm);
    let diverging = angle_between(other.1, direction);
    if diverging >= PI / 2.0 {
        return None;
    }
    Some(Switch {
        toe: toe.0,
        heel: heel.0,
        diverging: other.0,
        // the right-hand side of a direction (east, north) is (north, -east)
        right: other.1.0 * direction.1 - other.1.1 * direction.0 > 0.0,
        direction,
        angle: diverging,
    })
}

/// Places the turnout of `switch` of the set `set` so that the track that arrives at the pose `arrival` (position and
/// heading of the line, from the toe side when `from_toe`, else from the heel side) continues into it. `holders` are the
/// lengths of the other through stretch and of the diverging stretch, the two that lose track to the turnout (the
/// arriving one does not). `None` when the catalog has no turnout of that hand, when the diverging stretch does not leave
/// at about the turnout's branch angle (between [`ANGLE_MIN_RATIO`] and [`ANGLE_MAX_RATIO`] of it), when the arriving
/// track is more than [`HEADING_TOLERANCE_DEG`] off the switch's direction, or when one of the two is shorter than the
/// part of the turnout it holds and [`MARGIN_M`]. The error says which of these it is, for people.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the reasons a turnout is refused, then the pose of each port"
)]
pub(crate) fn place_turnout(
    catalog: &PieceCatalog,
    set: Family,
    switch: &Switch,
    from_toe: bool,
    arrival: Pose,
    holders: [f64; 2],
) -> Result<Turnout, String> {
    let part = if switch.right {
        RailPart::TurnoutR
    } else {
        RailPart::TurnoutL
    };
    let piece = catalog
        .rail(set)
        .iter()
        .find(|p| p.part == part && p.ports.len() == 3)
        .ok_or_else(|| {
            format!(
                "the {} set has no {} turnout",
                if set == Family::RailSmall {
                    "small"
                } else {
                    "standard"
                },
                if switch.right {
                    "right-hand"
                } else {
                    "left-hand"
                }
            )
        })?;
    let [toe, heel, branch] = <[Pose; 3]>::try_from(piece.ports.as_slice())
        .map_err(|_| "the turnout model has no three ports".to_string())?;
    let through_m = (heel.x - toe.x).hypot(heel.y - toe.y);
    let branch_angle = wrap(branch.heading - toe.heading).abs();
    if !(through_m.is_finite() && through_m > 1.0 && branch_angle > 1e-3) {
        return Err("the turnout model has no usable through route".to_string());
    }
    if switch.angle < ANGLE_MIN_RATIO * branch_angle
        || switch.angle > ANGLE_MAX_RATIO * branch_angle
    {
        return Err(format!(
            "the diverging stretch leaves {:.0} degrees off the through line, the turnout's branch {:.0}",
            switch.angle.to_degrees(),
            branch_angle.to_degrees()
        ));
    }
    // the diverging stretch loses what lies between the arriving port and the branch end along the line, if it is ahead
    let arriving_port = if from_toe { toe } else { heel };
    let branch_ahead = (branch.y - arriving_port.y).abs().max(0.0);
    let [other_through, diverging] = holders;
    let ahead = if from_toe { branch_ahead } else { 0.0 };
    if other_through < through_m + MARGIN_M {
        return Err(format!(
            "the through stretch after the switch is {other_through:.1} m long, shorter than the turnout ({through_m:.1} m)"
        ));
    }
    if diverging < ahead + MARGIN_M {
        return Err(format!(
            "the diverging stretch is {diverging:.1} m long, shorter than the part of the turnout it holds ({ahead:.1} m)"
        ));
    }
    // the heading the line has where the switch geometry says it flows
    let along = switch.direction.0.atan2(switch.direction.1);
    let expected = if from_toe { along } else { wrap(along + PI) };
    let off = wrap(arrival.heading - expected).abs().to_degrees();
    if off > HEADING_TOLERANCE_DEG {
        return Err(format!(
            "the track that arrives is {off:.0} degrees off the direction of the switch"
        ));
    }
    // the model's through direction in the world: toe to heel
    let world = if from_toe {
        arrival.heading
    } else {
        wrap(arrival.heading + PI)
    };
    let theta = wrap(world - toe.heading);
    let arriving = if from_toe { toe } else { heel };
    let (ox, oy) = rotate(arriving.x, arriving.y, theta);
    let origin = Pose {
        x: arrival.x - ox,
        y: arrival.y - oy,
        heading: theta,
    };
    let at = |p: Pose, heading: f64| {
        let (dx, dy) = rotate(p.x, p.y, theta);
        Pose {
            x: origin.x + dx,
            y: origin.y + dy,
            heading,
        }
    };
    let toe_world = at(toe, wrap(toe.heading + theta));
    let heel_world = at(heel, wrap(heel.heading + theta));
    let (start, end) = if from_toe {
        (toe_world, heel_world)
    } else {
        (
            Pose {
                heading: wrap(heel_world.heading + PI),
                ..heel_world
            },
            Pose {
                heading: wrap(toe_world.heading + PI),
                ..toe_world
            },
        )
    };
    // the line goes on through with the heading it arrived with: the through route is straight
    let exit = Pose {
        heading: arrival.heading,
        ..if from_toe { heel_world } else { toe_world }
    };
    Ok(Turnout {
        piece: FitPiece {
            model: piece.model.clone(),
            origin,
            start,
            end,
        },
        exit,
        branch: at(branch, wrap(branch.heading + theta)),
    })
}

/// The point of `path` nearest to `at` and the index of the segment it lies on.
fn foot(path: &[(f64, f64)], at: (f64, f64)) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for (i, pair) in path.windows(2).enumerate() {
        let [a, b] = pair else { continue };
        let (point, _) = crate::railgraph::nearest_on_segment(*a, *b, at);
        let gap = (point.0 - at.0).hypot(point.1 - at.1);
        if best.is_none_or(|(g, _)| gap < g) {
            best = Some((gap, i));
        }
    }
    best.map(|(_, i)| i)
}

/// `path` from the position `at` on: `at` first, then the points of the path after the one nearest to `at` (points
/// within half a metre of `at` are dropped).
pub(crate) fn start_at(path: &[(f64, f64)], at: (f64, f64)) -> Vec<(f64, f64)> {
    let mut out = vec![at];
    if let Some(i) = foot(path, at) {
        out.extend(
            path.iter()
                .skip(i + 1)
                .filter(|p| (p.0 - at.0).hypot(p.1 - at.1) > 0.5),
        );
    }
    out
}

/// `path` up to the position `at`: the points before the one nearest to `at`, then `at` (points within half a metre
/// of `at` are dropped; the first point stays).
pub(crate) fn end_at(path: &[(f64, f64)], at: (f64, f64)) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    if let Some(i) = foot(path, at) {
        for (n, p) in path.iter().take(i + 1).enumerate() {
            if n == 0 || (p.0 - at.0).hypot(p.1 - at.1) > 0.5 {
                out.push(*p);
            }
        }
    }
    out.push(at);
    out
}

/// How far ahead of a pose the line it continues is looked for when the line does not leave the pose the way the track
/// does, in metres: tried in turn, the shortest first (a turn of 11 degrees takes two 5 degree arcs, 50 m).
pub(crate) const LEAD_IN_M: [f64; 4] = [30.0, 60.0, 120.0, 240.0];

/// `path` led in from the pose `from`: a smooth curve (a Hermite spline with the heading of the pose at its start and the
/// direction of the line at its end) from the pose to the point of `path` `lead_m` metres beyond the one nearest to the pose,
/// then the rest of `path`. The track that follows it leaves the pose with the pose's heading (no kink) and finds its way
/// onto the line over those `lead_m` metres, where a straight lead from the pose to the next point of the line cannot be
/// followed by track that has to keep the pose's heading. `None` where the pose is too near the end of `path` (within 2 m) to
/// lead in, where the end of the lead is within 1 m of the pose, or where the line leaves the pose more than 90 degrees off
/// its heading.
#[cfg(test)]
pub(crate) fn lead_in(path: &[(f64, f64)], from: Pose, lead_m: f64) -> Option<Vec<(f64, f64)>> {
    lead_in_with_length(path, from, lead_m).map(|(led, _)| led)
}

/// [`lead_in`] and the length of the lead along the curve, in metres: where the rest of `path` begins.
#[expect(
    clippy::many_single_char_names,
    reason = "the names of a Hermite spline: segment ends a-d, parameter t"
)]
pub(crate) fn lead_in_with_length(
    path: &[(f64, f64)],
    from: Pose,
    lead_m: f64,
) -> Option<(Vec<(f64, f64)>, f64)> {
    let at = (from.x, from.y);
    let i = foot(path, at)?;
    let (a, b) = (*path.get(i)?, *path.get(i + 1)?);
    let (_, t) = crate::railgraph::nearest_on_segment(a, b, at);
    // arc length of each point of the path
    let mut along = Vec::with_capacity(path.len());
    let mut run = 0.0;
    for (k, p) in path.iter().enumerate() {
        if let Some(q) = k.checked_sub(1).and_then(|k| path.get(k)) {
            run += (p.0 - q.0).hypot(p.1 - q.1);
        }
        along.push(run);
    }
    let total = *along.last()?;
    let s_foot = along.get(i)? + t * (b.0 - a.0).hypot(b.1 - a.1);
    if !(total - s_foot > 2.0 && lead_m.is_finite() && lead_m > 0.0) {
        return None;
    }
    let s_end = (s_foot + lead_m).min(total);
    // the segment the end of the lead lies on
    let j = along
        .iter()
        .rposition(|&s| s <= s_end)
        .map(|j| j.min(path.len().saturating_sub(2)))?;
    let (c, d) = (*path.get(j)?, *path.get(j + 1)?);
    let seg = (d.0 - c.0).hypot(d.1 - c.1);
    if seg <= 1e-9 {
        return None;
    }
    let u = (s_end - along.get(j)?) / seg;
    let end = (c.0 + u * (d.0 - c.0), c.1 + u * (d.1 - c.1));
    let tangent = ((d.0 - c.0) / seg, (d.1 - c.1) / seg);
    let chord = (end.0 - at.0).hypot(end.1 - at.1);
    if chord < 1.0 {
        return None;
    }
    let (sin, cos) = from.heading.sin_cos();
    if sin * tangent.0 + cos * tangent.1 < 0.0 {
        return None;
    }
    // a Hermite spline with tangents of the length of the chord: gentle curvature at both ends
    let steps = (chord / 4.0).ceil().max(4.0);
    let mut out = vec![at];
    let mut k = 1.0;
    while k < steps {
        let t = k / steps;
        let (t2, t3) = (t * t, t * t * t);
        let (h00, h10, h01, h11) = (
            2.0 * t3 - 3.0 * t2 + 1.0,
            t3 - 2.0 * t2 + t,
            -2.0 * t3 + 3.0 * t2,
            t3 - t2,
        );
        out.push((
            h00 * at.0 + h10 * sin * chord + h01 * end.0 + h11 * tangent.0 * chord,
            h00 * at.1 + h10 * cos * chord + h01 * end.1 + h11 * tangent.1 * chord,
        ));
        k += 1.0;
    }
    out.push(end);
    let lead_length: f64 = out
        .windows(2)
        .map(|w| match w {
            [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum();
    out.extend(
        path.iter()
            .zip(&along)
            .filter(|(_, s)| **s > s_end + 0.5)
            .map(|(p, _)| *p),
    );
    Some((out, lead_length))
}

/// The length of the stretch `index` in metres, 0 where there is none.
pub(crate) fn length_of(stretches: &[Stretch], index: usize) -> f64 {
    stretches
        .get(index)
        .map_or(0.0, |s| polyline_length(&s.points))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(x: f64, y: f64, heading: f64) -> Pose {
        Pose { x, y, heading }
    }

    #[test]
    fn a_lead_in_leaves_the_pose_with_its_heading_and_meets_the_line_with_the_lines_direction() {
        // a line north along x = 5, a pose 5 m west of it heading north
        let path: Vec<(f64, f64)> = (0..=10).map(|i| (5.0, 10.0 * f64::from(i))).collect();
        let led = lead_in(&path, pose(0.0, 20.0, 0.0), 60.0).unwrap();
        assert_eq!(led.first(), Some(&(0.0, 20.0)));
        // it starts straight on (the heading of the pose) ...
        let (a, b) = (led[0], led[1]);
        assert!((b.0 - a.0).abs() < 0.5 * (b.1 - a.1).abs(), "{a:?} {b:?}");
        // ... reaches the line 60 m beyond the foot of the pose, and the rest of the line follows
        let join = led.iter().position(|p| (p.1 - 80.0).abs() < 1e-6).unwrap();
        assert!((led[join].0 - 5.0).abs() < 1e-6, "{:?}", led[join]);
        assert_eq!(led.last(), Some(&(5.0, 100.0)));
        // the points of the lead are smooth: no step is longer than a few metres
        assert!(
            led.windows(2)
                .all(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) < 12.0)
        );
    }

    #[test]
    fn there_is_no_lead_in_at_the_end_of_the_line_or_against_it() {
        let path = vec![(0.0, 0.0), (0.0, 100.0)];
        // within 2 m of the end
        assert!(lead_in(&path, pose(0.0, 99.0, 0.0), 30.0).is_none());
        // the pose heads against the line
        assert!(lead_in(&path, pose(1.0, 10.0, std::f64::consts::PI), 30.0).is_none());
        // not a number
        assert!(lead_in(&path, pose(0.0, 10.0, 0.0), f64::NAN).is_none());
        // a lead longer than what is left ends at the end of the line
        let led = lead_in(&path, pose(1.0, 50.0, 0.0), 240.0).unwrap();
        assert_eq!(led.last(), Some(&(0.0, 100.0)));
    }
}
