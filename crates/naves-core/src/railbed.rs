// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bed of a railway in the terrain: the strips the ground is shaped to, where a rail claims the ground of a road,
//! and where a cut or fill is large (spec 5.2 "Track bed", 5.3 "Rank").
//!
//! The terrain is shaped by [`crate::conform`]: a strip of [`crate::profile::RAIL_RANK`] is held level across at the
//! rail profile's height over the bed (half the bed width and the shoulder ring), with the rail's cut and fill slopes
//! beyond it. The rail's profile is never bent for the ground (the limits of [`crate::rail`] hold); the earthwork
//! follows it, and a large one is only reported.

use crate::conform::{MAX_EARTHWORK_M, core_reach_m};
use crate::heightmap::Heightmap;
use crate::profile::RoadStrip;
use crate::rail::{RAIL_CUT_SLOPE, RAIL_EARTHWORK_REPORT_M, RAIL_FILL_SLOPE};

/// The strips of a railway cut into runs of one bed width: each run is a strip of its own, with half the bed width of
/// its stretches as `half_width`, the joints it covers and its part of the flags. `ids` give the stretch of each piece
/// (by the slot of the strips, which index the pieces of the rails alone); `bed` gives the width of the bed of a
/// stretch in metres, or `None` for a stretch that is not shaped (a bridge, a tunnel). Segments of such a stretch,
/// and segments with no piece, are left out, which splits the strip there.
#[must_use]
pub fn bed_strips(
    strips: &[RoadStrip],
    ids: &[String],
    bed: &dyn Fn(&str) -> Option<f64>,
) -> Vec<RoadStrip> {
    bed_strips_with_paths(strips, ids, bed, &|_| false)
}

/// The rank of the bed of an abandoned railway: below every road family (the road ranks of `profile`). An abandoned line is a
/// gravel path on the old line; it must not take ground from a road.
pub const PATH_RANK: u8 = 0;

/// [`bed_strips`] where the stretches that `path` names (abandoned lines) get strips of [`PATH_RANK`] instead of the
/// rank of their strip, and a run ends where the rank changes.
#[must_use]
pub fn bed_strips_with_paths(
    strips: &[RoadStrip],
    ids: &[String],
    bed: &dyn Fn(&str) -> Option<f64>,
    path: &dyn Fn(&str) -> bool,
) -> Vec<RoadStrip> {
    let mut out = Vec::new();
    for strip in strips {
        let segments = strip.joints.len().saturating_sub(1);
        // (first segment, width, path) of the run being collected
        let mut run: Option<(usize, f64, bool)> = None;
        for k in 0..=segments {
            let slot_id = (k < segments)
                .then(|| strip.slots.get(k).and_then(|slot| ids.get(*slot)))
                .flatten();
            let width = slot_id
                .and_then(|id| bed(id))
                .filter(|w| w.is_finite() && *w > 0.0);
            let is_path = slot_id.is_some_and(|id| path(id));
            match (run, width) {
                (Some((_, w, p)), Some(next)) if (w - next).abs() < 1e-9 && p == is_path => {}
                _ => {
                    if let Some((first, w, p)) = run.take() {
                        out.push(run_strip(strip, first, k, w, p));
                    }
                    run = width.map(|w| (k, w, is_path));
                }
            }
        }
    }
    out
}

/// The part of `strip` from segment `first` up to (not including) segment `end`, as a strip of the bed `width`.
fn run_strip(strip: &RoadStrip, first: usize, end: usize, width: f64, path: bool) -> RoadStrip {
    let part = |flags: &[bool]| -> Vec<bool> {
        (first..end)
            .map(|k| flags.get(k).copied().unwrap_or(false))
            .collect()
    };
    RoadStrip {
        slots: strip.slots.get(first..end).unwrap_or_default().to_vec(),
        joints: strip.joints.get(first..=end).unwrap_or_default().to_vec(),
        bridge: part(&strip.bridge),
        junction: part(&strip.junction),
        side_slope: (first..end)
            .map(|k| strip.side_slope.get(k).copied().unwrap_or(0.0))
            .collect(),
        half_width: width / 2.0,
        rank: if path { PATH_RANK } else { strip.rank },
    }
}

