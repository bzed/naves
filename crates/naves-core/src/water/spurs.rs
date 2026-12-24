// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Waterways drawn across a spur move into lower ground (water plan Task 8b).
//!
//! The level of water never rises going downstream, so a line that OpenStreetMap draws over a rise is trenched through
//! it. A **stretch** is a run of a reach whose own ground stands more than [`SPUR_OVER_M`] above its bank top. Around
//! each, with a run-out of 48 m either side, a dynamic programme chooses how far to the side of the drawn line
//! the water runs at every station, at most [`SPUR_MOVE_M`], changing by one step of 2 m at a time, so
//! that the path is continuous and joins the old line without a kink. No end of a reach moves (a source, a confluence, a
//! lake end and a node stay), nor does a step or a culvert run. Stretches whose run-outs meet are moved as one; where
//! that finds nothing, each is tried on its own.
//!
//! The path is taken only where it is a real gain: less height above the bank top and less to cut, no new stretch, and
//! the level at the end of the run-out at most a quarter of a metre lower than before, so that little further down
//! changes. Where a stretch stays
//! over [`SPUR_OVER_M`] the cut must fall to [`SPUR_CUT_GAIN`] of what it was. A path that would gain or lose a
//! crossing with a road or a railway is not taken; neither is one that enters a lake, a river area or the channel of
//! another reach, or crosses itself or another reach. A road or a railway it does not cross keeps 8 m beyond
//! half the channel, so that the corridor step is left the room to keep them apart. A stretch that does not move keeps its trench, which the carve
//! tells as before.
//!
//! No input makes it panic: a reach of no length or with a point that is no number is left as it is, and ground with no
//! height is no ground to move to. The same input gives the same output.

use serde::{Deserialize, Serialize};

use crate::corridor::{Channel, Pt};
use crate::heightmap::Heightmap;
use crate::rail::point_along;
use crate::railgraph::nearest_on_segment;
use crate::roadnet::lines_cross_at;
use crate::water::levels::{Levels, profile_along, water_levels};
use crate::water::network::{FlowNetwork, Lake, Reach};

/// How far above its bank top the ground of a reach must stand before it is a stretch to move, in metres.
pub const SPUR_OVER_M: f64 = 5.0;

/// The furthest a stretch is moved from the drawn line, in metres.
pub const SPUR_MOVE_M: f64 = 20.0;

/// How much of the old cut a path may keep at most where it stays over [`SPUR_OVER_M`] somewhere, to be worth it.
pub const SPUR_CUT_GAIN: f64 = 0.75;

/// The room, beyond half its channel, that the path leaves to a road or a railway it does not cross, in metres: the
/// half width of the way and the margin the corridor step keeps between them.
const WAY_ROOM_M: f64 = 8.0;

/// The run-out either side of a stretch in which the path leaves the drawn line and joins it again, in metres.
const RUNOUT_M: f64 = 48.0;

/// The distance between two stations of the path along the drawn line, at most, in metres.
const STATION_M: f64 = 4.0;

/// The step of the offset to the side, in metres: one step a station, so the path turns gently.
const OFFSET_STEP_M: f64 = 2.0;

/// How much lower the level at the end of a run-out may come out than before, in metres.
const LEVEL_TOL_M: f64 = 0.25;

/// The step of the level under the drawn line's that a path keeps, in metres, and how many of them it may lie under it.
const DROP_STEP_M: f64 = 0.5;
const DROPS: usize = 48;

/// How far to each side of the line the cut is measured, in metres.
const SECTION_HALF_M: f64 = crate::water::beds::MAX_CUT_REACH_M;

/// How far the tangent the offsets stand square to is read either side of a place, in metres.
const TANGENT_M: f64 = 8.0;

/// From and to, in metres along a reach.
type Span = (f64, f64);

/// What the pass did to the water of a map.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SpurMoves {
    /// The reaches that moved.
    pub reaches: usize,
    /// The length of the path that leaves the drawn line, in metres.
    pub metres: f64,
    /// The places (stretches with their run-outs, overlapping ones as one) that moved.
    pub moved: usize,
    /// The places that stay because every path that gains would add or lose a crossing with a road or a railway.
    pub left_crossing: usize,
    /// The places that stay because no path within reach is a real gain.
    pub left_no_gain: usize,
}

