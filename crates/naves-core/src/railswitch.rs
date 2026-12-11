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
/// part of the turnout it holds and [`MARGIN_M`].
pub(crate) fn place_turnout(
    catalog: &PieceCatalog,
    set: Family,
    switch: &Switch,
    from_toe: bool,
    arrival: Pose,
    holders: [f64; 2],
) -> Option<Turnout> {
    let part = if switch.right {
        RailPart::TurnoutR
    } else {
        RailPart::TurnoutL
    };
    let piece = catalog
        .rail(set)
        .iter()
        .find(|p| p.part == part && p.ports.len() == 3)?;
    let [toe, heel, branch] = <[Pose; 3]>::try_from(piece.ports.as_slice()).ok()?;
    let through_m = (heel.x - toe.x).hypot(heel.y - toe.y);
    let branch_angle = wrap(branch.heading - toe.heading).abs();
    if !(through_m.is_finite() && through_m > 1.0 && branch_angle > 1e-3) {
        return None;
    }
    if switch.angle < ANGLE_MIN_RATIO * branch_angle
        || switch.angle > ANGLE_MAX_RATIO * branch_angle
    {
        return None;
    }
    // the diverging stretch loses what lies between the arriving port and the branch end along the line, if it is ahead
    let arriving_port = if from_toe { toe } else { heel };
    let branch_ahead = (branch.y - arriving_port.y).abs().max(0.0);
    let [other_through, diverging] = holders;
    let ahead = if from_toe { branch_ahead } else { 0.0 };
    if other_through < through_m + MARGIN_M || diverging < ahead + MARGIN_M {
        return None;
    }
    // the heading the line has where the switch geometry says it flows
    let along = switch.direction.0.atan2(switch.direction.1);
    let expected = if from_toe { along } else { wrap(along + PI) };
    if wrap(arrival.heading - expected).abs().to_degrees() > HEADING_TOLERANCE_DEG {
        return None;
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
    Some(Turnout {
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

/// The length of the stretch `index` in metres, 0 where there is none.
pub(crate) fn length_of(stretches: &[Stretch], index: usize) -> f64 {
    stretches
        .get(index)
        .map_or(0.0, |s| polyline_length(&s.points))
}