/// The rail that claims the ground at a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Claim {
    /// The index of the rail strip.
    pub strip: usize,
    /// The index of the segment of the strip that is nearest.
    pub segment: usize,
    /// The height of the rail's profile there, in metres.
    pub height: f64,
}

/// The rail strip whose bed or slopes reach the place `at` over the ground `base`, the nearest one if several do.
///
/// A place is claimed when it lies within the bed (half the bed width and the shoulder ring of
/// [`crate::conform::core_reach_m`]) or on the slope beside it: the slope leaves the bed's edge at the rail's height and
/// meets the ground after `|rail height - ground| / slope` metres, [`RAIL_FILL_SLOPE`] where the rail is above the
/// ground and [`RAIL_CUT_SLOPE`] where it is below.
#[must_use]
pub fn claim_at(strips: &[RoadStrip], base: &Heightmap, at: (f64, f64)) -> Option<Claim> {
    let ground = f64::from(base.sample(at.0, at.1).height);
    let cell = f64::from(base.cell_m);
    let mut best: Option<(f64, Claim)> = None;
    // the bed of an abandoned line holds no ground against a road: it claims nothing
    for (index, strip) in strips
        .iter()
        .enumerate()
        .filter(|(_, s)| s.rank > PATH_RANK)
    {
        for (segment, pair) in strip.joints.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 {
                (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (at.0 - a.0 - t * dx).hypot(at.1 - a.1 - t * dy);
            let height = a.2 + t * (b.2 - a.2);
            let beyond = distance - core_reach_m(strip.half_width, cell);
            let depth = height - ground;
            let slope = if depth > 0.0 {
                RAIL_FILL_SLOPE
            } else {
                RAIL_CUT_SLOPE
            };
            // the earthwork of conform stops at MAX_EARTHWORK_M from the bed
            let claimed =
                distance.is_finite() && beyond <= (depth.abs() / slope).min(MAX_EARTHWORK_M);
            if claimed && best.is_none_or(|(d, _)| distance < d) {
                best = Some((
                    distance,
                    Claim {
                        strip: index,
                        segment,
                        height,
                    },
                ));
            }
        }
    }
    best.map(|(_, claim)| claim)
}

/// The height of the profile of the strip nearest to `at` among those whose bed, shoulder ring and one cell more reach it
/// ([`crate::conform::core_reach_m`]); `None` where no strip does.
#[must_use]
pub fn profile_height_at(strips: &[RoadStrip], cell: f64, at: (f64, f64)) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for strip in strips {
        for pair in strip.joints.windows(2) {
            let [a, b] = pair else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 {
                (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (at.0 - a.0 - t * dx).hypot(at.1 - a.1 - t * dy);
            if distance.is_finite()
                && distance <= core_reach_m(strip.half_width, cell) + cell
                && best.is_none_or(|(d, _)| distance < d)
            {
                best = Some((distance, a.2 + t * (b.2 - a.2)));
            }
        }
    }
    best.map(|(_, height)| height)
}

/// A run of a rail's bed where the cut or fill is larger than [`RAIL_EARTHWORK_REPORT_M`].
#[derive(Debug, Clone, PartialEq)]
pub struct LargeEarthwork {
    /// The id of the stretch.
    pub stretch: String,
    /// The place where it is deepest, in map metres.
    pub at: (f64, f64),
    /// The greatest depth of the run, in metres.
    pub depth_m: f64,
    /// Whether the bed lies above the ground (a fill) or below it (a cut).
    pub fill: bool,
    /// The first and the last place of the run along the line, in map metres.
    pub ends: ((f64, f64), (f64, f64)),
}

/// Where the cut or fill under the rail's centre line, from the profile to the original ground `base`, exceeds
/// [`RAIL_EARTHWORK_REPORT_M`]: one record for each contiguous run on a stretch (not one for each cell), with the
/// greatest depth. The line is read every half cell. `ids` give the stretch of each piece, as for [`bed_strips`].
#[must_use]
pub fn large_earthwork(
    strips: &[RoadStrip],
    ids: &[String],
    base: &Heightmap,
) -> Vec<LargeEarthwork> {
    let step = (f64::from(base.cell_m) / 2.0).max(0.5);
    let mut out = Vec::new();
    for strip in strips {
        let mut run: Option<LargeEarthwork> = None;
        for (k, pair) in strip.joints.windows(2).enumerate() {
            let [from, to] = pair else { continue };
            let stretch = strip
                .slots
                .get(k)
                .and_then(|slot| ids.get(*slot))
                .map_or("", String::as_str);
            let length = (to.0 - from.0).hypot(to.1 - from.1);
            if !length.is_finite() {
                continue;
            }
            // `length / step` is a small positive count, so the round trip through f64 loses nothing
            let steps = length_steps(length, step);
            for step_no in 0..=steps {
                let t = f64::from(step_no) / f64::from(steps);
                let (px, py) = (from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1));
                let depth = (from.2 + t * (to.2 - from.2)) - f64::from(base.sample(px, py).height);
                let large = depth.abs() > RAIL_EARTHWORK_REPORT_M;
                match run.as_mut() {
                    Some(r) if large && r.stretch == stretch => {
                        r.ends.1 = (px, py);
                        if depth.abs() > r.depth_m {
                            r.depth_m = depth.abs();
                            r.at = (px, py);
                            r.fill = depth > 0.0;
                        }
                    }
                    _ => {
                        out.extend(run.take());
                        if large {
                            run = Some(LargeEarthwork {
                                stretch: stretch.to_string(),
                                at: (px, py),
                                depth_m: depth.abs(),
                                fill: depth > 0.0,
                                ends: ((px, py), (px, py)),
                            });
                        }
                    }
                }
            }
        }
        out.extend(run.take());
    }
    out
}

/// The volume of earth moved under the beds of `strips` (the strips of [`bed_strips`], one bed width each), in cubic
/// metres: `(cut, fill)`, from the original ground `base` to the profile's height over the bed's width. The slopes beside
/// the bed are not counted. The line is read every half cell. Deterministic: strips and segments in order.
#[must_use]
pub fn earthwork_volumes(strips: &[RoadStrip], base: &Heightmap) -> (f64, f64) {
    let step = (f64::from(base.cell_m) / 2.0).max(0.5);
    let (mut cut, mut fill) = (0.0, 0.0);
    for strip in strips {
        let width = 2.0 * strip.half_width;
        for pair in strip.joints.windows(2) {
            let [from, to] = pair else { continue };
            let length = (to.0 - from.0).hypot(to.1 - from.1);
            if !length.is_finite() || !width.is_finite() {
                continue;
            }
            let steps = length_steps(length, step);
            for step_no in 0..steps {
                // the middle of each part of the segment
                let t = (f64::from(step_no) + 0.5) / f64::from(steps);
                let (px, py) = (from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1));
                let depth = (from.2 + t * (to.2 - from.2)) - f64::from(base.sample(px, py).height);
                let volume = depth.abs() * width * length / f64::from(steps);
                if depth > 0.0 {
                    fill += volume;
                } else {
                    cut += volume;
                }
            }
        }
    }
    (cut, fill)
}

