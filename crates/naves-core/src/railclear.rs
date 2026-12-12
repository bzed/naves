// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The room a railway keeps beside the roads that run along it (ruling R39) and beside it for a platform (ruling R43).
//!
//! The roads never move. A railway line that runs closer to a road than [`RAIL_ROAD_CLEARANCE_M`] (track centre to the road's
//! edge) is pushed sideways away from it before the track is fitted ([`push_from_roads`]); the earthwork between them is the
//! bed's own cut or fill (`crate::railbed`, `crate::conform`), which follows the moved line. What the push cannot give (an end of
//! the line that is held, a road on both sides) is a shortfall that the build reports ([`shortfalls`]).

use crate::roadnet::lines_cross_at;

/// The least distance from the centre line of a track to the edge of a road that runs along it, in metres, at game size (not
/// scaled): 6.0 m. It is the half of the bed (2.25 m of ballast and shoulder, [`crate::rail::RAIL_BED_SINGLE_M`]) plus a drainage
/// ditch of 1.5 m, plus the road's shoulder of 1.5 m, plus 0.75 m of clear space; it is never less than the half bed plus 1.5 m
/// (3.75 m). It is an engineering judgement of the usual layout of a road beside a railway (a ditch and a verge between them),
/// not a figure of a standard that was looked up.
pub const RAIL_ROAD_CLEARANCE_M: f64 = 6.0;

/// How far from a crossing of a road and a railway the road is not a neighbour but the crossing itself, in metres.
const CROSSING_ZONE_M: f64 = 40.0;

/// The distance between the samples of a line, in metres.
const STEP_M: f64 = 4.0;

/// How far along the line a push is spread, in metres, so that the line bends smoothly away from the road.
const TAPER_M: f64 = 40.0;

/// A road the railway keeps its distance from: its line and half its width.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbour {
    /// The road's line in map metres.
    pub line: Vec<(f64, f64)>,
    /// Half the width of the road in metres.
    pub half_width: f64,
}

/// A place where a railway is closer to a road than it should be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shortfall {
    /// Where the track's centre line is.
    pub at: (f64, f64),
    /// The distance from the track centre to the road's edge, in metres.
    pub distance_m: f64,
    /// How much short of the clearance, in metres.
    pub shortfall_m: f64,
    /// The index of the road.
    pub road: usize,
}

type Pt = (f64, f64);

/// The nearest point of the segment `from`-`to` to `at`, and its distance.
fn dist_to_segment(at: Pt, from: Pt, to: Pt) -> (Pt, f64) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len2 = dx * dx + dy * dy;
    let along = if len2 > 0.0 {
        (((at.0 - from.0) * dx + (at.1 - from.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let foot = (from.0 + along * dx, from.1 + along * dy);
    (foot, (at.0 - foot.0).hypot(at.1 - foot.1))
}

/// The nearest point of the line `line` to `at` and its distance.
fn nearest(at: Pt, line: &[Pt]) -> Option<(Pt, f64)> {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(dist_to_segment(at, *a, *b)),
            _ => None,
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// How many steps of [`STEP_M`] a length of `length` metres takes, at least one.
fn steps(length: f64) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a length in metres over the step, clamped to a sane count first"
    )]
    let n = (length / STEP_M).ceil().clamp(1.0, 1.0e6) as u32;
    n
}

/// The line `line` with a point every [`STEP_M`] metres at most (the given points kept).
fn densify(line: &[Pt]) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for w in line.windows(2) {
        let [a, b] = w else { continue };
        let n = steps((a.0 - b.0).hypot(a.1 - b.1));
        for k in 0..n {
            let t = f64::from(k) / f64::from(n);
            out.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
        }
    }
    if let Some(last) = line.last() {
        out.push(*last);
    }
    out
}

/// Whether the road with `crossings` (its crossings with the rail) is too near one of them at `at` to count as a neighbour.
fn at_a_crossing(crossings: Option<&Vec<Pt>>, at: Pt) -> bool {
    crossings.is_some_and(|c| {
        c.iter()
            .any(|q| (q.0 - at.0).hypot(q.1 - at.1) < CROSSING_ZONE_M)
    })
}

/// The places along `rail` that are closer than `clearance` to the edge of one of `roads`, one for each sample (every
/// [`STEP_M`] metres). A road within [`CROSSING_ZONE_M`] of a place where it crosses the rail is no neighbour there.
#[must_use]
pub fn shortfalls(rail: &[Pt], roads: &[Neighbour], clearance: f64) -> Vec<Shortfall> {
    let crossings: Vec<Vec<Pt>> = roads
        .iter()
        .map(|r| lines_cross_at(rail, &r.line))
        .collect();
    let mut out = Vec::new();
    for p in densify(rail) {
        for (i, road) in roads.iter().enumerate() {
            if at_a_crossing(crossings.get(i), p) {
                continue;
            }
            if let Some((_, d)) = nearest(p, &road.line) {
                let edge = d - road.half_width;
                if edge < clearance - 1e-6 {
                    out.push(Shortfall {
                        at: p,
                        distance_m: edge,
                        shortfall_m: clearance - edge,
                        road: i,
                    });
                }
            }
        }
    }
    out
}

