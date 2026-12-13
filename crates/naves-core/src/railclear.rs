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
/// scaled): 6.0 m. It is the half of the bed (2.5 m of ballast and shoulder, [`crate::rail::RAIL_BED_SINGLE_M`]) plus a drainage
/// ditch of 1.5 m, plus the road's shoulder of 1.5 m, plus 0.75 m of clear space; it is never less than the half bed plus 1.5 m
/// (4.0 m). It is the value on level ground. It is an engineering judgement of the usual layout of a road beside a railway (a
/// ditch and a verge between them): German railway practice has about 3.8 m from the track's centre to the edge of the formation
/// (the figure the reviewers of this change named; no standard text was available to check it here), and a drainage ditch and a
/// verge come on top of that. On a slope the room grows ([`Surroundings::with_ground`]): the ground between the bed and the road has
/// to fall from one height to the other within the slope limits of a cut or a fill ([`crate::rail::RAIL_CUT_SLOPE`],
/// [`crate::rail::RAIL_FILL_SLOPE`]).
pub const RAIL_ROAD_CLEARANCE_M: f64 = 6.0;

/// The room kept beside the slope between a bed and a road, in metres: the ditch at its foot.
const SLOPE_VERGE_M: f64 = 1.5;

/// How far from a track the edge of a road may be for the ground between them to count, in metres (ruling R51): a road whose edge
/// is further away is held to the level-ground clearance only, and the room any road needs is never more than this. A road far up
/// a hillside is the hillside's, not the railway's neighbour.
pub const CLEARANCE_REACH_M: f64 = 15.0;

/// How far beyond a road's end a railway line may pass and the end still counts as a crossing at its foot, in metres beyond the
/// road's half width: a road that comes up to the track and ends there (a yard's access, a crossing the data cut) is no road
/// running along it.
const END_CROSSING_M: f64 = 5.0;

/// The farthest a crossing's zone reaches from the crossing, in metres: a road that runs along the line for longer than this is a
/// neighbour beyond it.
const CROSSING_ZONE_MAX_M: f64 = 150.0;

/// The length at each end of a line that is not moved, in metres: the line's ends are joins to the stretches before and after
/// (a bridge, a switch, a pose-to-pose fit) and their heading must stay what it is. One piece of the standard set is 40 m long.
pub const LEAD_M: f64 = 40.0;

/// The distance between the samples of a line, in metres.
pub const STEP_M: f64 = 4.0;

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
    /// The length of the line the sample stands for, in metres: half the way to the sample before it and half the way to the one
    /// after it.
    pub length_m: f64,
}

/// The room a line needs from the roads near it, fixed on the line as it was ([`Surroundings::targets`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Targets {
    /// The samples of the line, one every [`STEP_M`] metres.
    samples: Vec<Pt>,
    /// For each sample, the roads near it and the distance from the track's centre to each one's edge it needs.
    needs: Vec<Vec<(usize, f64)>>,
}

/// The roads that a railway keeps its distance from, and where each of them crosses a railway (the crossing itself is no
/// neighbour).
#[derive(Debug, Clone, Default)]
pub struct Surroundings {
    roads: Vec<Neighbour>,
    /// For each road, its crossings with any railway line and how far each one's zone reaches along the rail, in metres.
    zones: Vec<Vec<(Pt, f64)>>,
    /// The ground, for the room a slope between the railway and a road needs.
    ground: Option<std::sync::Arc<crate::heightmap::Heightmap>>,
}

impl Surroundings {
    /// The surroundings of `rails` (every railway line of the map, bridges and tunnels included) with the `roads` (vehicle roads as
    /// placed, no bridges or tunnels): at each crossing of a road with any of the lines, the zone is the part of the line, on both
    /// sides, up to the first place where the road's edge is `clearance` away from it ([`RAIL_ROAD_CLEARANCE_M`]). A road that ends
    /// within its half width and 5 m of a line crosses it at the foot of its end.
    #[must_use]
    pub fn new(roads: Vec<Neighbour>, rails: &[Vec<Pt>], clearance: f64) -> Self {
        let dense: Vec<Vec<Pt>> = rails.iter().map(|l| densify(l)).collect();
        let zones = roads
            .iter()
            .map(|road| {
                let mut out = Vec::new();
                for (line, samples) in rails.iter().zip(&dense) {
                    for q in lines_cross_at(line, &road.line) {
                        out.push((q, zone_reach(q, samples, road, clearance)));
                    }
                    // a road that ends at the line: a crossing at the foot of its end
                    for end in [road.line.first(), road.line.last()].into_iter().flatten() {
                        if let Some((q, d)) = nearest(*end, line)
                            && d <= road.half_width + END_CROSSING_M
                            && !out
                                .iter()
                                .any(|(at, _): &(Pt, f64)| (at.0 - q.0).hypot(at.1 - q.1) < 1e-6)
                        {
                            out.push((q, zone_reach(q, samples, road, clearance)));
                        }
                    }
                }
                out
            })
            .collect();
        Surroundings {
            roads,
            zones,
            ground: None,
        }
    }

