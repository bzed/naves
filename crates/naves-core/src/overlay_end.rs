// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The end of a road that stops under another road where the two meet without a junction piece (the overlay rule,
//! `docs/research/2026-11-10-road-alignment.md` §9.2 and §11.6).
//!
//! Such an end is a square cut across the road's own heading. It is hidden when both of its corners lie at least
//! [`END_REACH_M`] inside the other road's edge, measured to the other road's centre line as it runs (so a road
//! that bends at the crossing counts as it bends). [`exposure`] says how far an end misses that.

use crate::lot::segment_distance;
use crate::roadfit::Pose;

/// How far inside the other road's edge both corners of an end have to lie: the edges of the road models slope
/// down to the ground, and an end at the nominal edge shows its cut face.
pub const END_REACH_M: f64 = 1.0;

/// The default depth of an end: this far inside the other road's edge (but see [`default_depth`]).
pub const SIDE_OVERLAP_M: f64 = 2.0;

/// The end of a road under another one is at least this far from the crossing, along its own line.
pub const MIN_UNDER_M: f64 = 0.1;

/// The steps in which the depth of an end is tried (see [`candidate_depths`]).
pub const DEPTH_STEP_M: f64 = 0.5;

/// The search for the depth of an end stops after this many candidates in a row that did not expose the end
/// less than the best so far (the best is kept).
pub const STALL_TRIES: usize = 3;

/// An end that shows by more than this is reported.
pub const SHOWS_TOLERATED_M: f64 = 0.1;

/// The road an end lies under.
#[derive(Debug, Clone, PartialEq)]
pub struct EndUnder {
    /// Its centre line near the crossing, in map metres.
    pub top: Vec<(f64, f64)>,
    /// Its half width.
    pub top_half: f64,
}

/// The default distance of an end from the crossing under a road of half width `top_half`: [`SIDE_OVERLAP_M`]
/// inside its edge, but not nearer to the centre line than half of `top_half`.
#[must_use]
pub fn default_depth(top_half: f64) -> f64 {
    (top_half - SIDE_OVERLAP_M).max(top_half / 2.0)
}

/// The distances from the crossing at which an end under a road of half width `top_half` is tried, in order:
/// [`default_depth`] first, then from [`END_REACH_M`] inside the edge down to [`MIN_UNDER_M`] in steps of
/// [`DEPTH_STEP_M`]. Never empty, no value twice.
#[must_use]
pub fn candidate_depths(top_half: f64) -> Vec<f64> {
    if !top_half.is_finite() || top_half <= 0.0 {
        return vec![MIN_UNDER_M];
    }
    let mut out = vec![default_depth(top_half).max(MIN_UNDER_M)];
    let mut push = |d: f64| {
        if !out.iter().any(|x| (x - d).abs() < 1e-9) {
            out.push(d);
        }
    };
    let mut d = (top_half - END_REACH_M).max(MIN_UNDER_M);
    while d > MIN_UNDER_M + 1e-9 {
        push(d);
        d -= DEPTH_STEP_M;
    }
    push(MIN_UNDER_M);
    out
}

/// The distance of `p` from the polyline `line`, or `None` for a line of fewer than two points.
fn distance_to(p: (f64, f64), line: &[(f64, f64)]) -> Option<f64> {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(segment_distance(p, *a, *b)),
            _ => None,
        })
        .min_by(f64::total_cmp)
}

/// How far the square end `end` of a road of half width `lower_half` shows beyond the band in which it is hidden
/// under the road `under`: the larger of the two corners' distances past `max(top_half − END_REACH_M,
/// top_half / 2)` from the other road's centre line, 0 when both lie within it. Infinite for input that is not
/// finite and for a centre line of fewer than two points.
#[must_use]
pub fn exposure(end: Pose, lower_half: f64, under: &EndUnder) -> f64 {
    let finite = [end.x, end.y, end.heading, lower_half, under.top_half]
        .iter()
        .all(|v| v.is_finite());
    if !finite || under.top.len() < 2 {
        return f64::INFINITY;
    }
    let limit = (under.top_half - END_REACH_M).max(under.top_half / 2.0);
    let (nx, ny) = (end.heading.cos(), -end.heading.sin());
    let mut worst = 0.0_f64;
    for side in [1.0, -1.0] {
        let corner = (
            end.x + side * lower_half * nx,
            end.y + side * lower_half * ny,
        );
        match distance_to(corner, &under.top) {
            Some(d) if d.is_finite() => worst = worst.max(d - limit),
            _ => return f64::INFINITY,
        }
    }
    worst
}

/// The most a square end of a road of half width `lower_half` that lies under the road `under` can show:
/// `top_half + lower_half`. An end that shows more does not lie under that road at all.
#[must_use]
pub fn exposure_cap(lower_half: f64, under: &EndUnder) -> f64 {
    under.top_half + lower_half
}

/// How far the centre of the end `end` lies from the edge of the road `under`, on whichever side: its centre
/// line's distance less `top_half`, never negative. The ends this is used for lie on the near side of the road
/// (the line they follow is cut short of it), so it is how far they stop short. Infinite for input that is not finite and for a centre line of fewer than two points.
#[must_use]
pub fn shortfall(end: Pose, under: &EndUnder) -> f64 {
    if !(end.x.is_finite() && end.y.is_finite() && under.top_half.is_finite()) {
        return f64::INFINITY;
    }
    match distance_to((end.x, end.y), &under.top) {
        Some(d) if d.is_finite() => (d - under.top_half).max(0.0),
        _ => f64::INFINITY,
    }
}

/// The angle in degrees, 0 to 90, between the heading of `end` and the segment of the other road's centre line
/// nearest to it. 0 for a centre line of fewer than two points.
#[must_use]
pub fn meeting_angle_deg(end: Pose, under: &EndUnder) -> f64 {
    let p = (end.x, end.y);
    let nearest = under
        .top
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((segment_distance(p, *a, *b), *a, *b)),
            _ => None,
        })
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let Some((_, a, b)) = nearest else {
        return 0.0;
    };
    let along = (b.0 - a.0).atan2(b.1 - a.1);
    let diff = (end.heading - along).rem_euclid(std::f64::consts::PI);
    let deg = diff.to_degrees();
    if deg > 90.0 { 180.0 - deg } else { deg }
}