/// The number of steps of `step` metres along `length` metres, at least 1 and at most 10 000.
fn length_steps(length: f64, step: f64) -> u32 {
    let n = (length / step).ceil().clamp(1.0, 10_000.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1..=10000 above"
    )]
    let steps = n as u32;
    steps
}

/// A place where a road crosses a railway level: the ground is raised there along a strip (the rail's bed, so that the ground under
/// the crossing block reaches the road's surface; or, in the grid solve, the road, which gets the hump of the block).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Raise {
    /// Where the lines cross.
    pub at: (f64, f64),
    /// Half the length of the raised part along the strip, in metres (for a bed: half the road's width over the sine of the
    /// crossing angle, plus a margin).
    pub half_m: f64,
    /// How far the strip is raised, in metres ([`crate::rail::crossing_rise_m`]).
    pub rise: f64,
    /// The length of the ramp at each end of the raised part, in metres: the strip climbs from its own height to the raised one
    /// over this much (a bed at no more than its fill slope, `rise / RAIL_FILL_SLOPE`; a road at its own grade limit).
    pub ramp_m: f64,
}

/// The farthest a crossing may lie from a segment of a strip that is raised for it, in metres.
const RAISE_REACH_M: f64 = 3.0;

/// `strips` with each of `raises` added: the segment nearest to the crossing (within 3 m, and only one that `on` accepts for the
/// index of the raise and the segment's slot) gives the place along the strip, and the strip gets four joints there, at the strip's own height:
/// `half_m + ramp_m` and `half_m` before and after the crossing. Every joint within `half_m` of the crossing (along the strip) is
/// lifted by the `rise`, those on a ramp by their part of it, none beyond: the ground under the crossing block and the ramps
/// beside it follow the road, and no ramp runs on to whatever joint happens to be near. A crossing that is not on a segment of a
/// strip changes nothing.
#[must_use]
pub fn raise_at_crossings(
    strips: &[RoadStrip],
    raises: &[Raise],
    on: &dyn Fn(usize, usize) -> bool,
) -> Vec<RoadStrip> {
    strips
        .iter()
        .map(|strip| {
            let mut out = strip.clone();
            raise_strip(&mut out, &feet(strip, raises, on));
            out
        })
        .collect()
}