    /// The same roads and ground with the crossings and their zones of the lines `rails` (the lines as they were placed, for the
    /// table of what is still short).
    #[must_use]
    pub fn on_lines(&self, rails: &[Vec<Pt>], clearance: f64) -> Self {
        Surroundings {
            ground: self.ground.clone(),
            ..Surroundings::new(self.roads.clone(), rails, clearance)
        }
    }

    /// These surroundings with the ground of `base`: the clearance at a place is then at least the half of the bed, the width of the
    /// slope that the ground between the bed and the road's edge needs to fall from one height to the other (the difference over
    /// [`crate::rail::RAIL_CUT_SLOPE`] where the rail lies lower, over [`crate::rail::RAIL_FILL_SLOPE`] where it lies higher) and
    /// `SLOPE_VERGE_M`, and never less than the level-ground clearance.
    #[must_use]
    pub fn with_ground(mut self, base: std::sync::Arc<crate::heightmap::Heightmap>) -> Self {
        self.ground = Some(base);
        self
    }

    /// The distance from a track's centre at `p` (a sample of the line as it was, before any move) to the edge of `road` (whose
    /// nearest point to `p` is `q`, `d` away from it) that is needed there, in metres: `clearance` on level ground; where the road's
    /// edge is within [`CLEARANCE_REACH_M`] of the track, the half bed `bed_half`, the slope the ground needs to fall from the height
    /// at the track to the one at the road's edge and the ditch, if that is more; never more than the reach.
    fn required(
        &self,
        p: Pt,
        road: &Neighbour,
        q: Pt,
        d: f64,
        bed_half: f64,
        clearance: f64,
    ) -> f64 {
        let Some(base) = &self.ground else {
            return clearance;
        };
        if d <= 1e-9 || d - road.half_width > CLEARANCE_REACH_M {
            return clearance;
        }
        // the road's edge nearest to the track
        let edge = (
            q.0 + (p.0 - q.0) / d * road.half_width,
            q.1 + (p.1 - q.1) / d * road.half_width,
        );
        let rise = base.sample_game(p.0, p.1) - base.sample_game(edge.0, edge.1);
        let slope = if rise > 0.0 {
            crate::rail::RAIL_FILL_SLOPE
        } else {
            crate::rail::RAIL_CUT_SLOPE
        };
        clearance
            .max(bed_half + rise.abs() / slope + SLOPE_VERGE_M)
            .min(CLEARANCE_REACH_M.max(clearance))
    }

    /// The room the line `rail` (as it was, before any move) needs from the roads, fixed for every sample of it (one every
    /// [`STEP_M`] metres): the line's later moves and the lines the fit makes of it are measured against these, so that a move
    /// does not raise the room it is measured against (ruling R51). `bed_half` is half the width of the line's bed.
    #[must_use]
    pub fn targets(&self, rail: &[Pt], bed_half: f64, clearance: f64) -> Targets {
        let samples = densify(rail);
        let needs = samples
            .iter()
            .map(|p| {
                self.roads
                    .iter()
                    .enumerate()
                    .filter_map(|(i, road)| {
                        let (q, d) = nearest(*p, &road.line)?;
                        // a road the line cannot come near even after the furthest move has nothing to say
                        (d - road.half_width <= CLEARANCE_REACH_M + MAX_PUSH_M)
                            .then(|| (i, self.required(*p, road, q, d, bed_half, clearance)))
                    })
                    .collect()
            })
            .collect();
        Targets { samples, needs }
    }

    /// The roads.
    #[must_use]
    pub fn roads(&self) -> &[Neighbour] {
        &self.roads
    }

    /// Whether the point `at` lies in the crossing zone of road `index`.
    fn in_zone(&self, index: usize, at: Pt) -> bool {
        self.zones.get(index).is_some_and(|zones| {
            zones
                .iter()
                .any(|(q, reach)| (q.0 - at.0).hypot(q.1 - at.1) <= reach + STEP_M)
        })
    }
}

