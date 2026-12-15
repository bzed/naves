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

/// How much closer than its room a track may be to a road before it is short, in metres: a centimetre is no shortfall (a moved line
/// lands on its target to the rounding of the move).
pub(crate) const SHORT_TOLERANCE_M: f64 = 0.01;

/// The smallest sine of the angle between a road and a railway at which the road crosses the railway (R59, R61): a road that
/// crosses or ends at less than 11.5 degrees runs along the track and has no crossing zone there.
const CROSSING_MIN_SINE: f64 = 0.2;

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
    /// Whether the first and the last point of `line` is an end of the road (a node no other road meets): only there is a road
    /// that stops beside a railway a crossing at the foot of its end (R61). A stretch that ends at a junction goes on as the
    /// other roads there.
    pub ends: [bool; 2],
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

/// The room a line needs from one neighbour of [`Surroundings`] ([`Surroundings::targets_with`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Need {
    /// As from a road: the clearance, and the slope of the ground to it.
    Road,
    /// This distance from the track's centre to the neighbour's edge, in metres.
    Fixed(f64),
    /// None: the neighbour is the line's own (its platform).
    Nothing,
}

impl Surroundings {
    /// The surroundings of `rails` (every railway line of the map, bridges and tunnels included) with the `roads` (vehicle roads as
    /// placed, no bridges or tunnels): at each crossing of a road with any of the lines, the zone is the part of the line, on both
    /// sides, up to the first place where the road's edge is `clearance` away from it ([`RAIL_ROAD_CLEARANCE_M`]). A road that ends
    /// (see [`Neighbour::ends`]) within its half width and 5 m of a line crosses it at the foot of its end.
    #[must_use]
    pub fn new(roads: Vec<Neighbour>, rails: &[Vec<Pt>], clearance: f64) -> Self {
        let dense: Vec<Vec<Pt>> = rails.iter().map(|l| densify(l)).collect();
        let zones = roads
            .iter()
            .map(|road| {
                let mut out = Vec::new();
                for (line, samples) in rails.iter().zip(&dense) {
                    for q in lines_cross_at(line, &road.line) {
                        let along = nearest_segment(q, &road.line);
                        if let Some(reach) = zone_reach(q, samples, road, clearance, along) {
                            out.push((q, reach));
                        }
                    }
                    // a road that ends at the line (a true end, R61): a crossing at the foot of its end, at the angle of its
                    // last metres
                    let first = road.ends[0]
                        .then(|| end_heading(road.line.iter().copied()))
                        .flatten();
                    let last = road.ends[1]
                        .then(|| end_heading(road.line.iter().rev().copied()))
                        .flatten();
                    for (end, along) in [first, last].into_iter().flatten() {
                        let end = &end;
                        if let Some((q, d)) = nearest(*end, line)
                            && d <= road.half_width + END_CROSSING_M
                            && !out
                                .iter()
                                .any(|(at, _): &(Pt, f64)| (at.0 - q.0).hypot(at.1 - q.1) < 1e-6)
                            && let Some(reach) =
                                zone_reach(q, samples, road, clearance, Some(along))
                        {
                            out.push((q, reach));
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

    /// These surroundings with the neighbours `extra` too (the platforms), which no line crosses: their room is asked with
    /// [`Surroundings::targets_with`].
    #[must_use]
    pub fn including(mut self, extra: Vec<Neighbour>) -> Self {
        self.zones.extend(extra.iter().map(|_| Vec::new()));
        self.roads.extend(extra);
        self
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
    /// at the track to the road's surface (the ground at its centre line) and the ditch, if that is more; never more than the reach.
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
        // the road's surface: the ground at its centre line (a road is level across within its cross fall)
        let rise = base.sample_game(p.0, p.1) - base.sample_game(q.0, q.1);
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
        self.targets_with(rail, bed_half, clearance, &|_| Need::Road)
    }

    /// [`Surroundings::targets`] with the room `need` gives for each neighbour (by its index).
    #[must_use]
    pub fn targets_with(
        &self,
        rail: &[Pt],
        bed_half: f64,
        clearance: f64,
        need: &dyn Fn(usize) -> Need,
    ) -> Targets {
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
                        if d - road.half_width > CLEARANCE_REACH_M + MAX_PUSH_M {
                            return None;
                        }
                        match need(i) {
                            Need::Road => {
                                Some((i, self.required(*p, road, q, d, bed_half, clearance)))
                            }
                            Need::Fixed(room) => Some((i, room)),
                            Need::Nothing => None,
                        }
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

    /// Whether the point `at` lies in the crossing zone of road `index` (its reach has a sample added already, see `zone_reach`).
    fn in_zone(&self, index: usize, at: Pt) -> bool {
        self.zones.get(index).is_some_and(|zones| {
            zones
                .iter()
                .any(|(q, reach)| (q.0 - at.0).hypot(q.1 - at.1) <= *reach)
        })
    }
}

/// Where the line `line` crosses the road `road` as a road crosses a railway (at an angle whose sine is the floor of the crossing zones (0.2) or
/// more, R61), and how far along the line from each crossing the road's surface and `margin` reach: (half width + `margin`) /
/// the sine. A road that crosses at a shallower angle runs along the line and gives nothing.
#[must_use]
pub fn crossing_spans(line: &[Pt], road: &Neighbour, margin: f64) -> Vec<(Pt, f64)> {
    lines_cross_at(line, &road.line)
        .into_iter()
        .filter_map(|q| {
            let r = nearest_segment(q, line)?;
            let a = nearest_segment(q, &road.line)?;
            let lengths = r.0.hypot(r.1) * a.0.hypot(a.1);
            if lengths <= 0.0 {
                return None;
            }
            let sine = ((r.0 * a.1 - r.1 * a.0) / lengths).abs();
            (sine >= CROSSING_MIN_SINE).then(|| (q, (road.half_width + margin) / sine))
        })
        .collect()
}

/// How far back from a road's end its heading there is taken, in metres (R61): the last segment alone may be a short bend.
const END_HEADING_M: f64 = 10.0;

/// The end of a line given from its end (`points`, the end first) and the direction from the point [`END_HEADING_M`] back along
/// the line (or its other end, on a shorter line) to it; `None` for a line of fewer than two points or no length.
fn end_heading(mut points: impl Iterator<Item = Pt>) -> Option<(Pt, Pt)> {
    let end = points.next()?;
    let mut at = end;
    let mut walked = 0.0;
    let mut back = None;
    for p in points {
        let length = (p.0 - at.0).hypot(p.1 - at.1);
        if walked + length >= END_HEADING_M && length > 0.0 {
            let t = (END_HEADING_M - walked) / length;
            back = Some((at.0 + t * (p.0 - at.0), at.1 + t * (p.1 - at.1)));
            break;
        }
        walked += length;
        at = p;
        back = Some(p);
    }
    let back = back?;
    let along = (end.0 - back.0, end.1 - back.1);
    (along.0.hypot(along.1) > 0.0).then_some((end, along))
}

/// The direction of the segment of `line` nearest to `p`.
pub(crate) fn nearest_segment(p: Pt, line: &[Pt]) -> Option<Pt> {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((dist_to_segment(p, *a, *b).1, (b.0 - a.0, b.1 - a.1))),
            _ => None,
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, d)| d)
}

/// How far from the crossing `q` the line `samples` (which passes through it) stays within `clearance` of the edge of `road`, in
/// metres: the walk outward along the line on both sides until the edge distance first reaches the clearance, and never further
/// than a road crossing at the angle between the line and the road's direction `along` there leaves that room (R59):
/// (`clearance` + the road's half width) / the sine of the angle, and a sample. `None`, no zone, where the sine is less than
/// [`CROSSING_MIN_SINE`]: the road runs along the line (R61).
pub(crate) fn zone_reach(
    q: Pt,
    samples: &[Pt],
    road: &Neighbour,
    clearance: f64,
    along: Option<Pt>,
) -> Option<f64> {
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
        return Some(0.0);
    };
    // the line's direction at the crossing, from the samples either side of it
    let rail = samples
        .get(start.saturating_sub(1))
        .zip(samples.get((start + 1).min(samples.len().saturating_sub(1))))
        .map(|(a, b)| (b.0 - a.0, b.1 - a.1));
    let sine = rail.zip(along).map_or(1.0, |(r, a)| {
        let lengths = r.0.hypot(r.1) * a.0.hypot(a.1);
        if lengths > 0.0 {
            ((r.0 * a.1 - r.1 * a.0) / lengths).abs()
        } else {
            1.0
        }
    });
    if sine < CROSSING_MIN_SINE {
        return None;
    }
    let cap = (clearance + road.half_width) / sine + STEP_M;
    let reach = |indices: &mut dyn Iterator<Item = usize>| {
        let mut far = 0.0_f64;
        for i in indices {
            let Some(p) = samples.get(i) else { break };
            let d = (p.0 - q.0).hypot(p.1 - q.1);
            if d > cap {
                far = cap;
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
    Some(forward.max(backward))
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
pub(crate) fn nearest(at: Pt, line: &[Pt]) -> Option<(Pt, f64)> {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(dist_to_segment(at, *a, *b)),
            _ => None,
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The distance of `at` from the line `line`; `None` for a line of fewer than two points.
#[must_use]
pub fn distance_to(at: Pt, line: &[Pt]) -> Option<f64> {
    nearest(at, line).map(|(_, d)| d)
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

/// The line `line` with a point every [`STEP_M`] metres at most (the given points kept), and its last point last.
#[must_use]
pub fn densify(line: &[Pt]) -> Vec<Pt> {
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
    shortfalls_within(line, targets, around, SHORT_TOLERANCE_M)
}

/// [`shortfalls_against`] where a sample is short when it is closer than its room by more than `tolerance`.
fn shortfalls_within(
    line: &[Pt],
    targets: &Targets,
    around: &Surroundings,
    tolerance: f64,
) -> Vec<Shortfall> {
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
                if edge < need - tolerance {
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
pub const MAX_PUSH_M: f64 = 8.0;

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
    // what is short in all is compared without the tolerance: a move must not trade a shortfall below it for one above it
    let before = summed(&shortfalls_within(rail, targets, around, 0.0));
    if shortfalls_against(rail, targets, around).is_empty() {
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
    let after = summed(&shortfalls_within(&line, targets, around, 0.0));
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
    platform_shortfall_joined(centre, roads, tracks, &[], &[])
}

/// How far the joined track of a platform may come closer to a platform piece than the platform's own track, in metres: the
/// collinear continuation of the own track, at the platform's end, is as far from it as the own track.
pub const PLATFORM_JOINED_SLACK_M: f64 = 0.05;

/// [`platform_shortfall`] with the `joined` tracks too: the tracks that share a node with the platform's own track `own` (its
/// continuation, a loop or a branch from its switches). They are other tracks, but the continuation runs on into the platform's
/// line: of them only the platform's own offset is asked (the distance of `centre` from `own`, less
/// [`PLATFORM_JOINED_SLACK_M`]), so that the continuation passes and a loop or a branch that swings toward the platform does not
/// (ruling R54).
#[must_use]
pub fn platform_shortfall_joined(
    centre: (f64, f64),
    roads: &[Neighbour],
    tracks: &[&[(f64, f64)]],
    own: &[(f64, f64)],
    joined: &[&[(f64, f64)]],
) -> Option<f64> {
    let offset = nearest(centre, own).map(|(_, d)| d - PLATFORM_JOINED_SLACK_M);
    let from_joined = joined.iter().filter_map(|t| {
        let (_, d) = nearest(centre, t)?;
        Some(offset? - d)
    });
    platform_room(centre, roads, tracks)
        .chain(from_joined)
        .filter(|s| *s > 1e-6)
        .max_by(f64::total_cmp)
}

/// The shortfalls of [`platform_shortfall`], unfiltered: one for each road and other track.
fn platform_room<'a>(
    centre: (f64, f64),
    roads: &'a [Neighbour],
    tracks: &'a [&'a [(f64, f64)]],
) -> impl Iterator<Item = f64> + 'a {
    let need = crate::rail::PLATFORM_HALF_WIDTH_M + PLATFORM_CLEAR_M;
    let from_roads = roads.iter().filter_map(move |r| {
        let (_, d) = nearest(centre, &r.line)?;
        Some(need - (d - r.half_width))
    });
    let from_tracks = tracks.iter().filter_map(move |t| {
        let (_, d) = nearest(centre, t)?;
        Some(need + crate::rail::RAIL_BED_SINGLE_M / 2.0 - d)
    });
    from_roads.chain(from_tracks)
}

/// The widest a run of the ground between a bed and a road is cut into, in metres: one strip of [`earthwork_between`] for each.
const EARTHWORK_STRIP_M: f64 = 1.0;

/// The most a strip of [`earthwork_between`] stands above or below the next one, in metres: below the conform's conflict tolerance,
/// so that two strips that touch are no clash.
const EARTHWORK_STEP_M: f64 = 0.25;

/// The most the line from a track to a road may lean from the track's normal for the road to run beside it (sine of 25 degrees):
/// near a crossing the road's nearest point lies along the track, and the ground there is the crossing's.
const BESIDE_SINE: f64 = 0.42;

/// The ground between a railway's bed and a road that runs beside it, as strips the terrain is shaped to (ruling R52, maintainer
/// finding 2: "check the space of the terrain and earth-work if it doesn't fit"). `profile` is the solved profile of one stretch
/// (its centre line with the rail's height), `bed_half` half its bed, `roads` the roads beside it and `road_height` the solved
/// height of road `i` at a point of its centre line (`None` where it has none).
///
/// Where a road's edge lies between `bed_half` and [`CLEARANCE_REACH_M`] from the track, square to it, the ground from the bed's
/// edge to the road's edge becomes one slope from the rail's height to the road's: strips side by side along the run, each at the
/// height of its place on that slope, no wider than 1 m and no more than 0.25 m above the next.
/// They lie inside neither the bed nor the road, so neither is cut away (the conform gives a place inside a strip's width to that
/// strip, before any shoulder ring); their rank is the lowest. The slope is within the rail's cut or fill limit where the track has
/// its clearance ([`Surroundings::targets`]); where it has not, the shortfall is reported by the build.
#[must_use]
pub fn earthwork_between(
    profile: &[(f64, f64, f64)],
    bed_half: f64,
    roads: &[Neighbour],
    road_height: &dyn Fn(usize, Pt) -> Option<f64>,
) -> Vec<crate::profile::RoadStrip> {
    let samples = profile_samples(profile);
    let beside: Vec<Option<Beside>> = (0..samples.len())
        .map(|j| beside_at(&samples, j, bed_half, roads, road_height))
        .collect();
    let mut out = Vec::new();
    let mut k = 0;
    while k < beside.len() {
        let Some(road) = beside.get(k).copied().flatten().map(|b| b.road) else {
            k += 1;
            continue;
        };
        let end = (k..beside.len())
            .find(|&j| {
                beside
                    .get(j)
                    .copied()
                    .flatten()
                    .is_none_or(|b| b.road != road)
            })
            .unwrap_or(beside.len());
        let run: Vec<((f64, f64, f64), Beside)> = (k..end)
            .filter_map(|j| Some((*samples.get(j)?, beside.get(j).copied().flatten()?)))
            .collect();
        k = end;
        if run.len() >= 2 {
            out.extend(run_strips(&run, bed_half));
        }
    }
    out
}

/// A sample of a railway's profile with a road beside it ([`earthwork_between`]).
#[derive(Debug, Clone, Copy)]
struct Beside {
    /// The index of the road.
    road: usize,
    /// The way from the track to the road (a unit vector).
    dir: Pt,
    /// The distance from the track's centre to the road's edge, in metres.
    edge: f64,
    /// The height of the rail's profile.
    rail: f64,
    /// The height of the road.
    surface: f64,
}

/// `profile` with a point every 2 m at most, the heights between its points interpolated.
fn profile_samples(profile: &[(f64, f64, f64)]) -> Vec<(f64, f64, f64)> {
    let mut samples: Vec<(f64, f64, f64)> = Vec::new();
    for w in profile.windows(2) {
        let [a, b] = w else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        let n = (length / 2.0).ceil().clamp(1.0, 1.0e5);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a step count clamped to a sane range above"
        )]
        let n = n as u32;
        for k in 0..n {
            let t = f64::from(k) / f64::from(n);
            samples.push((
                a.0 + t * (b.0 - a.0),
                a.1 + t * (b.1 - a.1),
                a.2 + t * (b.2 - a.2),
            ));
        }
    }
    if let Some(last) = profile.last() {
        samples.push(*last);
    }
    samples
}

/// The road of `roads` nearest beside sample `j` of `samples`: its edge between half the bed and [`CLEARANCE_REACH_M`] from the track,
/// square to the track within [`BESIDE_SINE`], with a solved height.
fn beside_at(
    samples: &[(f64, f64, f64)],
    j: usize,
    bed_half: f64,
    roads: &[Neighbour],
    road_height: &dyn Fn(usize, Pt) -> Option<f64>,
) -> Option<Beside> {
    let p = samples.get(j)?;
    let before = samples.get(j.saturating_sub(1))?;
    let after = samples.get((j + 1).min(samples.len().saturating_sub(1)))?;
    let (tx, ty) = (after.0 - before.0, after.1 - before.1);
    let along = tx.hypot(ty);
    if along <= 1e-9 {
        return None;
    }
    let mut best: Option<Beside> = None;
    for (i, road) in roads.iter().enumerate() {
        let Some((q, d)) = nearest((p.0, p.1), &road.line) else {
            continue;
        };
        let edge = d - road.half_width;
        if d <= 1e-9 || edge <= bed_half + 0.5 || edge > CLEARANCE_REACH_M {
            continue;
        }
        let dir = ((q.0 - p.0) / d, (q.1 - p.1) / d);
        if ((dir.0 * tx + dir.1 * ty) / along).abs() > BESIDE_SINE
            || best.is_some_and(|b| b.edge <= edge)
        {
            continue;
        }
        if let Some(surface) = road_height(i, q) {
            best = Some(Beside {
                road: i,
                dir,
                edge,
                rail: p.2,
                surface,
            });
        }
    }
    best
}

/// The strips of one run of samples beside one road ([`earthwork_between`]).
fn run_strips(run: &[((f64, f64, f64), Beside)], bed_half: f64) -> Vec<crate::profile::RoadStrip> {
    let gap_min = run
        .iter()
        .map(|r| r.1.edge - bed_half)
        .fold(f64::INFINITY, f64::min);
    let gap_max = run.iter().map(|r| r.1.edge - bed_half).fold(0.0, f64::max);
    let rise_max = run
        .iter()
        .map(|r| (r.1.surface - r.1.rail).abs())
        .fold(0.0, f64::max);
    let count = (gap_max / EARTHWORK_STRIP_M)
        .ceil()
        .max((rise_max / EARTHWORK_STEP_M).ceil())
        .clamp(1.0, 64.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a strip count clamped to 1..=64 above"
    )]
    let count = count as u32;
    let width = f64::from(count);
    let half_width = (gap_min / width / 2.0 - 0.01).max(0.05);
    (0..count)
        .map(|n| {
            let f = (f64::from(n) + 0.5) / width;
            let joints: Vec<(f64, f64, f64)> = run
                .iter()
                .map(|(p, b)| {
                    let off = bed_half + f * (b.edge - bed_half);
                    (
                        p.0 + b.dir.0 * off,
                        p.1 + b.dir.1 * off,
                        b.rail + f * (b.surface - b.rail),
                    )
                })
                .collect();
            crate::profile::RoadStrip {
                slots: vec![0; joints.len().saturating_sub(1)],
                joints,
                bridge: Vec::new(),
                junction: Vec::new(),
                side_slope: Vec::new(),
                half_width,
                rank: 0,
            }
        })
        .collect()
}