/// `network` with the reaches that are drawn across a spur moved into lower ground, and what moved. `ways` are the lines
/// of the roads and the railways as drawn, whose crossings with the water the move keeps; `base` is the terrain.
#[must_use]
pub fn move_off_spurs(
    network: &FlowNetwork,
    ways: &[&[Pt]],
    base: &Heightmap,
) -> (FlowNetwork, SpurMoves) {
    let mut out = network.clone();
    let mut report = SpurMoves::default();
    let (levels, _) = water_levels(network, base);
    for index in 0..out.reaches.len() {
        let Some(reach) = out.reaches.get(index).filter(|r| !r.in_area) else {
            continue;
        };
        let stretches = stretches_of(reach, &levels, base);
        if stretches.is_empty() {
            continue;
        }
        let length = reach.length_m();
        // one window for the stretches whose run-outs meet; where that one stays, each stretch by itself
        let mut windows: Vec<(Span, Vec<Span>)> = Vec::new();
        for &(a, b) in &stretches {
            let own = ((a - RUNOUT_M).max(0.0), (b + RUNOUT_M).min(length));
            match windows.last_mut() {
                Some((all, parts)) if own.0 <= all.1 => {
                    all.1 = all.1.max(own.1);
                    parts.push(own);
                }
                _ => windows.push((own, vec![own])),
            }
        }
        let mut moved = false;
        // from the last window up, so that the places of the ones further up stay where they are
        for (window, parts) in windows.iter().rev() {
            let mut solve = |window: (f64, f64), out: &mut FlowNetwork| {
                let outcome = out.reaches.get(index).map(|reach| {
                    Site {
                        reach,
                        network: out,
                        ways,
                        base,
                        levels: &levels,
                        window,
                        stretches: &stretches,
                    }
                    .solve()
                });
                match outcome {
                    Some(Outcome::Moved(next, metres)) => {
                        if let Some(reach) = out.reaches.get_mut(index) {
                            *reach = *next;
                            report.metres += metres;
                            moved = true;
                        }
                        None
                    }
                    outcome => Some(outcome.is_some_and(|o| matches!(o, Outcome::Crossing))),
                }
            };
            let Some(crossing) = solve(*window, &mut out) else {
                report.moved += 1;
                continue;
            };
            // the stretches one by one, each up to where the one below it left the line
            let mut limit = window.1;
            let mut any = false;
            if parts.len() > 1 {
                for &(from, to) in parts.iter().rev() {
                    let part = (from, to.min(limit));
                    if part.1 - part.0 > STATION_M && solve(part, &mut out).is_none() {
                        report.moved += 1;
                        limit = from;
                        any = true;
                    }
                }
            }
            if !any && crossing {
                report.left_crossing += 1;
            } else if !any {
                report.left_no_gain += 1;
            }
        }
        report.reaches += usize::from(moved);
    }
    (out, report)
}

/// The runs of `reach`, in metres along it, whose ground stands more than [`SPUR_OVER_M`] above its bank top, read every
/// metre.
#[must_use]
pub fn stretches_of(reach: &Reach, levels: &Levels, base: &Heightmap) -> Vec<(f64, f64)> {
    let length = reach.length_m();
    if !(length.is_finite() && length > 0.0)
        || reach
            .points
            .iter()
            .any(|p| !(p.0.is_finite() && p.1.is_finite()))
    {
        return Vec::new();
    }
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut open: Option<f64> = None;
    let mut s = 0.0;
    loop {
        let at = point_along(&reach.points, s);
        let over = levels
            .bank_top(&reach.id, s)
            .is_some_and(|bank| f64::from(base.sample(at.0, at.1).height) - bank > SPUR_OVER_M);
        match (over, open) {
            (true, None) => open = Some(s),
            (false, Some(from)) => {
                out.push((from, s));
                open = None;
            }
            _ => {}
        }
        if s >= length {
            break;
        }
        s = (s + 1.0).min(length);
    }
    if let Some(from) = open {
        out.push((from, length));
    }
    out
}

enum Outcome {
    Moved(Box<Reach>, f64),
    Crossing,
    NoGain,
}

/// What the water of a line over its window comes to: the height of the ground over the bank top along it, the cut, the
/// places (in metres along the line) over [`SPUR_OVER_M`], and the bank top at its end.
struct Measure {
    excess: f64,
    cut: f64,
    over: Vec<f64>,
    end: f64,
}