/// The push each point of `line` needs: away from the nearest point of the road it is shortest of, by the shortfall.
fn needed_push(line: &[Pt], roads: &[Neighbour], clearance: f64) -> Vec<Pt> {
    let crossings: Vec<Vec<Pt>> = roads
        .iter()
        .map(|r| lines_cross_at(line, &r.line))
        .collect();
    line.iter()
        .map(|p| {
            let mut worst: Option<(f64, Pt)> = None;
            for (i, road) in roads.iter().enumerate() {
                if at_a_crossing(crossings.get(i), *p) {
                    continue;
                }
                let Some((q, d)) = nearest(*p, &road.line) else {
                    continue;
                };
                let short = clearance - (d - road.half_width);
                if short > 1e-6 && d > 1e-9 && worst.is_none_or(|w| short > w.0) {
                    worst = Some((short, ((p.0 - q.0) / d, (p.1 - q.1) / d)));
                }
            }
            worst.map_or((0.0, 0.0), |(short, dir)| (dir.0 * short, dir.1 * short))
        })
        .collect()
}

/// The line `rail` moved sideways away from the roads that it is closer to than `clearance`, the first and the last point held
/// where they are (a switch, a bridge, a cut at the map's edge). The move is spread over [`TAPER_M`] metres on each side so that
/// the line bends smoothly. Returns the new line and the furthest any point of `rail` lies from it, `None` when nothing is
/// short.
#[must_use]
pub fn push_from_roads(rail: &[Pt], roads: &[Neighbour], clearance: f64) -> Option<(Vec<Pt>, f64)> {
    if shortfalls(rail, roads, clearance).is_empty() {
        return None;
    }
    let mut line = densify(rail);
    let last = line.len().checked_sub(1)?;
    let reach = usize::try_from(steps(TAPER_M)).unwrap_or(1);
    for _ in 0..6 {
        if shortfalls(&line, roads, clearance).is_empty() {
            break;
        }
        let push = needed_push(&line, roads, clearance);
        // spread each push over the neighbouring samples (a triangular window of TAPER_M each side), the ends held. A held end
        // cannot move: what it lacks stays a shortfall, it does not push its neighbours again and again
        let mut spread = vec![(0.0_f64, 0.0_f64); line.len()];
        for (k, slot) in spread.iter_mut().enumerate() {
            if k == 0 || k == last {
                continue;
            }
            for (j, v) in push.iter().enumerate().take(last).skip(1) {
                let d = j.abs_diff(k);
                if d <= reach {
                    let w = 1.0
                        - f64::from(u32::try_from(d).unwrap_or(0))
                            / f64::from(u32::try_from(reach).unwrap_or(1) + 1);
                    if v.0.hypot(v.1) * w > slot.0.hypot(slot.1) {
                        *slot = (v.0 * w, v.1 * w);
                    }
                }
            }
        }
        for (p, s) in line.iter_mut().zip(&spread) {
            p.0 += s.0;
            p.1 += s.1;
        }
    }
    let moved = rail
        .iter()
        .filter_map(|p| nearest(*p, &line).map(|(_, d)| d))
        .fold(0.0, f64::max);
    Some((line, moved))
}

/// The room a platform needs between its centre line and the edge of a road, or the edge of the bed of another track, in metres
/// beyond its half width ([`crate::rail::PLATFORM_HALF_WIDTH_M`]): a path along the platform's far edge.
pub const PLATFORM_CLEAR_M: f64 = 0.5;

/// How much short of its room the platform piece whose centre is `centre` is: the largest of its shortfalls against the `roads`
/// (their edges) and the `tracks` (the lines of the other tracks, whose beds are [`crate::rail::RAIL_BED_SINGLE_M`] wide), in
/// metres; `None` where it has the room (ruling R43).
#[must_use]
pub fn platform_shortfall(
    centre: (f64, f64),
    roads: &[Neighbour],
    tracks: &[&[(f64, f64)]],
) -> Option<f64> {
    let need = crate::rail::PLATFORM_HALF_WIDTH_M + PLATFORM_CLEAR_M;
    let from_roads = roads.iter().filter_map(|r| {
        let (_, d) = nearest(centre, &r.line)?;
        Some(need - (d - r.half_width))
    });
    let from_tracks = tracks.iter().filter_map(|t| {
        let (_, d) = nearest(centre, t)?;
        Some(need + crate::rail::RAIL_BED_SINGLE_M / 2.0 - d)
    });
    from_roads
        .chain(from_tracks)
        .filter(|s| *s > 1e-6)
        .max_by(f64::total_cmp)
}