/// The raises of `raises` that lie on `strip` ([`foot_on`]), each with the place along the strip where it lies.
fn feet(
    strip: &RoadStrip,
    raises: &[Raise],
    on: &dyn Fn(usize, usize) -> bool,
) -> Vec<(Raise, f64)> {
    raises
        .iter()
        .enumerate()
        .filter_map(|(index, raise)| {
            Some((*raise, foot_on(strip, raise, &|slot| on(index, slot))?))
        })
        .collect()
}

/// The parts of `strips` that `raises` lift ([`raise_at_crossings`]), each a strip of its own from the start of its first ramp to
/// the end of its last, raised: what the ground near the crossings is shaped to again after a solve that had no room for the rise
/// (the grid solve, which has one ground for the road and the rail). The raises whose ramps overlap make one part; its ends stand
/// at the strip's own height.
#[must_use]
pub fn raised_parts(
    strips: &[RoadStrip],
    raises: &[Raise],
    on: &dyn Fn(usize, usize) -> bool,
) -> Vec<RoadStrip> {
    let mut out = Vec::new();
    for strip in strips {
        let found = feet(strip, raises, on);
        if found.is_empty() {
            continue;
        }
        let mut lifted = strip.clone();
        raise_strip(&mut lifted, &found);
        // the reaches of the raises along the strip, the overlapping ones merged
        let mut spans: Vec<(f64, f64)> = found
            .iter()
            .map(|(raise, foot)| {
                let reach = raise.half_m.max(0.0) + raise.ramp_m.max(0.0);
                (foot - reach, foot + reach)
            })
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for span in spans {
            match merged.last_mut() {
                Some(last) if span.0 <= last.1 => last.1 = last.1.max(span.1),
                _ => merged.push(span),
            }
        }
        let along = arc_lengths(&lifted.joints);
        for (from, to) in merged {
            let inside: Vec<usize> = along
                .iter()
                .enumerate()
                .filter(|(_, s)| **s >= from - 1e-6 && **s <= to + 1e-6)
                .map(|(i, _)| i)
                .collect();
            let (Some(&first), Some(&last)) = (inside.first(), inside.last()) else {
                continue;
            };
            if last <= first {
                continue;
            }
            let cut = |v: &[bool]| -> Vec<bool> {
                v.get(first..last).map(<[bool]>::to_vec).unwrap_or_default()
            };
            out.push(RoadStrip {
                slots: lifted
                    .slots
                    .get(first..last)
                    .map(<[usize]>::to_vec)
                    .unwrap_or_default(),
                joints: lifted
                    .joints
                    .get(first..=last)
                    .map(<[(f64, f64, f64)]>::to_vec)
                    .unwrap_or_default(),
                bridge: cut(&lifted.bridge),
                junction: cut(&lifted.junction),
                side_slope: lifted
                    .side_slope
                    .get(first..last)
                    .map(<[f64]>::to_vec)
                    .unwrap_or_default(),
                half_width: lifted.half_width,
                rank: lifted.rank,
            });
        }
    }
    out
}

/// The distance of every joint of `joints` from the first along the strip, in metres (on the map, not along the slope).
fn arc_lengths(joints: &[(f64, f64, f64)]) -> Vec<f64> {
    let mut along = Vec::with_capacity(joints.len());
    let mut sum = 0.0;
    let mut last: Option<&(f64, f64, f64)> = None;
    for j in joints {
        if let Some(l) = last {
            sum += (j.0 - l.0).hypot(j.1 - l.1);
        }
        along.push(sum);
        last = Some(j);
    }
    along
}