/// A station of the drawn line: its bank top and its places to the sides.
struct Station {
    bank: f64,
    places: Vec<Option<Place>>,
}

/// A place a path may stand at.
struct Place {
    ground: f64,
    /// The highest the bank top of water there can be.
    low: f64,
    across: Vec<f64>,
}

/// One place to move: the window of `reach` from `window.0` to `window.1` metres along it.
struct Site<'a> {
    reach: &'a Reach,
    network: &'a FlowNetwork,
    ways: &'a [&'a [Pt]],
    base: &'a Heightmap,
    levels: &'a Levels,
    window: (f64, f64),
    stretches: &'a [(f64, f64)],
}

impl Site<'_> {
    fn ground(&self, p: Pt) -> f64 {
        f64::from(self.base.sample(p.0, p.1).height)
    }

    fn bank(&self, s: f64) -> Option<f64> {
        self.levels.bank_top(&self.reach.id, s)
    }

    /// The unit vector square to the drawn line at `s`.
    fn normal(&self, s: f64) -> Pt {
        let a = point_along(&self.reach.points, (s - TANGENT_M).max(0.0));
        let b = point_along(&self.reach.points, s + TANGENT_M);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len > 0.0 {
            (-dy / len, dx / len)
        } else {
            (0.0, 0.0)
        }
    }

    fn beside(&self, s: f64, offset: f64) -> Pt {
        let p = point_along(&self.reach.points, s);
        let n = self.normal(s);
        (p.0 + n.0 * offset, p.1 + n.1 * offset)
    }

    fn bed_half(&self) -> f64 {
        let cell = f64::from(self.base.cell_m);
        let bed = self.reach.channel.bed_m;
        if bed < 2.0 * cell {
            cell / 2.0
        } else {
            bed / 2.0
        }
    }

    /// The ground across the line at `p`, square to `n`, every [`OFFSET_STEP_M`], each raised by what the channel
    /// lies under a bank top there: what stands above a bank top of `z` is the cut at that point.
    fn across(&self, p: Pt, n: Pt) -> Vec<f64> {
        let Channel {
            depth_m,
            bank_slope,
            ..
        } = self.reach.channel;
        let bed_half = self.bed_half();
        let mut out = Vec::new();
        let mut x = -SECTION_HALF_M;
        while x <= SECTION_HALF_M {
            let under = (x.abs() - bed_half).max(0.0) * bank_slope - depth_m;
            out.push(self.ground((p.0 + n.0 * x, p.1 + n.1 * x)) - under);
            x += OFFSET_STEP_M;
        }
        out
    }

    /// The area of the cut across the line at `p`, square to `n`, under a bank top of `bank`, in square metres.
    fn section(&self, p: Pt, n: Pt, bank: f64) -> f64 {
        self.across(p, n)
            .iter()
            .map(|&up| (up - bank).max(0.0))
            .sum::<f64>()
            * OFFSET_STEP_M
    }

    /// The lowest the bank top is held to at `p`, the line running square to `n` there: the ground at `p`, and that of
    /// the two crests of its banks built up as far as a bank is.
    fn low(&self, p: Pt, n: Pt) -> f64 {
        let out = self.bed_half() + f64::from(self.base.cell_m);
        [-out, out]
            .iter()
            .map(|x| {
                self.ground((p.0 + n.0 * x, p.1 + n.1 * x)) + crate::water::beds::BANK_BUILD_MAX_M
            })
            .fold(self.ground(p), f64::min)
    }

    /// Whether the water at `p`, moved there from `old`, would be somewhere it may not be.
    fn blocked(&self, p: Pt, old: Pt, rooms: &[(&[Pt], f64)], lakes: &[&Lake]) -> bool {
        let extent = f64::from(self.base.size.saturating_sub(1)) * f64::from(self.base.cell_m);
        if p.0 < 0.0 || p.1 < 0.0 || p.0 > extent || p.1 > extent || !self.ground(p).is_finite() {
            return true;
        }
        if lakes.iter().any(|lake| lake.holds(p) && !lake.holds(old)) {
            return true;
        }
        rooms.iter().any(|&(line, clear)| {
            let now = distance_to(line, p);
            now < clear && now < distance_to(line, old) - 0.01
        })
    }

    /// The places of the stations `at` at every offset up to [`SPUR_MOVE_M`]; none where the water may not be.
    fn places(
        &self,
        at: &[f64],
        held: &[(f64, f64)],
        rooms: &[(&[Pt], f64)],
        lakes: &[&Lake],
    ) -> Vec<Station> {
        let side = whole(SPUR_MOVE_M / OFFSET_STEP_M);
        at.iter()
            .map(|&s| {
                let n = self.normal(s);
                let old = point_along(&self.reach.points, s);
                let bank = self.bank(s).unwrap_or(f64::NAN);
                let stays = held.iter().any(|&(a, b)| s >= a && s <= b);
                let places = (0..=2 * side)
                    .map(|o| {
                        let x = (number(o) - number(side)) * OFFSET_STEP_M;
                        let p = (old.0 + n.0 * x, old.1 + n.1 * x);
                        if o != side && (stays || self.blocked(p, old, rooms, lakes)) {
                            return None;
                        }
                        let ground = self.ground(p);
                        // on the drawn line the level is the one the water has
                        let low = if o == side { bank } else { self.low(p, n) };
                        (ground.is_finite() && bank.is_finite()).then(|| Place {
                            ground,
                            low,
                            across: self.across(p, n),
                        })
                    })
                    .collect();
                Station { bank, places }
            })
            .collect()
    }

    /// The offsets of the best path over `stations`, at most `most` from the drawn line, or `None` where there is none.
    ///
    /// The level of the water never rises again, so it is part of what a path has come to at a station: how far it lies
    /// under the bank top the drawn line has there, in steps of [`DROP_STEP_M`]. The path ends at the drawn line's level.
    fn path(&self, stations: &[Station], most: f64) -> Option<Vec<f64>> {
        let side = whole(SPUR_MOVE_M / OFFSET_STEP_M);
        let width = 2 * side + 1;
        let offset = |o: usize| (number(o) - number(side)) * OFFSET_STEP_M;
        let step =
            (self.window.1 - self.window.0) / number(stations.len().saturating_sub(1).max(1));
        // a state is the offset, the change that led to it (-1, 0, 1; the change moves by one at most) and the drop
        let state = |o: usize, d: usize, k: usize| (o * 3 + d) * DROPS + k;
        let mut total: Vec<f64> = vec![f64::INFINITY; width * 3 * DROPS];
        *total.get_mut(state(side, 1, 0))? = 0.0;
        let mut back: Vec<Vec<usize>> = Vec::with_capacity(stations.len());
        for pair in stations.windows(2) {
            let [before, here] = pair else { continue };
            let mut next = vec![f64::INFINITY; total.len()];
            let mut from = vec![0_usize; total.len()];
            for (o, now) in here.places.iter().enumerate() {
                let Some(now) = now.as_ref().filter(|_| offset(o).abs() <= most + 0.01) else {
                    continue;
                };
                let fixed = 10.0 * now.ground + 0.5 * offset(o).abs();
                for d in 0..3 {
                    let Some(prev) = (o + 1).checked_sub(d).filter(|&prev| prev < width) else {
                        continue;
                    };
                    if !matches!(before.places.get(prev), Some(Some(_))) {
                        continue;
                    }
                    for was in d.saturating_sub(1)..=(d + 1).min(2) {
                        for k in 0..DROPS {
                            let here_at = state(prev, was, k);
                            let so_far = total.get(here_at).copied()?;
                            if !so_far.is_finite() {
                                continue;
                            }
                            let level = (before.bank - number(k) * DROP_STEP_M)
                                .min(here.bank)
                                .min(now.low);
                            let drop = whole((here.bank - level) / DROP_STEP_M - 0.5);
                            if drop >= DROPS {
                                continue;
                            }
                            let level = here.bank - number(drop) * DROP_STEP_M;
                            let cut: f64 = now
                                .across
                                .iter()
                                .map(|&up| (up - level).max(0.0))
                                .sum::<f64>()
                                * OFFSET_STEP_M;
                            let cost = cut - 10.0 * level
                                + fixed
                                + 200.0 * (now.ground - level - SPUR_OVER_M).max(0.0);
                            let into = state(o, d, drop);
                            let slot = next.get_mut(into)?;
                            if so_far + cost * step < *slot {
                                *slot = so_far + cost * step;
                                *from.get_mut(into)? = here_at;
                            }
                        }
                    }
                }
            }
            total = next;
            back.push(from);
        }
        // it ends on the line, running along it, at its level
        let mut now = state(side, 1, 0);
        if !total.get(now)?.is_finite() {
            return None;
        }
        let mut out = vec![0.0; stations.len()];
        for index in (0..stations.len()).rev() {
            *out.get_mut(index)? = offset(now / DROPS / 3);
            if index > 0 {
                now = *back.get(index - 1)?.get(now)?;
            }
        }
        Some(out)
    }

    /// The window of the line with the offsets `offsets` at the stations `at`, as (along the drawn line, the point).
    fn line(&self, at: &[f64], offsets: &[f64]) -> Vec<(f64, Pt)> {
        let offset_at = |s: f64| {
            let after = at
                .partition_point(|&a| a < s)
                .min(at.len().saturating_sub(1));
            let before = after.saturating_sub(1);
            let (Some(&a), Some(&b), Some(&x), Some(&y)) = (
                at.get(before),
                at.get(after),
                offsets.get(before),
                offsets.get(after),
            ) else {
                return 0.0;
            };
            if b > a {
                x + (y - x) * ((s - a) / (b - a)).clamp(0.0, 1.0)
            } else {
                y
            }
        };
        let mut places: Vec<f64> = vec![self.window.0, self.window.1];
        places.extend(
            vertex_alongs(&self.reach.points)
                .into_iter()
                .filter(|&s| s > self.window.0 && s < self.window.1),
        );
        // a station is a point of the new line only where the line leaves the drawn one beside it
        for (index, &s) in at.iter().enumerate() {
            let beside = [index.saturating_sub(1), index, index + 1]
                .iter()
                .any(|&k| offsets.get(k).is_some_and(|x| x.abs() > 0.0));
            if beside {
                places.push(s);
            }
        }
        places.sort_by(f64::total_cmp);
        places.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        places
            .into_iter()
            .map(|s| (s, self.beside(s, offset_at(s))))
            .collect()
    }

    fn measure(&self, line: &[Pt], start: f64) -> Option<Measure> {
        let part = Reach {
            points: line.to_vec(),
            ..self.reach.clone()
        };
        let bank = profile_along(&part, self.base, start)?;
        let end = bank.last()?.1;
        let length = part.length_m();
        let mut measure = Measure {
            excess: 0.0,
            cut: 0.0,
            over: Vec::new(),
            end,
        };
        let mut along = 0.0;
        while along < length {
            let p = point_along(line, along);
            let before = point_along(line, (along - TANGENT_M).max(0.0));
            let after = point_along(line, along + TANGENT_M);
            let len = (after.0 - before.0)
                .hypot(after.1 - before.1)
                .max(f64::MIN_POSITIVE);
            let n = (-(after.1 - before.1) / len, (after.0 - before.0) / len);
            let k = bank
                .partition_point(|&(at, _)| at < along)
                .min(bank.len() - 1);
            let top = bank.get(k)?.1;
            let over = self.ground(p) - top;
            if over > 0.0 {
                measure.excess += over;
            }
            if over > SPUR_OVER_M {
                measure.over.push(along);
            }
            if along.rem_euclid(2.0) < 0.5 {
                measure.cut += self.section(p, n, top) * 2.0;
            }
            along += 1.0;
        }
        Some(measure)
    }

    /// Whether the line `new` of the window is a real gain over the drawn one.
    fn gains(&self, old: &Measure, new: &[(f64, Pt)], start: f64) -> bool {
        let points: Vec<Pt> = new.iter().map(|&(_, p)| p).collect();
        let Some(now) = self.measure(&points, start) else {
            return false;
        };
        // where each place of the new line lies along the drawn one
        let alongs = vertex_alongs(&points);
        let drawn = |s: f64| {
            let k = alongs
                .partition_point(|&a| a < s)
                .clamp(1, alongs.len().max(2) - 1);
            let (Some(&low), Some(&high), Some(&(from, _)), Some(&(to, _))) =
                (alongs.get(k - 1), alongs.get(k), new.get(k - 1), new.get(k))
            else {
                return s;
            };
            if high > low {
                from + (to - from) * ((s - low) / (high - low))
            } else {
                to
            }
        };
        let none_new = now.over.iter().all(|&s| {
            let at = drawn(s);
            self.stretches
                .iter()
                .any(|&(a, b)| at >= a - STATION_M * 2.0 && at <= b + STATION_M * 2.0)
        });
        now.excess < old.excess
            && now.cut < old.cut
            && none_new
            && now.end >= old.end - LEVEL_TOL_M
            && (now.over.is_empty() || now.cut <= SPUR_CUT_GAIN * old.cut)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the tries and the checks of one window read in order"
    )]
    fn solve(&self) -> Outcome {
        let (from, to) = self.window;
        let stations = whole((to - from) / STATION_M) + 1;
        let at: Vec<f64> = (0..=stations)
            .map(|k| from + (to - from) * number(k) / number(stations))
            .collect();
        let old_line = self.line(&at, &vec![0.0; at.len()]);
        let old_points: Vec<Pt> = old_line.iter().map(|&(_, p)| p).collect();
        let Some(start) = self.bank(from) else {
            return Outcome::NoGain;
        };
        let Some(old) = self.measure(&old_points, start) else {
            return Outcome::NoGain;
        };

        let length = self.reach.length_m();
        // the ends of the window stay by themselves, and with them the ends of the reach
        let mut held: Vec<(f64, f64)> = Vec::new();
        for &(share, _, _) in &self.reach.steps {
            held.push((share * length - 10.0, share * length + 10.0));
        }
        for &(a, b) in &self.reach.culverts {
            held.push((a * length - 5.0, b * length + 5.0));
        }
        let bounds = bounds_of(&old_points, SPUR_MOVE_M + 40.0);
        let near: Vec<(&Reach, f64)> = self
            .network
            .reaches
            .iter()
            .filter(|other| other.id != self.reach.id && overlaps(bounds, &other.points))
            .map(|other| {
                (
                    other,
                    f64::midpoint(self.reach.channel.top_m(), other.channel.top_m()),
                )
            })
            .collect();
        // the lakes near the window: asking every lake of the map about every place is most of the time of the pass
        let lakes: Vec<&Lake> = self
            .network
            .lakes
            .iter()
            .filter(|lake| overlaps(bounds, &lake.outline))
            .collect();
        let ways: Vec<&[Pt]> = self
            .ways
            .iter()
            .copied()
            .filter(|way| overlaps(bounds, way))
            .collect();
        let crossed: Vec<usize> = ways
            .iter()
            .map(|way| lines_cross_at(&old_points, way).len())
            .collect();
        // what the path comes no nearer to than it lies now: the channel of another reach, and the room of a road or a
        // railway it does not cross
        let rooms: Vec<(&[Pt], f64)> = near
            .iter()
            .map(|&(other, clear)| (other.points.as_slice(), clear))
            .chain(
                ways.iter()
                    .zip(&crossed)
                    .filter(|&(_, &n)| n == 0)
                    .map(|(way, _)| (*way, self.reach.channel.top_m() / 2.0 + WAY_ROOM_M)),
            )
            .collect();
        // where the line crosses a way, the second try stays put
        let at_crossings: Vec<(f64, f64)> = ways
            .iter()
            .flat_map(|way| lines_cross_at(&old_points, way))
            .map(|p| {
                let s = along_of(&self.reach.points, p);
                (s - 10.0, s + 10.0)
            })
            .collect();

        let mut crossing = false;
        for keep_crossings in [false, true] {
            let mut held = held.clone();
            if keep_crossings {
                held.extend(at_crossings.iter().copied());
            }
            let stations = self.places(&at, &held, &rooms, &lakes);
            for most in [SPUR_MOVE_M, 14.0, 8.0] {
                let Some(offsets) = self.path(&stations, most) else {
                    continue;
                };
                if offsets.iter().all(|x| x.abs() <= 0.0) {
                    continue;
                }
                let new = self.line(&at, &offsets);
                if !self.gains(&old, &new, start) {
                    continue;
                }
                let points: Vec<Pt> = new.iter().map(|&(_, p)| p).collect();
                if ways
                    .iter()
                    .zip(&crossed)
                    .any(|(way, &n)| lines_cross_at(&points, way).len() != n)
                {
                    crossing = true;
                    continue;
                }
                if near.iter().any(|&(other, _)| {
                    lines_cross_at(&points, &other.points).len()
                        > lines_cross_at(&old_points, &other.points).len()
                }) {
                    continue;
                }
                let Some(next) = self.rebuilt(&points) else {
                    continue;
                };
                if self_crossings(&next.points) > self_crossings(&self.reach.points) {
                    continue;
                }
                let left: f64 = new
                    .windows(2)
                    .filter_map(|pair| match pair {
                        &[(a, p), (b, q)] => {
                            let mid = point_along(&self.reach.points, f64::midpoint(a, b));
                            let here = (f64::midpoint(p.0, q.0), f64::midpoint(p.1, q.1));
                            ((here.0 - mid.0).hypot(here.1 - mid.1) > 0.5)
                                .then(|| (q.0 - p.0).hypot(q.1 - p.1))
                        }
                        _ => None,
                    })
                    .sum();
                return Outcome::Moved(Box::new(next), left);
            }
        }
        if crossing {
            Outcome::Crossing
        } else {
            Outcome::NoGain
        }
    }

    /// The reach with `window` in place of its window, its steps and culverts at the same places.
    fn rebuilt(&self, window: &[Pt]) -> Option<Reach> {
        let length = self.reach.length_m();
        let alongs = vertex_alongs(&self.reach.points);
        let mut points: Vec<Pt> = self
            .reach
            .points
            .iter()
            .zip(&alongs)
            .filter(|&(_, &s)| s < self.window.0 - 0.01)
            .map(|(&p, _)| p)
            .collect();
        points.extend_from_slice(window);
        points.extend(
            self.reach
                .points
                .iter()
                .zip(&alongs)
                .filter(|&(_, &s)| s > self.window.1 + 0.01)
                .map(|(&p, _)| p),
        );
        points.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-9);
        if points.len() < 2 {
            return None;
        }
        let mut next = Reach {
            points,
            ..self.reach.clone()
        };
        let now = next.length_m();
        let share = |old: f64| {
            let p = point_along(&self.reach.points, old * length);
            (along_of(&next.points, p) / now).clamp(0.0, 1.0)
        };
        let steps: Vec<_> = self
            .reach
            .steps
            .iter()
            .map(|&(at, step, height)| (share(at), step, height))
            .collect();
        let culverts: Vec<_> = self
            .reach
            .culverts
            .iter()
            .map(|&(a, b)| (share(a), share(b)))
            .collect();
        next.steps = steps;
        next.culverts = culverts;
        Some(next)
    }
}

