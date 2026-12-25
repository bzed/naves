// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Waterways drawn across a spur move into lower ground (water plan Task 8b).
//!
//! The level of water never rises going downstream, so a line that OpenStreetMap draws over a rise is trenched through
//! it. A **stretch** is a run of a reach whose own ground stands more than [`SPUR_OVER_M`] above its bank top. Around
//! each, with a run-out of 96 m either side, the water is given another line: at stations 4 m apart it runs at an offset
//! to the side of the drawn one, at most [`SPUR_MOVE_M`], changing by at most 2 m a station and turning no faster, so
//! that the path joins the old line without a kink. Stretches whose run-outs meet are moved as one; where that finds
//! nothing, or the window would be longer than [`SPUR_WINDOW_MAX_M`], each is tried on its own.
//!
//! A dynamic programme over single places proposes a line, but the level the water gets is held by the banks all along
//! it, which the programme cannot see. So the proposal, and the drawn line itself, are then made better bump by bump on
//! the level the water would really get, until no bump helps or the search has measured its lines.
//!
//! No end of a reach moves (a source, a confluence, a lake end and a node stay), nor does a step, a culvert run or the
//! crossing of a road tagged `ford`. A line is taken only where it is a real gain: less height above the bank top and
//! less to cut, the level at its end at most a quarter of a metre lower than before, and the cut down to
//! [`SPUR_CUT_GAIN`] wherever a stretch stays over [`SPUR_OVER_M`]. It has no stretch where there was none, unless the
//! length over [`SPUR_OVER_M`] falls to half or less and the cut to [`SPUR_CUT_GAIN`]. It gains and loses no crossing
//! with a road or a railway, enters no lake, river area or channel of another reach, crosses itself and another reach
//! no more often than before, and turns by more than 60 degrees no more often. A road or a railway it does not cross
//! keeps the room the corridor step would give the two ([`room`]). A stretch that does not move keeps its trench, which
//! the carve tells as before.
//!
//! No input makes it panic: a reach of no length, of more than 20 000 points or with a point that is no number is left
//! as it is, and ground with no height is no ground to move to. The same input gives the same output, however many
//! threads search.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::boxes::{Bounds, Boxes, bounds_of};
use crate::corridor::{Channel, Member, Pt, room};
use crate::heightmap::Heightmap;
use crate::railgraph::nearest_on_segment;
use crate::roadnet::lines_cross_at;
use crate::water::LAKE_SHORE_TOLERANCE_M;
use crate::water::levels::{Levels, profile_along, water_levels};
use crate::water::network::{FlowNetwork, Lake, Reach};

/// How far above its bank top the ground of a reach must stand before it is a stretch to move, in metres.
pub const SPUR_OVER_M: f64 = 5.0;

/// The furthest a stretch is moved from the drawn line, in metres.
pub const SPUR_MOVE_M: f64 = 20.0;

/// How much of the old cut a path may keep at most where it stays over [`SPUR_OVER_M`] somewhere, to be worth it.
pub const SPUR_CUT_GAIN: f64 = 0.75;

/// The longest window that is searched, in metres: a longer one, stretches whose run-outs meet, is taken stretch by
/// stretch, and a stretch whose own window is longer stays where it is drawn.
pub const SPUR_WINDOW_MAX_M: f64 = 1000.0;

/// A reach of more points than this is left as it is drawn: the pass would take too long over it.
const REACH_POINTS_MAX: usize = 20_000;

/// The most lines one search of a window measures.
const TRIES_MAX: usize = 500;

/// What a metre of height over the bank top, and a metre of a stretch that was not there, weigh in the search against a
/// cubic metre of cut, and what a metre of level lost at the end does.
const HEIGHT_COST: f64 = 10.0;
const NEW_STRETCH_COST: f64 = 100.0;
const END_COST: f64 = 100_000.0;

/// How many lines of the search are measured side by side.
const BATCH: usize = 8;

/// A rise or a fall of the offsets: `height` at the station `centre`, running out over `width` stations either side.
struct Bump {
    width: usize,
    height: f64,
    centre: usize,
}

/// The widths, in stations either side, and the heights, in metres, of the bumps the search tries.
const BUMP_WIDTHS: [usize; 5] = [12, 7, 4, 2, 1];
const BUMP_HEIGHTS_M: [f64; 4] = [8.0, 4.0, 2.0, 1.0];

/// The run-out either side of a stretch in which the path leaves the drawn line and joins it again, in metres.
const RUNOUT_M: f64 = 96.0;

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

/// A road or a railway the water keeps clear of.
#[derive(Debug, Clone, PartialEq)]
pub struct Way {
    /// Its line, and what the corridor step would give it: the room between the two comes from [`room`].
    pub member: Member,
    /// Whether it is tagged `ford`: its crossings stay where they are drawn.
    pub ford: bool,
}

/// A line that is read at many places along it: what [`point_along`](crate::rail::point_along) gives, with the walk to every place found by halving
/// instead of from the start.
struct Along<'a> {
    points: &'a [Pt],
    /// How far along the line each vertex lies, added up from the first.
    runs: Vec<f64>,
}

