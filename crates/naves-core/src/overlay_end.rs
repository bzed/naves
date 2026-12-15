// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The end of a road that stops under another road where the two meet without a junction piece (the overlay rule,
//! `docs/research/2026-11-10-road-alignment.md` §9.2 and §11.6).
//!
//! Such an end is a square cut across the road's own heading. It is hidden when both of its corners lie at least
//! [`END_REACH_M`] inside the other road's edge, measured to the other road's centre line as it runs (so a road
//! that bends at the crossing counts as it bends). [`exposure`] says how far an end misses that.
//!
//! The end is cut at the depth that shows least. [`best_line_depth`] sweeps the depths on the road's own line first
//! (cheap, without fitting anything); the end of a part is then fitted at that depth and at the depths next to it,
//! and the fit whose end shows least wins ([`fit_depths`] gives the order). Plenty of depths hide an end, so of the
//! depths that show the same the one nearest [`default_depth`] wins: an end that the default depth already hides is
//! left where it is, and the search only moves an end that shows there. The coarse [`candidate_depths`] are always
//! among the depths tried, so the search never leaves an end worse than the fixed order it replaces.

use std::cmp::Ordering;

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

/// The steps in which the depths on the road's own line are swept before anything is fitted
/// (see [`best_line_depth`]).
pub const FINE_DEPTH_STEP_M: f64 = 0.1;

/// The steps in which the depths either side of the best one are tried with a fit (see [`fit_depths`]).
pub const RETRY_DEPTH_STEP_M: f64 = 0.25;

/// How far either side of the best depth a fit is tried (see [`fit_depths`]). Task 0 measured how far the end of a
/// fit lands from the cut it was fitted to: p50 1.14 m, p90 2.32 m, so this reaches past nine fits in ten.
pub const RETRY_DEPTH_REACH_M: f64 = 3.0;

/// Two depths nearer than this are the same depth (see [`fit_depths`]).
const SAME_DEPTH_M: f64 = 0.05;

/// The most depths [`fit_depths`] names, so that the fits one end costs stay bounded: two fits per depth, a free
/// one and one closed onto the cut, so at most 30 fits an end.
pub const MAX_FIT_DEPTHS: usize = 15;

/// No road is half as wide as this, nor is a part that ends under one longer along its own line: a `max_depth`
/// above it is cut down to it, so that a nonsensical bound cannot make a search sweep for ever.
const MAX_SEARCH_DEPTH_M: f64 = 100.0;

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

/// Of two candidate ends `(how far it shows, its depth from the crossing)`, the better one: the one that shows
/// less, and of two that show the same, the one whose depth is nearer `target` (the depth the end is placed at when
/// nothing is searched, see [`default_depth`]), the earlier one of two that are equally near.
fn preferred(a: (f64, f64), b: (f64, f64), target: f64) -> (f64, f64) {
    match a.0.total_cmp(&b.0) {
        Ordering::Less => a,
        Ordering::Greater => b,
        Ordering::Equal => {
            if (a.1 - target).abs() <= (b.1 - target).abs() {
                a
            } else {
                b
            }
        }
    }
}

/// The depth in [`MIN_UNDER_M`] to `max_depth` at which an end under the road `under` shows least, and how far it
/// shows there, where `pose_at(depth)` is the end that a cut at `depth` gives.
///
/// The range is swept in steps of [`FINE_DEPTH_STEP_M`], and the coarse [`candidate_depths`] of a road of the same
/// half width are measured too, so that the answer is never worse than the fixed order this replaces. The least
/// [`exposure`] wins; of two depths that show the same — and since plenty of depths hide an end, that is the usual
/// case — the one nearest [`default_depth`] of the road above, kept within the range searched, wins: an end the
/// default depth already hides keeps it, and among other depths that hide an end the nearest the default wins. The
/// whole range is swept, because where the road above bends at the crossing the exposure is not monotone in the
/// depth. `None` for a `max_depth` that is not a finite number at or above [`MIN_UNDER_M`], where there is nothing
/// to search.
#[must_use]
pub fn best_line_depth(
    max_depth: f64,
    lower_half: f64,
    under: &EndUnder,
    pose_at: impl Fn(f64) -> Pose,
) -> Option<(f64, f64)> {
    let most = max_depth.min(MAX_SEARCH_DEPTH_M);
    if !max_depth.is_finite() || most < MIN_UNDER_M {
        return None;
    }
    let default = default_depth(under.top_half);
    let target = if default.is_finite() {
        default.clamp(MIN_UNDER_M, most)
    } else {
        MIN_UNDER_M
    };
    // (how far it shows, the depth), starting from an end nothing can hide less than
    let mut best = (f64::INFINITY, MIN_UNDER_M);
    let mut depth = MIN_UNDER_M;
    loop {
        best = preferred(
            best,
            (exposure(pose_at(depth), lower_half, under), depth),
            target,
        );
        if depth >= most - 1e-9 {
            break;
        }
        depth = (depth + FINE_DEPTH_STEP_M).min(most);
    }
    for coarse in candidate_depths(under.top_half) {
        if coarse > most + 1e-9 {
            continue;
        }
        best = preferred(
            best,
            (exposure(pose_at(coarse), lower_half, under), coarse),
            target,
        );
    }
    Some((best.1, best.0))
}

/// The depths at which the end of a part under the road `under` is tried with a fit, in the order to try them:
/// `best` (the depth [`best_line_depth`] found) first, then the coarse [`candidate_depths`] the search replaces
/// (so that a fit can never come out worse than the fixed order did), then the depths nearest to `best` in steps of
/// [`RETRY_DEPTH_STEP_M`] up to [`RETRY_DEPTH_REACH_M`] away. Depths nearer than 0.05 m to one already listed are
/// left out, as are depths outside [`MIN_UNDER_M`] to `max_depth`; a `max_depth` that is not a finite number keeps
/// only [`MIN_UNDER_M`]. At most [`MAX_FIT_DEPTHS`] depths, so that one end costs a bounded number of fits.
#[must_use]
pub fn fit_depths(best: f64, max_depth: f64, under: &EndUnder) -> Vec<f64> {
    let most = if max_depth.is_finite() {
        max_depth.min(MAX_SEARCH_DEPTH_M)
    } else {
        MIN_UNDER_M
    };
    let mut out: Vec<f64> = Vec::new();
    let mut push = |d: f64| {
        if d.is_finite()
            && (MIN_UNDER_M - 1e-9..=most + 1e-9).contains(&d)
            && !out.iter().any(|x| (x - d).abs() < SAME_DEPTH_M)
        {
            out.push(d);
        }
    };
    push(best);
    for coarse in candidate_depths(under.top_half) {
        push(coarse);
    }
    let mut away = RETRY_DEPTH_STEP_M;
    while away <= RETRY_DEPTH_REACH_M + 1e-9 {
        push(best - away);
        push(best + away);
        away += RETRY_DEPTH_STEP_M;
    }
    out.truncate(MAX_FIT_DEPTHS);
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