/// How far along `points` each of its vertices lies.
fn vertex_alongs(points: &[Pt]) -> Vec<f64> {
    let mut met = 0.0;
    let mut before: Option<Pt> = None;
    points
        .iter()
        .map(|&p| {
            if let Some(q) = before {
                met += (p.0 - q.0).hypot(p.1 - q.1);
            }
            before = Some(p);
            met
        })
        .collect()
}

/// How far along `line` the place of it nearest to `p` lies.
fn along_of(line: &[Pt], p: Pt) -> f64 {
    let alongs = vertex_alongs(line);
    let mut best = (f64::INFINITY, 0.0);
    for (pair, &s) in line.windows(2).zip(&alongs) {
        let &[a, b] = pair else { continue };
        let (foot, t) = nearest_on_segment(a, b, p);
        let gap = (foot.0 - p.0).hypot(foot.1 - p.1);
        if gap < best.0 {
            best = (gap, s + t * (b.0 - a.0).hypot(b.1 - a.1));
        }
    }
    best.1
}

fn distance_to(line: &[Pt], p: Pt) -> f64 {
    crate::roadnet::distance_to_line(line, p)
}

/// Whether the segments `a`–`b` and `c`–`d` cross or touch.
fn touches(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let side = |p: Pt, q: Pt, r: Pt| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    side(a, b, c) * side(a, b, d) <= 0.0
        && side(c, d, a) * side(c, d, b) <= 0.0
        && a.0.min(b.0) <= c.0.max(d.0)
        && c.0.min(d.0) <= a.0.max(b.0)
        && a.1.min(b.1) <= c.1.max(d.1)
        && c.1.min(d.1) <= a.1.max(b.1)
}