/// Where along `strip` (metres from its first joint) the crossing of `raise` lies: the foot of the crossing on the nearest segment
/// that `on` accepts, within [`RAISE_REACH_M`]; `None` where there is none.
fn foot_on(strip: &RoadStrip, raise: &Raise, on: &dyn Fn(usize) -> bool) -> Option<f64> {
    let along = arc_lengths(&strip.joints);
    let mut best: Option<(f64, f64)> = None;
    for (k, pair) in strip.joints.windows(2).enumerate() {
        let [a, b] = pair else { continue };
        if !strip.slots.get(k).is_some_and(|slot| on(*slot)) {
            continue;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        if len2 <= 0.0 {
            continue;
        }
        let t = (((raise.at.0 - a.0) * dx + (raise.at.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
        let d = (raise.at.0 - a.0 - t * dx).hypot(raise.at.1 - a.1 - t * dy);
        if d < RAISE_REACH_M && best.is_none_or(|(least, _)| d < least) {
            best = Some((d, along.get(k).copied().unwrap_or(0.0) + t * len2.sqrt()));
        }
    }
    if best.is_none() && !strip.joints.is_empty() {
        tracing::trace!(at = ?raise.at, "no segment of the strip within {RAISE_REACH_M} m of the crossing");
    }
    best.map(|(_, foot)| foot)
}

/// Raises `strip` for the raises of `found`, each with the place along the strip where it lies (see [`raise_at_crossings`]): a
/// joint is lifted by the most any of them lifts it, so that two crossings close together (a double track) make one hump, not
/// the sum of two.
fn raise_strip(strip: &mut RoadStrip, found: &[(Raise, f64)]) {
    for (raise, foot) in found {
        let half = raise.half_m.max(0.0);
        let ramp = raise.ramp_m.max(0.0);
        for target in [
            foot - half - ramp,
            foot - half,
            foot + half,
            foot + half + ramp,
        ] {
            insert_joint(strip, target);
        }
    }
    let along = arc_lengths(&strip.joints);
    for (joint, s) in strip.joints.iter_mut().zip(along) {
        let lift = found
            .iter()
            .map(|(raise, foot)| {
                let half = raise.half_m.max(0.0);
                let ramp = raise.ramp_m.max(0.0);
                let d = (s - foot).abs();
                let part = if d <= half + 1e-9 {
                    1.0
                } else if ramp > 0.0 && d < half + ramp {
                    1.0 - (d - half) / ramp
                } else {
                    0.0
                };
                raise.rise * part
            })
            .fold(0.0, f64::max);
        joint.2 += lift;
    }
}

/// Adds a joint to `strip` `at` metres along it, at the strip's own height there, splitting the segment it lies in (its flags and
/// its slot go to both parts). Nothing is added at or beyond an end, nor within a millimetre of a joint.
fn insert_joint(strip: &mut RoadStrip, at: f64) {
    let along = arc_lengths(&strip.joints);
    let Some(k) = along.windows(2).position(|w| match w {
        [a, b] => at > a + 1e-3 && at < b - 1e-3,
        _ => false,
    }) else {
        return;
    };
    let (Some(&a), Some(&b), Some(&sa), Some(&sb)) = (
        strip.joints.get(k),
        strip.joints.get(k + 1),
        along.get(k),
        along.get(k + 1),
    ) else {
        return;
    };
    let t = (at - sa) / (sb - sa);
    strip.joints.insert(
        k + 1,
        (
            a.0 + t * (b.0 - a.0),
            a.1 + t * (b.1 - a.1),
            a.2 + t * (b.2 - a.2),
        ),
    );
    if let Some(&slot) = strip.slots.get(k) {
        strip.slots.insert(k + 1, slot);
    }
    if let Some(&flag) = strip.bridge.get(k) {
        strip.bridge.insert(k + 1, flag);
    }
    if let Some(&flag) = strip.junction.get(k) {
        strip.junction.insert(k + 1, flag);
    }
    if let Some(&slope) = strip.side_slope.get(k) {
        strip.side_slope.insert(k + 1, slope);
    }
}