impl<'a> Along<'a> {
    fn of(points: &'a [Pt]) -> Along<'a> {
        Along {
            points,
            runs: vertex_alongs(points),
        }
    }

    /// The point `s` metres along the line, the last one beyond its end.
    fn at(&self, s: f64) -> Pt {
        let mut k = self
            .runs
            .get(1..)
            .unwrap_or(&[])
            .partition_point(|&run| run < s);
        while let (Some(&a), Some(&b), Some(&run)) =
            (self.points.get(k), self.points.get(k + 1), self.runs.get(k))
        {
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if length > 0.0 {
                let t = ((s - run) / length).clamp(0.0, 1.0);
                return (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
            }
            k += 1;
        }
        self.points.last().copied().unwrap_or_default()
    }
}

/// The lines a window may be near to, by their boxes.
struct Near {
    ways: Boxes,
    reaches: Boxes,
    lakes: Boxes,
}

impl Near {
    fn of(network: &FlowNetwork, ways: &[Way]) -> Near {
        Near {
            ways: Boxes::of(ways.iter().map(|way| way.member.line.as_slice())),
            reaches: Boxes::of(network.reaches.iter().map(|r| r.points.as_slice())),
            lakes: Boxes::of(network.lakes.iter().map(|l| l.outline.as_slice())),
        }
    }
}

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
    ways: &[Way],
    base: &Heightmap,
) -> (FlowNetwork, SpurMoves) {
    let mut out = network.clone();
    let mut report = SpurMoves::default();
    let (levels, _) = water_levels(network, base);
    let mut near = Near::of(network, ways);
    for index in 0..out.reaches.len() {
        let Some(reach) = out
            .reaches
            .get(index)
            .filter(|r| !r.in_area && r.points.len() <= REACH_POINTS_MAX)
        else {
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
                        drawn: Along::of(&reach.points),
                        near: &near,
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
                            near.reaches.moved(index, &reach.points, &next.points);
                            *reach = *next;
                            report.metres += metres;
                            moved = true;
                        }
                        None
                    }
                    outcome => Some(outcome.is_some_and(|o| matches!(o, Outcome::Crossing))),
                }
            };
            let crossing = if window.1 - window.0 <= SPUR_WINDOW_MAX_M {
                let Some(crossing) = solve(*window, &mut out) else {
                    report.moved += 1;
                    continue;
                };
                crossing
            } else {
                false
            };
            // the stretches one by one, each up to where the one below it left the line
            let mut limit = window.1;
            let mut any = false;
            if parts.len() > 1 || window.1 - window.0 > SPUR_WINDOW_MAX_M {
                for &(from, to) in parts.iter().rev() {
                    let part = (from, to.min(limit));
                    if part.1 - part.0 > STATION_M
                        && part.1 - part.0 <= SPUR_WINDOW_MAX_M
                        && solve(part, &mut out).is_none()
                    {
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
    let line = Along::of(&reach.points);
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut open: Option<f64> = None;
    let mut s = 0.0;
    loop {
        let at = line.at(s);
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

/// A line that is a gain but adds or loses a crossing.
struct Lost;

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

impl Station {
    /// Whether the line may run `x` metres to the side here: on the drawn line, or between two places the water may have.
    fn free(&self, x: f64) -> bool {
        let side = whole(SPUR_MOVE_M / OFFSET_STEP_M);
        let o = x / OFFSET_STEP_M + number(side);
        let here = |o: f64| matches!(self.places.get(whole(o)), Some(Some(_)));
        x.abs() <= 0.0 || (x.abs() <= SPUR_MOVE_M && here(o.floor()) && here(o.ceil()))
    }
}

/// A place a path may stand at.
struct Place {
    ground: f64,
    /// The highest the bank top of water there can be.
    low: f64,
    across: Vec<f64>,
}

/// A place of the drawn line the new line is laid from: how far along it, where, the direction square to it, and the
/// stations either side with the share of the second.
struct Peg {
    s: f64,
    at: Pt,
    normal: Pt,
    before: usize,
    after: usize,
    share: f64,
}

/// A line the water keeps its distance to: the segments of it near the window, and the distance.
struct Room {
    segments: Vec<(Pt, Pt)>,
    clear: f64,
}

impl Room {
    /// The distance from `p` to the line where it is less than the room; anything not less otherwise.
    fn from(&self, p: Pt) -> f64 {
        let clear = self.clear;
        self.segments
            .iter()
            .filter(|&&(a, b)| {
                p.0 >= a.0.min(b.0) - clear
                    && p.0 <= a.0.max(b.0) + clear
                    && p.1 >= a.1.min(b.1) - clear
                    && p.1 <= a.1.max(b.1) + clear
            })
            .map(|&(a, b)| distance_to(&[a, b], p))
            .fold(f64::INFINITY, f64::min)
    }
}

/// A lake and its box, a little wider than its outline: nothing outside the box lies in it.
struct NearLake<'a> {
    bounds: Bounds,
    lake: &'a Lake,
}

impl NearLake<'_> {
    fn holds(&self, p: Pt) -> bool {
        let (left, bottom, right, top) = self.bounds;
        p.0 >= left && p.0 <= right && p.1 >= bottom && p.1 <= top && self.lake.holds(p)
    }
}

/// What a window holds that a line of it is judged by.
struct Window<'a> {
    /// The distances along the drawn line of the stations.
    at: Vec<f64>,
    /// The ends, the drawn vertices and the stations.
    pegs: Vec<Peg>,
    /// The first station's peg in `pegs` of each station.
    stations: Vec<usize>,
    /// The bank top the water has at the start of the window.
    start: f64,
    old_line: Vec<(f64, Pt)>,
    old: Measure,
    /// The ways near the window, and how often the drawn line crosses each.
    ways: Vec<(&'a Way, usize)>,
    /// The other reaches near the window, and how often the drawn line crosses each.
    reaches: Vec<(&'a Reach, usize)>,
    /// What the new line comes no nearer to than the drawn one lies: the channel of another reach, and the room of a
    /// road or a railway the drawn line does not cross.
    rooms: Vec<Room>,
    /// The lakes near the window, each with its box.
    lakes: Vec<NearLake<'a>>,
    /// The drawn point before the window and the one after it, where there is one.
    before: Option<Pt>,
    after: Option<Pt>,
    /// The segments of the drawn line outside the window that are near it.
    outside: Vec<(Pt, Pt)>,
    /// The turns over 60 degrees and the self-crossings of the drawn window.
    turns: usize,
    tangles: usize,
}

/// One place to move: the window of `reach` from `window.0` to `window.1` metres along it.
struct Site<'a> {
    reach: &'a Reach,
    /// The line of `reach`.
    drawn: Along<'a>,
    near: &'a Near,
    network: &'a FlowNetwork,
    ways: &'a [Way],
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
        let a = self.drawn.at((s - TANGENT_M).max(0.0));
        let b = self.drawn.at(s + TANGENT_M);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len > 0.0 {
            (-dy / len, dx / len)
        } else {
            (0.0, 0.0)
        }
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
    fn blocked(&self, p: Pt, old: Pt, rooms: &[Room], lakes: &[NearLake<'_>]) -> bool {
        let extent = f64::from(self.base.size.saturating_sub(1)) * f64::from(self.base.cell_m);
        if p.0 < 0.0 || p.1 < 0.0 || p.0 > extent || p.1 > extent || !self.ground(p).is_finite() {
            return true;
        }
        if lakes.iter().any(|lake| lake.holds(p) && !lake.holds(old)) {
            return true;
        }
        rooms.iter().any(|room| {
            let now = room.from(p);
            now < room.clear && now < room.from(old) - 0.01
        })
    }

    /// The places of the stations `at` at every offset up to [`SPUR_MOVE_M`]; none where the water may not be.
    fn places(
        &self,
        at: &[f64],
        held: &[(f64, f64)],
        rooms: &[Room],
        lakes: &[NearLake<'_>],
    ) -> Vec<Station> {
        let side = whole(SPUR_MOVE_M / OFFSET_STEP_M);
        at.iter()
            .map(|&s| {
                let n = self.normal(s);
                let old = self.drawn.at(s);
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

    /// The pegs of the window with the stations `at`, and the peg of each station.
    fn pegs(&self, at: &[f64]) -> (Vec<Peg>, Vec<usize>) {
        let mut places: Vec<(f64, Option<usize>)> =
            vec![(self.window.0, None), (self.window.1, None)];
        places.extend(
            vertex_alongs(&self.reach.points)
                .into_iter()
                .filter(|&s| s > self.window.0 && s < self.window.1)
                .map(|s| (s, None)),
        );
        places.extend(at.iter().enumerate().map(|(k, &s)| (s, Some(k))));
        // a station first where it lies on a vertex, so that the station is what is kept
        places.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        places.dedup_by(|a, b| (a.0 - b.0).abs() < 0.01);
        let mut stations = vec![0; at.len()];
        let pegs = places
            .into_iter()
            .enumerate()
            .map(|(index, (s, station))| {
                if let Some(slot) = station.and_then(|k| stations.get_mut(k)) {
                    *slot = index;
                }
                let after = at
                    .partition_point(|&a| a < s)
                    .min(at.len().saturating_sub(1));
                let before = after.saturating_sub(1);
                let share = match (at.get(before), at.get(after)) {
                    (Some(&a), Some(&b)) if b > a => ((s - a) / (b - a)).clamp(0.0, 1.0),
                    _ => 1.0,
                };
                Peg {
                    s,
                    at: self.drawn.at(s),
                    normal: self.normal(s),
                    before,
                    after,
                    share,
                }
            })
            .collect();
        (pegs, stations)
    }

    fn measure(&self, line: &[Pt], start: f64) -> Option<Measure> {
        self.measure_under(line, start, f64::INFINITY)
    }

    /// [`Site::measure`], or `None` as soon as the [`Site::score`] of the line is sure to be `most` or more: what it adds
    /// up is never negative, so the part measured so far is the least it can be.
    fn measure_under(&self, line: &[Pt], start: f64, most: f64) -> Option<Measure> {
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
        let walk = Along::of(line);
        let mut along = 0.0;
        while along < length {
            if measure.cut + HEIGHT_COST * measure.excess >= most {
                return None;
            }
            let p = walk.at(along);
            let before = walk.at((along - TANGENT_M).max(0.0));
            let after = walk.at(along + TANGENT_M);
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

    /// Where each sample of `now`, measured along `new`, lies along the drawn line, counted for those over the bank in
    /// no stretch of the drawn one.
    fn new_over(&self, now: &Measure, new: &[(f64, Pt)]) -> usize {
        let points: Vec<Pt> = new.iter().map(|&(_, p)| p).collect();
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
        now.over
            .iter()
            .filter(|&&s| {
                let at = drawn(s);
                !self
                    .stretches
                    .iter()
                    .any(|&(a, b)| at >= a - STATION_M * 2.0 && at <= b + STATION_M * 2.0)
            })
            .count()
    }

    /// Whether the measured line `now` is a real gain over the drawn one of the window: less height and cut, the level at
    /// its end no lower, no stretch where there was none, unless the length over [`SPUR_OVER_M`] falls to half, and the
    /// cut down to [`SPUR_CUT_GAIN`] wherever a length stays over it.
    fn gains(&self, old: &Measure, now: &Measure, new: &[(f64, Pt)]) -> bool {
        let far_less = now.cut <= SPUR_CUT_GAIN * old.cut;
        now.excess < old.excess
            && now.cut < old.cut
            && now.end >= old.end - LEVEL_TOL_M
            && (now.over.is_empty() || far_less)
            && (self.new_over(now, new) == 0 || (far_less && now.over.len() * 2 <= old.over.len()))
    }

    /// What the search makes less: the cut, the height over the bank top, the stretches that were not there, and the
    /// level lost at the end.
    fn score(&self, old: &Measure, now: &Measure, new: &[(f64, Pt)]) -> f64 {
        now.cut
            + HEIGHT_COST * now.excess
            + NEW_STRETCH_COST * number(self.new_over(now, new))
            + END_COST * (old.end - LEVEL_TOL_M - now.end).max(0.0)
    }

    /// The offsets `from` made better bump by bump: each a smooth rise or fall of a few stations, kept where the line it
    /// gives breaks no more and scores less. It goes over the widths, the heights and the stations until a whole round
    /// keeps none, or [`TRIES_MAX`] lines are measured. No randomness: the same window gives the same line.
    fn search(&self, window: &Window<'_>, stations: &[Station], from: Vec<f64>) -> Vec<f64> {
        let points_of = |new: &[(f64, Pt)]| -> Vec<Pt> { new.iter().map(|&(_, p)| p).collect() };
        let mut best = from;
        let drawn = line(window, &best);
        let Some(now) = self.measure(&points_of(&drawn), window.start) else {
            return best;
        };
        let mut score = self.score(&window.old, &now, &drawn);
        let mut broken = self.breaks(window, &drawn);
        // the score and the breaks of a line that is better than the best with `score` and `broken`: the cheap rules are
        // asked first, and a line is measured no further than it takes to refuse it
        let better = |x: &[f64], score: f64, broken: usize| {
            let new = line(window, x);
            let lines = breaks_of_lines(window, &new);
            if lines > broken {
                return None;
            }
            // with nothing broken there is nothing to win but the score
            let most = if broken == 0 {
                score - 1.0
            } else {
                f64::INFINITY
            };
            let now = self.measure_under(&points_of(&new), window.start, most)?;
            let now = self.score(&window.old, &now, &new);
            if broken == 0 && now >= most {
                return None;
            }
            let count = lines + self.strays(window, &new);
            (count < broken || (count == broken && now < score - 1.0)).then_some((now, count))
        };
        let round = round_of(best.len());
        // more side by side than there are threads would be measured for nothing where one of them is kept
        let side_by_side = rayon::current_num_threads().clamp(1, BATCH);
        let mut tries = 0;
        let mut at = 0;
        let mut kept = false;
        // the bumps from here on were refused on the best line as it is, in the round before
        let mut refused_from = round.len();
        let mut last_kept = 0;
        while tries < TRIES_MAX {
            if !kept && at >= refused_from {
                break;
            }
            if at >= round.len() {
                kept = false;
                refused_from = last_kept + 1;
                at = 0;
            }
            // several are measured side by side and taken in their order, as one after the other would be: the first
            // that is kept makes the ones after it start from it, so the threads make no difference to the line
            let batch: Vec<(usize, Vec<f64>)> = round
                .iter()
                .enumerate()
                .skip(at)
                .filter_map(|(k, bump)| Some((k, bumped(stations, &best, bump)?)))
                .take(side_by_side.min(TRIES_MAX - tries))
                .collect();
            let Some(&(last, _)) = batch.last() else {
                at = round.len();
                continue;
            };
            let judged: Vec<_> = batch
                .par_iter()
                .map(|(_, next)| better(next, score, broken))
                .collect();
            at = last + 1;
            for ((k, next), judged) in batch.into_iter().zip(judged) {
                tries += 1;
                if let Some((now, count)) = judged {
                    (best, score, broken, kept) = (next, now, count, true);
                    last_kept = k;
                    at = k + 1;
                    break;
                }
            }
        }
        best
    }

    fn solve(&self) -> Outcome {
        let (from, to) = self.window;
        let stations = whole((to - from) / STATION_M) + 1;
        let at: Vec<f64> = (0..=stations)
            .map(|k| from + (to - from) * number(k) / number(stations))
            .collect();
        let Some(window) = self.survey(at) else {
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
        let old_points: Vec<Pt> = window.old_line.iter().map(|&(_, p)| p).collect();
        let around = |way: &Way| {
            lines_cross_at(&old_points, &way.member.line)
                .into_iter()
                .map(|p| {
                    let s = along_of(&self.reach.points, p);
                    (s - 10.0, s + 10.0)
                })
                .collect::<Vec<_>>()
        };
        // a ford is found again only near where it is drawn, so its crossing stays
        held.extend(
            window
                .ways
                .iter()
                .filter(|(way, _)| way.ford)
                .flat_map(|&(way, _)| around(way)),
        );
        let mut crossing = false;
        for keep_crossings in [false, true] {
            if keep_crossings && !crossing {
                break;
            }
            let mut held = held.clone();
            if keep_crossings {
                held.extend(window.ways.iter().flat_map(|&(way, _)| around(way)));
            }
            let stations = self.places(&window.at, &held, &window.rooms, &window.lakes);
            // the drawn line, and the line of the programme where there is one
            let mut starts = vec![vec![0.0; window.at.len()]];
            starts.extend(self.path(&stations, SPUR_MOVE_M));
            let mut best: Option<(f64, Reach, f64)> = None;
            for start in starts {
                let offsets = self.search(&window, &stations, start);
                match self.judged(&window, &offsets) {
                    Some(Ok(found)) => {
                        if best.as_ref().is_none_or(|b| found.0 < b.0) {
                            best = Some(found);
                        }
                    }
                    Some(Err(Lost)) => crossing = true,
                    None => {}
                }
            }
            if let Some((_, next, left)) = best {
                return Outcome::Moved(Box::new(next), left);
            }
        }
        if crossing {
            Outcome::Crossing
        } else {
            Outcome::NoGain
        }
    }

    /// What the offsets give, where their line is a real gain that breaks nothing: its score, the reach and the metres
    /// that left the drawn line. `Err` where it is a gain but adds or loses a crossing with a way.
    fn judged(
        &self,
        window: &Window<'_>,
        offsets: &[f64],
    ) -> Option<Result<(f64, Reach, f64), Lost>> {
        if offsets.iter().all(|x| x.abs() <= 0.0) {
            return None;
        }
        let new = line(window, offsets);
        let points: Vec<Pt> = new.iter().map(|&(_, p)| p).collect();
        let now = self.measure(&points, window.start)?;
        if !self.gains(&window.old, &now, &new) {
            return None;
        }
        if window
            .ways
            .iter()
            .any(|&(way, n)| lines_cross_at(&points, &way.member.line).len() != n)
        {
            return Some(Err(Lost));
        }
        if self.breaks(window, &new) > 0 {
            return None;
        }
        let score = self.score(&window.old, &now, &new);
        Some(Ok((score, self.rebuilt(&points)?, self.length_left(&new))))
    }

    /// How much of the line `new` of the window leaves the drawn one, in metres.
    fn length_left(&self, new: &[(f64, Pt)]) -> f64 {
        new.windows(2)
            .filter_map(|pair| match pair {
                &[(a, p), (b, q)] => {
                    let mid = self.drawn.at(f64::midpoint(a, b));
                    let here = (f64::midpoint(p.0, q.0), f64::midpoint(p.1, q.1));
                    ((here.0 - mid.0).hypot(here.1 - mid.1) > 0.5)
                        .then(|| (q.0 - p.0).hypot(q.1 - p.1))
                }
                _ => None,
            })
            .sum()
    }

    /// The room the corridor step keeps between the centre lines of `way` and of this water, where one stands above the
    /// other as far as it counts.
    fn room_to(&self, way: &Way) -> f64 {
        let water = Member::water(
            &self.reach.id,
            Vec::new(),
            self.reach.nodes,
            self.reach.channel,
            self.reach.class,
        );
        let mut most = 0.0_f64;
        for dz in [-1000.0, 1000.0] {
            for left in [false, true] {
                most = most
                    .max(room(&way.member, 0.0, &water, 0.0, left, dz))
                    .max(room(&water, 0.0, &way.member, 0.0, left, dz));
            }
        }
        most
    }

    /// What the line keeps clear of, among the `ways` and `reaches` near the window `bounds`: of each line the segments
    /// near it, which are all that can be near enough to matter.
    fn rooms(
        &self,
        bounds: Bounds,
        ways: &[(&Way, usize)],
        reaches: &[(&Reach, usize)],
    ) -> Vec<Room> {
        let near = |line: &[Pt], clear: f64| Room {
            segments: line
                .windows(2)
                .filter_map(|pair| match pair {
                    &[a, b] if overlaps(bounds, &[a, b]) => Some((a, b)),
                    _ => None,
                })
                .collect(),
            clear,
        };
        reaches
            .iter()
            .map(|&(other, _)| {
                let clear = f64::midpoint(self.reach.channel.top_m(), other.channel.top_m());
                near(&other.points, clear)
            })
            .chain(
                ways.iter()
                    .filter(|&&(_, n)| n == 0)
                    .map(|&(way, _)| near(&way.member.line, self.room_to(way))),
            )
            .collect()
    }

    /// What the line `new` breaks that no line may.
    fn breaks(&self, window: &Window<'_>, new: &[(f64, Pt)]) -> usize {
        breaks_of_lines(window, new) + self.strays(window, new)
    }

    /// How many places of the line `new`, read every half metre along it, chords included, lie further than
    /// [`SPUR_MOVE_M`] from the drawn window or where the water may not be. The stations alone do not tell: the points of
    /// the line are joined by chords, which are long where folded points were taken out in a bend.
    fn strays(&self, window: &Window<'_>, new: &[(f64, Pt)]) -> usize {
        let drawn: Vec<Pt> = window.old_line.iter().map(|&(_, p)| p).collect();
        let mut strays = 0;
        for pair in new.windows(2) {
            let &[(a, from), (b, to)] = pair else {
                continue;
            };
            let steps = whole((to.0 - from.0).hypot(to.1 - from.1) * 2.0).max(1);
            for k in 0..steps {
                let t = number(k) / number(steps);
                let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                let off = distance_to(&drawn, p);
                if off <= 0.01 {
                    continue;
                }
                let old = self.drawn.at(a + (b - a) * t);
                if off > SPUR_MOVE_M + 0.01 || self.blocked(p, old, &window.rooms, &window.lakes) {
                    strays += 1;
                }
            }
        }
        strays
    }

    /// What the window with the stations `at` is judged by; `None` where the water has no level there.
    fn survey(&self, at: Vec<f64>) -> Option<Window<'_>> {
        let (from, to) = self.window;
        let (pegs, stations) = self.pegs(&at);
        let alongs = vertex_alongs(&self.reach.points);
        let outer = |keep: &dyn Fn(f64) -> bool, last: bool| {
            let mut found = self
                .reach
                .points
                .iter()
                .zip(&alongs)
                .filter(|&(_, &s)| keep(s))
                .map(|(&p, _)| p);
            if last { found.last() } else { found.next() }
        };
        let before = outer(&|s| s < from - 0.01, true);
        let after = outer(&|s| s > to + 0.01, false);
        let old_line: Vec<(f64, Pt)> = pegs
            .iter()
            .filter(|peg| {
                alongs.iter().any(|&s| (s - peg.s).abs() < 0.01) || peg.s <= from || peg.s >= to
            })
            .map(|peg| (peg.s, peg.at))
            .collect();
        let old_points: Vec<Pt> = old_line.iter().map(|&(_, p)| p).collect();
        let start = self.bank(from)?;
        let old = self.measure(&old_points, start)?;
        let bounds = bounds_of(&old_points, SPUR_MOVE_M + 40.0);
        let near = |a: Pt, b: Pt| overlaps(bounds, &[a, b]);
        let outside: Vec<(Pt, Pt)> = self
            .reach
            .points
            .windows(2)
            .zip(alongs.windows(2))
            .filter_map(|(pair, s)| match (pair, s) {
                (&[a, b], &[low, high]) if (high <= from || low >= to) && near(a, b) => {
                    Some((a, b))
                }
                _ => None,
            })
            .collect();
        let ways: Vec<(&Way, usize)> = self
            .near
            .ways
            .near(bounds)
            .into_iter()
            .filter_map(|k| self.ways.get(k))
            .map(|way| (way, lines_cross_at(&old_points, &way.member.line).len()))
            .collect();
        let reaches: Vec<(&Reach, usize)> = self
            .near
            .reaches
            .near(bounds)
            .into_iter()
            .filter_map(|k| self.network.reaches.get(k))
            .filter(|other| other.id != self.reach.id)
            .map(|other| (other, lines_cross_at(&old_points, &other.points).len()))
            .collect();
        let rooms = self.rooms(bounds, &ways, &reaches);
        // asking every lake of the map about every place is most of the time of the pass
        let lakes = self
            .near
            .lakes
            .near(bounds)
            .into_iter()
            .filter_map(|k| self.network.lakes.get(k))
            .map(|lake| NearLake {
                bounds: bounds_of(&lake.outline, LAKE_SHORE_TOLERANCE_M),
                lake,
            })
            .collect();
        let mut window = Window {
            at,
            pegs,
            stations,
            start,
            old_line,
            old,
            ways,
            reaches,
            rooms,
            lakes,
            before,
            after,
            outside,
            turns: 0,
            tangles: 0,
        };
        window.turns = turns(&window, &old_points);
        window.tangles = tangles(&window, &old_points);
        Some(window)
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
            let p = self.drawn.at(old * length);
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

/// Whether the line turns by more than 60 degrees at `here`, coming from `from` and going on to `to`.
fn sharp(from: Pt, here: Pt, to: Pt) -> bool {
    let u = (here.0 - from.0, here.1 - from.1);
    let v = (to.0 - here.0, to.1 - here.1);
    let lengths = u.0.hypot(u.1) * v.0.hypot(v.1);
    lengths > 0.0 && (u.0 * v.0 + u.1 * v.1) < 0.5 * lengths
}

/// The turns over 60 degrees of the window line `points`, with those at its ends.
fn turns(window: &Window<'_>, points: &[Pt]) -> usize {
    let all: Vec<Pt> = window
        .before
        .into_iter()
        .chain(points.iter().copied())
        .chain(window.after)
        .collect();
    all.windows(3)
        .filter(|w| matches!(w, &[a, b, c] if sharp(*a, *b, *c)))
        .count()
}

/// How many pairs of segments that are no neighbours cross or touch, where one of the two is of the window line `points`
/// and the other of it or of the drawn line near it.
fn tangles(window: &Window<'_>, points: &[Pt]) -> usize {
    let segments: Vec<(Pt, Pt)> = points
        .windows(2)
        .filter_map(|pair| match pair {
            &[a, b] => Some((a, b)),
            _ => None,
        })
        .collect();
    let apart = |a: Pt, b: Pt| (a.0 - b.0).hypot(a.1 - b.1) > 1e-6;
    segments
        .iter()
        .enumerate()
        .map(|(i, &(a, b))| {
            let own = segments
                .iter()
                .skip(i + 2)
                .filter(|&&(c, d)| touches(a, b, c, d))
                .count();
            // the segment next to the window shares a point with its first or its last
            let rest = window
                .outside
                .iter()
                .filter(|&&(c, d)| {
                    apart(a, d) && apart(b, c) && apart(a, c) && apart(b, d) && touches(a, b, c, d)
                })
                .count();
            own + rest
        })
        .sum()
}

/// What the line `new` breaks that no line may: a crossing with a way or a reach gained or lost, more turns over 60
/// degrees or more crossings of itself than the drawn line has.
fn breaks_of_lines(window: &Window<'_>, new: &[(f64, Pt)]) -> usize {
    let points: Vec<Pt> = new.iter().map(|&(_, p)| p).collect();
    let ways: usize = window
        .ways
        .iter()
        .map(|&(way, n)| lines_cross_at(&points, &way.member.line).len().abs_diff(n))
        .sum();
    let reaches: usize = window
        .reaches
        .iter()
        .map(|&(other, n)| {
            lines_cross_at(&points, &other.points)
                .len()
                .saturating_sub(n)
        })
        .sum();
    ways + reaches
        + turns(window, &points).saturating_sub(window.turns)
        + tangles(window, &points).saturating_sub(window.tangles)
}

/// The window of the line with the offsets `offsets` at its stations, as (along the drawn line, the point), with the
/// points taken out at which a moved part would fold back on itself, on the inside of a bend.
fn line(window: &Window<'_>, offsets: &[f64]) -> Vec<(f64, Pt)> {
    let offset = |k: usize| offsets.get(k).copied().unwrap_or(0.0);
    let mut station = window.stations.iter().enumerate().peekable();
    let mut out: Vec<(f64, Pt, bool)> = Vec::with_capacity(window.pegs.len());
    for (index, peg) in window.pegs.iter().enumerate() {
        let x = offset(peg.before) + (offset(peg.after) - offset(peg.before)) * peg.share;
        // a station that is no vertex is a point of the new line only where the line leaves the drawn one beside it
        let mut plain = true;
        while let Some(&(k, &at)) = station.peek() {
            if at > index {
                break;
            }
            station.next();
            if at == index {
                plain = [k.saturating_sub(1), k, k + 1]
                    .iter()
                    .any(|&k| offset(k).abs() > 0.0);
            }
        }
        let ends = index == 0 || index + 1 == window.pegs.len();
        if plain || ends {
            let p = (peg.at.0 + peg.normal.0 * x, peg.at.1 + peg.normal.1 * x);
            out.push((peg.s, p, x.abs() > 0.01));
        }
    }
    let mut index = 1;
    while index + 1 < out.len() {
        let folds = matches!(
            (out.get(index - 1), out.get(index), out.get(index + 1)),
            (Some(a), Some(b), Some(c)) if b.2 && sharp(a.1, b.1, c.1)
        );
        if folds {
            out.remove(index);
            index = index.saturating_sub(1).max(1);
        } else {
            index += 1;
        }
    }
    out.into_iter().map(|(s, p, _)| (s, p)).collect()
}

/// One round of bumps over `count` stations: the widths, the heights, the stations, a rise and a fall.
fn round_of(count: usize) -> Vec<Bump> {
    let mut round: Vec<Bump> = Vec::new();
    for width in BUMP_WIDTHS {
        for height in BUMP_HEIGHTS_M {
            for centre in (1..count.saturating_sub(1)).step_by(width.div_ceil(2)) {
                round.extend([height, -height].map(|height| Bump {
                    width,
                    height,
                    centre,
                }));
            }
        }
    }
    round
}

/// `best` with `bump` on it, or `None` where that takes a place the water may not have or a turn too sharp.
fn bumped(stations: &[Station], best: &[f64], bump: &Bump) -> Option<Vec<f64>> {
    let count = best.len();
    let mut next = best.to_vec();
    let low = bump.centre.saturating_sub(bump.width);
    let mut may = true;
    for (k, x) in next
        .iter_mut()
        .enumerate()
        .skip(low)
        .take(2 * bump.width + 1)
    {
        if k == 0 || k + 1 >= count {
            continue;
        }
        let apart = number(k.abs_diff(bump.centre)) / number(bump.width + 1);
        *x += bump.height * f64::midpoint(1.0, (std::f64::consts::PI * apart).cos());
        may &= stations.get(k).is_some_and(|station| station.free(*x));
    }
    (may && gentle(&next)).then_some(next)
}

/// Whether the offsets `x` start and end on the line, move by one step a station and change that step by no more.
fn gentle(x: &[f64]) -> bool {
    let ends = x.first().is_none_or(|x| x.abs() <= 0.0) && x.last().is_none_or(|x| x.abs() <= 0.0);
    let step = OFFSET_STEP_M + 0.01;
    ends && x
        .windows(2)
        .all(|p| matches!(p, &[a, b] if (b - a).abs() <= step))
        && x.windows(3)
            .all(|p| matches!(p, &[a, b, c] if (a - 2.0 * b + c).abs() <= step))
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

fn overlaps(bounds: Bounds, line: &[Pt]) -> bool {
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
                drawn: Along::of(&reach.points),
                near: &Near::of(&network, &[]),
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
            let points: Vec<Pt> = new.iter().map(|&(_, p)| p).collect();
            let now = site.measure(&points, start).expect("the moved line");
            site.gains(&old, &now, &new)
        };
        assert!(gains(0.0));
        assert!(!gains(3.0));
    }

    /// A stretch where there was none is taken only where the length over the limit falls to half or less and the cut to
    /// three quarters.
    #[test]
    fn a_new_stretch_needs_half_the_length_over_the_limit_and_less_cut() {
        let line: Vec<Pt> = vec![(20.0, 200.0), (380.0, 200.0)];
        let reach = Reach {
            id: "1#0".to_owned(),
            class: WaterClass::Stream,
            points: line,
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
        let base = Heightmap {
            size: 101,
            cell_m: 4.0,
            h: vec![0.0; 101 * 101],
        };
        let (levels, _) = water_levels(&network, &base);
        let site = Site {
            reach: &reach,
            drawn: Along::of(&reach.points),
            near: &Near::of(&network, &[]),
            network: &network,
            ways: &[],
            base: &base,
            levels: &levels,
            window: (0.0, 360.0),
            stretches: &[(100.0, 140.0)],
        };
        let measure = |over: &[(u32, u32)], cut: f64, excess: f64| Measure {
            excess,
            cut,
            over: over
                .iter()
                .flat_map(|&(a, b)| (a..b).map(f64::from))
                .collect(),
            end: 0.0,
        };
        let new = [(0.0, (20.0, 200.0)), (360.0, (380.0, 200.0))];
        let old = measure(&[(100, 140)], 1000.0, 100.0);
        assert!(site.gains(&old, &measure(&[(250, 270)], 750.0, 50.0), &new));
        assert!(!site.gains(&old, &measure(&[(250, 271)], 750.0, 50.0), &new));
        assert!(!site.gains(&old, &measure(&[(250, 270)], 760.0, 50.0), &new));
    }

    /// The walk with the vertices added up once gives the point the walk from the start gives, bit for bit, also at a
    /// vertex, at a repeated point and past the ends.
    #[test]
    fn a_place_along_a_line_is_the_one_the_walk_from_the_start_gives() {
        let mut line: Vec<Pt> = vec![(3.0, 4.0), (3.0, 4.0)];
        for k in 1..60_u8 {
            let k = f64::from(k);
            line.push((k * 1.7 + (k * 0.9).sin() * 5.0, 40.0 * (k * 0.3).cos()));
            if k % 7.0 < 0.5 {
                line.extend(line.last().copied());
            }
        }
        for line in [line.as_slice(), &line[..2], &line[..1], &[]] {
            let walk = Along::of(line);
            let vertices = walk.runs.clone();
            let steps = (-10..4000_i32).map(|k| f64::from(k) * 0.37);
            for s in steps.chain(vertices) {
                assert_eq!(walk.at(s), crate::rail::point_along(line, s), "at {s}");
            }
        }
    }
}