/// How many pairs of segments of `line` that are no neighbours cross or touch.
fn self_crossings(line: &[Pt]) -> usize {
    let segments: Vec<(Pt, Pt)> = line
        .windows(2)
        .filter_map(|pair| match pair {
            &[a, b] => Some((a, b)),
            _ => None,
        })
        .collect();
    segments
        .iter()
        .enumerate()
        .map(|(i, &(a, b))| {
            segments
                .iter()
                .skip(i + 2)
                .filter(|&&(c, d)| touches(a, b, c, d))
                .count()
        })
        .sum()
}

/// The box of `line`, wider by `margin` on every side: least x, least y, greatest x, greatest y.
fn bounds_of(line: &[Pt], margin: f64) -> (f64, f64, f64, f64) {
    line.iter().fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |(a, b, c, d), p| {
            (
                a.min(p.0 - margin),
                b.min(p.1 - margin),
                c.max(p.0 + margin),
                d.max(p.1 + margin),
            )
        },
    )
}

fn overlaps(bounds: (f64, f64, f64, f64), line: &[Pt]) -> bool {
    let of = bounds_of(line, 0.0);
    of.0 <= bounds.2 && bounds.0 <= of.2 && of.1 <= bounds.3 && bounds.1 <= of.3
}

/// The whole number of steps in `count`, rounded up; none for a number that is none, and never more than a line of
/// [`crate::water::levels::MAX_SAMPLES`] samples has.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=MAX_SAMPLES before the cast"
)]
fn whole(count: f64) -> usize {
    count
        .ceil()
        .clamp(0.0, number(crate::water::levels::MAX_SAMPLES)) as usize
}

