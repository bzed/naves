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

/// Where the maps put the faded edge of an end cap, as a share of the half width of the road it lies on: a study of
/// the official maps has the centre of the faded edge a median 2.1 m past the near edge, which is 0.45 of the half
/// width from the centre line (Livonia ends every one of its 540 road ends on another road with its cap, and 97 % of
/// them lie past the near edge; see `docs/research/2026-11-10-road-alignment.md` §11.6).
pub const CAP_FADE_SHARE: f64 = 0.45;

/// How much keeping the opaque edge of a cap out of the road it ends under counts against the place of its faded edge
/// (see [`cap_miss`]).
const CAP_OPAQUE_WEIGHT: f64 = 4.0;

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

/// How far from the centre line of a road of half width `top_half` the faded edge of an end cap goes:
/// [`CAP_FADE_SHARE`] of it, never past the centre line and never past the near edge. 0 for a half width that is not
/// a positive number.
#[must_use]
pub fn cap_fade_reach(top_half: f64) -> f64 {
    let reach = CAP_FADE_SHARE * top_half;
    if reach.is_finite() && top_half > 0.0 {
        reach.clamp(0.0, top_half)
    } else {
        0.0
    }
}

/// Where the faded edge of an end cap of length `cap_len` lies whose opaque edge is at `join`: `along` is +1 where the
/// cap runs on from the join in the road's direction of travel (the end of a run), -1 where it lies behind it (its
/// start).
#[must_use]
pub fn cap_fade(join: Pose, cap_len: f64, along: f64) -> Pose {
    Pose {
        x: join.x + along * cap_len * join.heading.sin(),
        y: join.y + along * cap_len * join.heading.cos(),
        heading: join.heading,
    }
}

/// How far the faded edge of an end cap that lies at `faded` is from the centre line of the road `under`, or `None`
/// where that cannot be measured.
#[must_use]
pub fn fade_reach(faded: Pose, under: &EndUnder) -> Option<f64> {
    let finite = [faded.x, faded.y, under.top_half]
        .iter()
        .all(|v| v.is_finite());
    if !finite || under.top.len() < 2 {
        return None;
    }
    match distance_to((faded.x, faded.y), &under.top) {
        Some(d) if d.is_finite() => Some(d),
        _ => None,
    }
}

/// The side of the segment `a`-`b` that `p` lies on: the sign of the cross product, 0 on the line itself.
fn side_of(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

/// Whether the faded edge `faded` of a cap whose opaque edge is at `join` lies past the centre line of the road
/// `under`, on the far side from where the road that ends comes from: a cap goes on in its road's direction of travel,
/// so it never crosses that line.
#[must_use]
pub fn past_the_line(join: Pose, faded: Pose, under: &EndUnder) -> bool {
    let nearest = under
        .top
        .windows(2)
        .filter_map(|pair| {
            let [a, b] = pair else { return None };
            let d = segment_distance((faded.x, faded.y), *a, *b);
            d.is_finite().then_some((d, *a, *b))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let Some((_, a, b)) = nearest else {
        return false;
    };
    side_of((join.x, join.y), a, b) * side_of((faded.x, faded.y), a, b) < 0.0
}

/// Whether a cap that ends a road under the road `under` with its opaque edge at `join` and its faded edge at `faded`
/// ends as the maps do: the faded edge lies on that road, between its near edge and its centre line, and not past it.
#[must_use]
pub fn cap_fits(join: Pose, faded: Pose, under: &EndUnder) -> bool {
    if past_the_line(join, faded, under) {
        return false;
    }
    fade_reach(faded, under).is_some_and(|reach| reach > 0.0 && reach <= under.top_half)
}

/// How far the centre of the opaque edge of a cap that is at `join` lies inside the band of the road `under`, 0 where
/// it lies outside it. This is what an end that a cap ends is judged by (`roadplace`: `overlay_end_shows`) and what the
/// search for the cap's place counts against ([`cap_miss`]), and it is measured at the centre only: the maps' caps lie
/// with a corner of their opaque edge on the road they end under at every oblique angle (the corner of a 7 m wide road
/// at 45 degrees is 0.5 m inside the band, see the study in §11.6), what they never do is put the opaque edge's centre
/// on it. The faded edge is meant to lie on that road; the opaque part has to stay off it.
#[must_use]
pub fn join_penetration(join: Pose, under: &EndUnder) -> f64 {
    match fade_reach(join, under) {
        Some(reach) => (under.top_half - reach).max(0.0),
        None => 0.0,
    }
}

/// How far the cap that ends a road under the road `under` misses what the maps do, its opaque edge at `join` and its
/// faded edge at `faded`: the faded edge's distance from [`cap_fade_reach`], and 4 times how far
/// the centre of the opaque edge still lies on the road above ([`join_penetration`]), which the maps keep off it.
///
/// Where the two roads meet at a flat angle the 6.25 m cap is not long enough for both, and the opaque edge wins:
/// below about 15 degrees its faded edge stops short of [`cap_fade_reach`] so that the opaque edge stays at the near
/// edge. The corners of the opaque edge are not weighed here: at a flat angle the corner of a wide road reaches into
/// the band whatever the depth, and that is what `overlay_end_shows` reports instead. Infinite for a cap that cannot be
/// measured and for one whose faded edge went past the centre line of the road above ([`past_the_line`]).
#[must_use]
pub fn cap_miss(join: Pose, faded: Pose, under: &EndUnder) -> f64 {
    let Some(reach) = fade_reach(faded, under) else {
        return f64::INFINITY;
    };
    if past_the_line(join, faded, under) {
        return f64::INFINITY;
    }
    (reach - cap_fade_reach(under.top_half)).abs()
        + CAP_OPAQUE_WEIGHT * join_penetration(join, under)
}

/// The depth at which the opaque edge of a cap of length `cap_len` is cut so that the cap lies nearest what the maps
/// do ([`cap_miss`]), and how far it misses there: the depths from [`MIN_UNDER_M`] to `max_join` are swept in steps of
/// [`FINE_DEPTH_STEP_M`], `pose_at(depth)` being the pose a cut at that depth gives. `None` for a `max_join` that
/// leaves nothing to search.
#[must_use]
pub fn best_cap_depth(
    max_join: f64,
    cap_len: f64,
    along: f64,
    under: &EndUnder,
    pose_at: impl Fn(f64) -> Pose,
) -> Option<(f64, f64)> {
    let most = max_join.min(MAX_SEARCH_DEPTH_M);
    if !max_join.is_finite() || most < MIN_UNDER_M {
        return None;
    }
    let mut best: Option<(f64, f64)> = None;
    let mut depth = MIN_UNDER_M;
    loop {
        let join = pose_at(depth);
        let miss = cap_miss(join, cap_fade(join, cap_len, along), under);
        if best.is_none_or(|(before, _)| miss < before) {
            best = Some((miss, depth));
        }
        if depth >= most - 1e-9 {
            break;
        }
        depth = (depth + FINE_DEPTH_STEP_M).min(most);
    }
    best
}