/// How far from the crossing `q` the line `samples` (which passes through it) stays within `clearance` of the edge of `road`, in
/// metres: the walk outward along the line on both sides until the edge distance first reaches the clearance.
fn zone_reach(q: Pt, samples: &[Pt], road: &Neighbour, clearance: f64) -> f64 {
    let Some(start) = samples
        .iter()
        .enumerate()
        .min_by(|a, b| {
            let da = (a.1.0 - q.0).hypot(a.1.1 - q.1);
            let db = (b.1.0 - q.0).hypot(b.1.1 - q.1);
            da.total_cmp(&db)
        })
        .map(|(i, _)| i)
    else {
        return 0.0;
    };
    let reach = |indices: &mut dyn Iterator<Item = usize>| {
        let mut far = 0.0_f64;
        for i in indices {
            let Some(p) = samples.get(i) else { break };
            let d = (p.0 - q.0).hypot(p.1 - q.1);
            if d > CROSSING_ZONE_MAX_M {
                far = CROSSING_ZONE_MAX_M;
                break;
            }
            far = far.max(d);
            let edge = nearest(*p, &road.line).map_or(f64::INFINITY, |(_, d)| d - road.half_width);
            if edge >= clearance {
                break;
            }
        }
        far
    };
    let forward = reach(&mut (start..samples.len()));
    let backward = reach(&mut (0..=start).rev());
    forward.max(backward)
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
    // a step a little longer than STEP_M (a moved line) is still one step
    let n = (length / STEP_M - 0.01).ceil().clamp(1.0, 1.0e6) as u32;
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

/// The places along `rail` that are closer than `clearance` to the edge of one of the roads of `around`, one for each sample
/// (every [`STEP_M`] metres), the room measured on `rail` itself with a single track's bed. A road is no neighbour in the zone of a
/// crossing with a railway line.
#[must_use]
pub fn shortfalls(rail: &[Pt], around: &Surroundings, clearance: f64) -> Vec<Shortfall> {
    let targets = around.targets(rail, crate::rail::RAIL_BED_SINGLE_M / 2.0, clearance);
    shortfalls_against(rail, &targets, around)
}

/// The places along `line` that are closer to the edge of a road of `around` than `targets` (the room of the line as it was, each
/// sample of `line` taking the needs of the nearest sample of it) asks, one for each sample of `line` and road. A road is no
/// neighbour in the zone of a crossing with a railway line.
#[must_use]
pub fn shortfalls_against(line: &[Pt], targets: &Targets, around: &Surroundings) -> Vec<Shortfall> {
    let mut out = Vec::new();
    let samples = densify(line);
    for (k, &p) in samples.iter().enumerate() {
        let Some(needs) = nearest_sample(targets, p).and_then(|i| targets.needs.get(i)) else {
            continue;
        };
        let half = |other: Option<&Pt>| other.map_or(0.0, |o| (o.0 - p.0).hypot(o.1 - p.1) / 2.0);
        let length_m =
            half(k.checked_sub(1).and_then(|j| samples.get(j))) + half(samples.get(k + 1));
        for &(i, need) in needs {
            let Some(road) = around.roads.get(i) else {
                continue;
            };
            if around.in_zone(i, p) {
                continue;
            }
            if let Some((_, d)) = nearest(p, &road.line) {
                let edge = d - road.half_width;
                if edge < need - 1e-6 {
                    out.push(Shortfall {
                        at: p,
                        distance_m: edge,
                        shortfall_m: need - edge,
                        road: i,
                        length_m,
                    });
                }
            }
        }
    }
    out
}

/// What `found` lacks in all, in square metres: the shortfall of each sample times the length of line it stands for.
#[must_use]
pub fn summed(found: &[Shortfall]) -> f64 {
    found.iter().map(|f| f.shortfall_m * f.length_m).sum()
}

/// The index of the sample of `targets` nearest to `p`.
fn nearest_sample(targets: &Targets, p: Pt) -> Option<usize> {
    targets
        .samples
        .iter()
        .enumerate()
        .min_by(|a, b| {
            (a.1.0 - p.0)
                .hypot(a.1.1 - p.1)
                .total_cmp(&(b.1.0 - p.0).hypot(b.1.1 - p.1))
        })
        .map(|(i, _)| i)
}

/// The push each point of `line` (the samples of `base` moved) needs: away from the nearest point of the road it is shortest of,
/// by the shortfall against the room `targets` fixed for its sample of `base`, never further than `allowed` from its sample.
fn needed_push(
    line: &[Pt],
    base: &[Pt],
    targets: &Targets,
    around: &Surroundings,
    allowed: &[f64],
) -> Vec<Pt> {
    line.iter()
        .zip(base)
        .enumerate()
        .map(|(k, (p, origin))| {
            let used = (p.0 - origin.0).hypot(p.1 - origin.1);
            let mut worst: Option<(f64, Pt)> = None;
            for &(i, need) in targets.needs.get(k).map_or(&[][..], Vec::as_slice) {
                let Some(road) = around.roads.get(i) else {
                    continue;
                };
                if around.in_zone(i, *origin) {
                    continue;
                }
                let Some((q, d)) = nearest(*p, &road.line) else {
                    continue;
                };
                let short = need - (d - road.half_width);
                if short > 1e-6 && d > 1e-9 && worst.is_none_or(|w| short > w.0) {
                    worst = Some((short, ((p.0 - q.0) / d, (p.1 - q.1) / d)));
                }
            }
            let cap = allowed.get(k).copied().unwrap_or(0.0).min(MAX_PUSH_M);
            worst.map_or((0.0, 0.0), |(short, dir)| {
                // clamped to what the sample may still move, never dropped
                let by = short.min((cap - used).max(0.0));
                (dir.0 * by, dir.1 * by)
            })
        })
        .collect()
}

/// The most a line is moved away from a road, in metres: further and the track cannot follow it (the joins to the stretches
/// before and after, the curves it makes). What is still short after it is reported.
pub const MAX_PUSH_M: f64 = 4.0;

/// The shortest run of samples (4 m each) that is worth a push: a road that only brushes the line for less than this is left
/// (moving a line for a few metres makes a kink the fit cannot follow).
const MIN_RUN_SAMPLES: usize = 4;

/// The least width, in metres, over which a push of a metre is spread: the line bends away over this much on each side, with the
/// width growing with the push so that the curve it makes is not tighter than a railway curve.
const TAPER_PER_M: f64 = 25.0;

/// The move of every sample of `line` from its `base` after `push` is added: each push is spread as a tent whose width grows with
/// its height (the ends, which cannot move, push nobody), a tent raises the move only where it is higher than what is moved
/// already (so what is moved is not moved again where tents overlap), and two box passes of 24 m each side smooth the tops.
fn spread_field(line: &[Pt], base: &[Pt], push: &[Pt]) -> Vec<Pt> {
    let last = line.len().saturating_sub(1);
    let mut spread: Vec<Pt> = line
        .iter()
        .zip(base)
        .map(|(p, o)| (p.0 - o.0, p.1 - o.1))
        .collect();
    let moved_so_far = spread.clone();
    for (j, v) in push.iter().enumerate().take(last).skip(1) {
        if v.0.hypot(v.1) <= 0.0 {
            continue;
        }
        let have = moved_so_far.get(j).copied().unwrap_or((0.0, 0.0));
        let v = &(have.0 + v.0, have.1 + v.1);
        let height = v.0.hypot(v.1);
        let half = (TAPER_PER_M * height).max(TAPER_M);
        let reach = usize::try_from(steps(half)).unwrap_or(1);
        let lo = j.saturating_sub(reach).max(1);
        let hi = (j + reach).min(last - 1);
        for (i, slot) in spread.iter_mut().enumerate().take(hi + 1).skip(lo) {
            let w = 1.0
                - f64::from(u32::try_from(i.abs_diff(j)).unwrap_or(0))
                    / f64::from(u32::try_from(reach).unwrap_or(1) + 1);
            if height * w > slot.0.hypot(slot.1) {
                *slot = (v.0 * w, v.1 * w);
            }
        }
    }
    for _ in 0..2 {
        let before = spread.clone();
        for (i, slot) in spread.iter_mut().enumerate() {
            if i == 0 || i == last {
                continue;
            }
            let lo = i.saturating_sub(6);
            let hi = (i + 6).min(last);
            let n = f64::from(u32::try_from(hi - lo + 1).unwrap_or(1));
            let sum = before
                .iter()
                .take(hi + 1)
                .skip(lo)
                .fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
            *slot = (sum.0 / n, sum.1 / n);
        }
    }
    spread
}

/// The line `rail` moved sideways away from the roads of `around` that it is closer to than `clearance` (a single track's bed): see
/// [`push_from_roads_with`], with the room measured on `rail` itself.
#[must_use]
pub fn push_from_roads(
    rail: &[Pt],
    around: &Surroundings,
    clearance: f64,
    acceptable: &dyn Fn(&[Pt]) -> bool,
) -> Option<(Vec<Pt>, f64)> {
    let targets = around.targets(rail, crate::rail::RAIL_BED_SINGLE_M / 2.0, clearance);
    push_from_roads_with(rail, around, &targets, acceptable)
}

/// The line `rail` moved sideways away from the roads of `around` that it is closer to than `targets` asks (the room fixed on
/// `rail` as it is, [`Surroundings::targets`]). Nothing is moved within [`LEAD_M`] of either end (a switch, a bridge, a join to the
/// stretch before or after, a cut at the map's edge), and from there the move may grow by a metre in 25 m, so the heading at both
/// ends stays the line's own; a sample that needs more than that moves as far as it may. The move is spread over at least
/// `TAPER_M` metres (25 m for each metre of push) on each side and smoothed so that the line bends gently away. The moved line is
/// kept only when what it lacks in all ([`summed`]) is less than what `rail` lacks, and when `acceptable` takes it (the build asks
/// whether it stands in water the line did not). Returns the new line and the furthest any point of `rail` lies from it; `None`
/// when nothing is short, when nothing could be moved, and when the move is refused.
#[must_use]
pub fn push_from_roads_with(
    rail: &[Pt],
    around: &Surroundings,
    targets: &Targets,
    acceptable: &dyn Fn(&[Pt]) -> bool,
) -> Option<(Vec<Pt>, f64)> {
    let before = summed(&shortfalls_against(rail, targets, around));
    if before <= 0.0 {
        return None;
    }
    let base = densify(rail);
    let mut line = base.clone();
    if line.is_empty() || base.len() != targets.samples.len() {
        return None;
    }
    // how far each sample may be moved: nothing within the lead of an end, then the push grows with the distance from it, so
    // the heading at both ends stays the line's own
    let mut along = vec![0.0_f64; line.len()];
    for k in 1..line.len() {
        let (a, b) = (base.get(k - 1).copied()?, base.get(k).copied()?);
        let before = along.get(k - 1).copied()?;
        if let Some(slot) = along.get_mut(k) {
            *slot = before + (b.0 - a.0).hypot(b.1 - a.1);
        }
    }
    let total = along.last().copied().unwrap_or(0.0);
    let allowed: Vec<f64> = along
        .iter()
        .map(|a| ((a.min(total - a) - LEAD_M) / TAPER_PER_M).max(0.0))
        .collect();
    for _ in 0..4 {
        if shortfalls_against(&line, targets, around).is_empty() {
            break;
        }
        let mut push = needed_push(&line, &base, targets, around, &allowed);
        // a short brush with a road is not worth a kink: only runs of MIN_RUN_SAMPLES and more, and never at a held end
        let mut k = 0;
        while k < push.len() {
            if push.get(k).is_some_and(|v| v.0.hypot(v.1) > 0.0) {
                let end = (k..push.len())
                    .find(|&j| push.get(j).is_none_or(|v| v.0.hypot(v.1) <= 0.0))
                    .unwrap_or(push.len());
                if end - k < MIN_RUN_SAMPLES {
                    for v in push.iter_mut().take(end).skip(k) {
                        *v = (0.0, 0.0);
                    }
                }
                k = end;
            } else {
                k += 1;
            }
        }
        let spread = spread_field(&line, &base, &push);
        for (((p, s), origin), cap) in line.iter_mut().zip(&spread).zip(&base).zip(&allowed) {
            p.0 = origin.0 + s.0;
            p.1 = origin.1 + s.1;
            // never further from the line it was than the cap, nor than the end's lead allows
            let off = (p.0 - origin.0).hypot(p.1 - origin.1);
            let limit = MAX_PUSH_M.min(*cap);
            if off > limit {
                let k = limit / off;
                *p = (
                    origin.0 + (p.0 - origin.0) * k,
                    origin.1 + (p.1 - origin.1) * k,
                );
            }
        }
    }
    let moved = base
        .iter()
        .filter_map(|p| nearest(*p, &line).map(|(_, d)| d))
        .fold(0.0, f64::max);
    // nothing was moved (every run was a brush, or the ends hold it): the line stays what it was, not a densified copy of it
    if moved < 0.01 {
        return None;
    }
    // the move must lessen what is short in all (a move towards another road only shifts it), and the caller must take it
    let after = summed(&shortfalls_against(&line, targets, around));
    if after >= before - 1e-6 || !acceptable(&line) {
        return None;
    }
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