#[expect(
    clippy::cast_precision_loss,
    reason = "indices and counts far below 2^53"
)]
fn number(count: usize) -> f64 {
    count as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corridor::WaterClass;

    /// The gain test alone: a path round a spur is one, and the same path is none where it goes through ground that
    /// lies under the water, because the level would stay down from there on. The programme that finds the paths keeps
    /// out of such ground for its cost, so this holds what it would let through where the cut saved pays that cost.
    #[test]
    fn a_path_that_lowers_the_level_at_its_end_is_no_gain() {
        let line: Vec<Pt> = vec![(20.0, 200.0), (380.0, 200.0)];
        let ground = |hole: f64| {
            let size = 101_u16;
            let mut h = Vec::new();
            for row in 0..size {
                for col in 0..size {
                    let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
                    let spur =
                        15.0 * (1.0 - ((x - 200.0) / 40.0).hypot((y - 200.0) / 14.0)).max(0.0);
                    let low = if (200.0..=224.0).contains(&x) && y > 209.0 {
                        hole
                    } else {
                        0.0
                    };
                    #[expect(clippy::cast_possible_truncation, reason = "test heights")]
                    h.push((100.0 - 0.01 * x + spur - low) as f32);
                }
            }
            Heightmap {
                size: u32::from(size),
                cell_m: 4.0,
                h,
            }
        };
        let reach = Reach {
            id: "1#0".to_owned(),
            class: WaterClass::Stream,
            points: line.clone(),
            channel: Channel::of(WaterClass::Stream, None),
            nodes: [1, 2],
            in_area: false,
            downstream: None,
            steps: Vec::new(),
            culverts: Vec::new(),
            cut: false,
        };
        let network = FlowNetwork {
            reaches: vec![reach.clone()],
            lakes: Vec::new(),
            confluences: Vec::new(),
        };
        let gains = |hole: f64| {
            let base = ground(hole);
            let (levels, _) = water_levels(&network, &base);
            let stretches = stretches_of(&reach, &levels, &base);
            let site = Site {
                reach: &reach,
                network: &network,
                ways: &[],
                base: &base,
                levels: &levels,
                window: (80.0, 260.0),
                stretches: &stretches,
            };
            let start = site.bank(80.0).expect("a level");
            let old = site
                .measure(&[(100.0, 200.0), (280.0, 200.0)], start)
                .expect("the drawn line");
            let new = [
                (80.0, (100.0, 200.0)),
                (130.0, (150.0, 200.0)),
                (160.0, (180.0, 214.0)),
                (200.0, (220.0, 214.0)),
                (230.0, (250.0, 200.0)),
                (260.0, (280.0, 200.0)),
            ];
            site.gains(&old, &new, start)
        };
        assert!(gains(0.0));
        assert!(!gains(3.0));
    }
}
