// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What looks wrong beside the water that is laid, measured on what was built like [`crate::water::wet`]: water that stands
//! beside a road or past its end and higher than it with nothing between them ([`high_runs`]), and the edges of the lakes that hang over the
//! ground ([`hanging_edges`]).

use std::collections::BTreeMap;

use crate::corridor::{Pt, WaterClass};
use crate::profile::RoadStrip;
use crate::water::beds::nearest_on;
use crate::water::crossings::{ReachSpan, SpanKind, Spans};
use crate::water::network::FlowNetwork;
use crate::water::pieces::{OTHER_WATER_M, SHEET_SHOWS_M};
use crate::water::wet::{Sheets, WaterSheet, steps};

/// How far above a road the water beside it may stand before it is told, in metres.
pub const HIGH_MIN_M: f64 = 0.5;

/// How far apart the places are that are read beside a road and along the edge of a plane, in metres.
const STEP_M: f64 = 0.5;

/// How far past the places that stand high the water of a reach is left out, in metres.
const LEFT_OUT_PAST_M: f64 = 1.0;

/// How short a piece of water between two places that are left out goes with them, in metres.
const LEFT_OUT_JOIN_M: f64 = 6.0;

/// How far the end of a stream beside a stretch that is left out may stand over the ground, in metres.
const OPEN_END_M: f64 = 1.0;

/// How far beyond the end of a sheet the ground is read, in metres.
const OPEN_END_PAST_M: f64 = 0.25;

/// How much longer a stretch gets at an end where the water ends in the air, in metres.
pub const OPEN_END_STEP_M: f64 = 4.0;

/// How far a sheet must stand over the ground to be seen, in metres.
const SEEN_M: f64 = 0.02;

/// How far outside a plane the next sheet is looked for, in metres.
const OUTSIDE_M: f64 = 0.05;

/// The most places read along one side of a plane.
const STEPS_MAX: f64 = 10_000.0;

/// A stretch of a road with higher water beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct HighRun {
    /// The strip, by its place in the list.
    pub strip: usize,
    /// The segment of the strip with the worst place.
    pub segment: usize,
    /// The worst place, on the centre line.
    pub at: Pt,
    /// How long it is, in metres.
    pub length_m: f64,
    /// How far above the road the water stands at the worst place, in metres.
    pub over_m: f64,
    /// The reach or the lake whose water it is.
    pub water: String,
    /// Every place of the water that stands so high beside the stretch, by the reach or the lake it is of.
    pub places: BTreeMap<String, Vec<Pt>>,
}

/// The stretches of `strips` with water on them or within `beside_m` of their edge that stands more than [`HIGH_MIN_M`] above them,
/// and no ground between the two that keeps it in. `ground` is the finished ground as the game reads it. Past the end of a
/// strip, and past a bridge at either side of it, the water is looked for as far ahead and round the corners ([`past_the_end`]).
/// A bridge has no water beside it, and a place `spared` holds (a ford) is left out.
#[must_use]
pub fn high_runs(
    strips: &[RoadStrip],
    sheets: &Sheets<'_>,
    ground: &dyn Fn(Pt) -> f64,
    spared: &dyn Fn(Pt) -> bool,
    beside_m: f64,
) -> Vec<HighRun> {
    let mut out = Vec::new();
    for (index, strip) in strips.iter().enumerate() {
        let on_a_bridge = |segment: Option<usize>| {
            segment.is_some_and(|segment| strip.bridge.get(segment).copied().unwrap_or(false))
        };
        let last = strip.joints.len().saturating_sub(2);
        let mut run: Option<HighRun> = None;
        for (segment, pair) in strip.joints.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            if on_a_bridge(Some(segment)) {
                out.extend(run.take());
                continue;
            }
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            let normal = (-(b.1 - a.1) / length, (b.0 - a.0) / length);
            // the highest water past the end `at` of the road, to which it runs in the direction `out`
            let past = |at: (f64, f64, f64), out: Pt| {
                let p = (at.0, at.1);
                (length > 0.0 && !spared(p))
                    .then(|| past_the_end(sheets, ground, (p, out), strip.half_width, beside_m))
                    .into_iter()
                    .flatten()
                    .map(|(surface, water, place)| (surface - at.2, water, place))
                    .filter(|(over, ..)| *over > HIGH_MIN_M)
                    .collect::<Vec<_>>()
            };
            let note =
                |run: &mut Option<HighRun>, p: Pt, step: f64, (over, water, place): Found<'_>| {
                    let run = run.get_or_insert_with(|| HighRun {
                        strip: index,
                        segment,
                        at: p,
                        length_m: 0.0,
                        over_m: 0.0,
                        water: String::new(),
                        places: BTreeMap::new(),
                    });
                    run.length_m += step;
                    run.places.entry(water.to_string()).or_default().push(place);
                    if over > run.over_m {
                        run.over_m = over;
                        run.at = p;
                        run.segment = segment;
                        run.water.clear();
                        run.water.push_str(water);
                    }
                };
            if segment == 0 || on_a_bridge(segment.checked_sub(1)) {
                for found in past(a, (-normal.1, normal.0)) {
                    note(&mut run, (a.0, a.1), 0.0, found);
                }
            }
            let (step, places) = steps((a.0, a.1), (b.0, b.1));
            for p in places {
                let share = (p.0 - a.0).hypot(p.1 - a.1) / length;
                let road = a.2 + (b.2 - a.2) * share;
                let highest = [-1.0, 1.0]
                    .into_iter()
                    .filter(|_| !spared(p))
                    .filter_map(|side| {
                        let to = |across: f64| {
                            let across = side * across;
                            (p.0 + normal.0 * across, p.1 + normal.1 * across)
                        };
                        beside(sheets, ground, &to, strip.half_width + beside_m)
                    })
                    .map(|(surface, water, at)| (surface - road, water, at))
                    .filter(|(over, ..)| *over > HIGH_MIN_M)
                    .max_by(|x, y| x.0.total_cmp(&y.0));
                if let Some(found) = highest {
                    note(&mut run, p, step, found);
                } else {
                    out.extend(run.take());
                }
            }
            if segment == last || on_a_bridge(segment.checked_add(1)) {
                for found in past(b, (normal.1, -normal.0)) {
                    note(&mut run, (b.0, b.1), 0.0, found);
                }
            }
        }
        out.extend(run.take());
    }
    out
}

/// Water that stands high: how far above the road, what water it is and where.
type Found<'a> = (f64, &'a str, Pt);

/// How many ways out are read round each corner of the end of a road, 15 degrees apart.
const CORNER_WAYS: i32 = 6;

/// How far the last piece of a road may reach past the end of its line, in metres.
const PIECE_PAST_M: f64 = 0.5;

/// The highest water on every way out past the end of a road ([`beside`]): straight on from places across its width, which is
/// `half_width` to each side, and fanned out from its two corners, `beside_m` metres far and [`PIECE_PAST_M`] more. `end` is the middle of the end and
/// the direction the road runs there.
fn past_the_end<'a>(
    sheets: &Sheets<'a>,
    ground: &dyn Fn(Pt) -> f64,
    ((x, y), (dx, dy)): (Pt, Pt),
    half_width: f64,
    beside_m: f64,
) -> Vec<Found<'a>> {
    let count = (2.0 * half_width / STEP_M).ceil().clamp(1.0, STEPS_MAX);
    let straight = std::iter::successors(Some(0.0), |k| Some(k + 1.0))
        .take_while(|k| *k <= count)
        .map(|k| (half_width * (2.0 * k / count - 1.0), 0.0));
    let corners = [-1.0, 1.0].into_iter().flat_map(|side| {
        (1..=CORNER_WAYS).map(move |k| {
            let turn = side * f64::from(k) * std::f64::consts::FRAC_PI_2 / f64::from(CORNER_WAYS);
            (side * half_width, turn)
        })
    });
    straight
        .chain(corners)
        .filter_map(|(across, turn)| {
            let from = (x - dy * across, y + dx * across);
            let (sin, cos) = turn.sin_cos();
            let way = (dx * cos - dy * sin, dy * cos + dx * sin);
            beside(
                sheets,
                ground,
                &|out| (from.0 + way.0 * out, from.1 + way.1 * out),
                beside_m + PIECE_PAST_M,
            )
        })
        .collect()
}

/// The highest water that shows on the way out of a road, from its middle to `end` metres from it, and that no ground
/// nearer to the road keeps in: its height, what water it is and where.
fn beside<'a>(
    sheets: &Sheets<'a>,
    ground: &dyn Fn(Pt) -> f64,
    to: &dyn Fn(f64) -> Pt,
    end: f64,
) -> Option<(f64, &'a str, Pt)> {
    let mut bank = f64::NEG_INFINITY;
    let mut highest: Option<(f64, &'a str, Pt)> = None;
    let count = (end / STEP_M).ceil().clamp(0.0, STEPS_MAX);
    let mut k = 0.0;
    while k <= count {
        let q = to((k * STEP_M).min(end));
        let own = ground(q);
        if let Some((surface, water)) = sheets.at(q)
            && surface > own + SEEN_M
            && surface > bank
            && highest.is_none_or(|(have, ..)| surface > have)
        {
            highest = Some((surface, water, q));
        }
        bank = bank.max(own);
        k += 1.0;
    }
    highest
}

/// The stretches of the reaches of `net` whose water stands high beside a road (`runs`), as spans that are left out, in
/// addition to `spans`: `None` where no reach stands high beside one. The water of a lake is not left out here.
///
/// A terrain of some metres a cell has no vertex left for a bank between a road and water within a cell of its edge, and the
/// water has come down as far as it may ([`crate::water::stands`]) before this is asked.
#[must_use]
pub fn left_out_beside(net: &FlowNetwork, spans: &Spans, runs: &[HighRun]) -> Option<Spans> {
    let mut out = spans.clone();
    let mut found = false;
    for reach in &net.reaches {
        let length = reach.length_m();
        let taken = spans.get(&reach.id).map_or(&[][..], Vec::as_slice);
        let mut stretches: Vec<(f64, f64)> = runs
            .iter()
            .flat_map(|run| run.places.get(&reach.id).map_or(&[][..], Vec::as_slice))
            .filter_map(|&p| Some(nearest_on(&reach.points, p)?.1))
            .map(|at| past_a_span(taken, at))
            .map(|(from, to)| (from.max(0.0), to.min(length)))
            .collect();
        stretches.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut parts: Vec<(f64, f64)> = Vec::new();
        for (from, to) in stretches {
            match parts.last_mut() {
                Some(last) if from <= last.1 + LEFT_OUT_JOIN_M => last.1 = last.1.max(to),
                _ => parts.push((from, to)),
            }
        }
        if parts.is_empty() {
            continue;
        }
        found = true;
        let of_reach = out.entry(reach.id.clone()).or_default();
        of_reach.extend(
            parts
                .into_iter()
                .map(|(from, to)| ReachSpan::left_out(from, to)),
        );
        of_reach.sort_by(|a, b| a.from_m.total_cmp(&b.from_m));
    }
    found.then_some(out)
}

/// `spans` with every stretch that is left out made [`OPEN_END_STEP_M`] longer at an end where the water beside it ends in the
/// air: the edge of the last of `sheets` there stands more than 1 m over `ground`, and no other water hides it.
/// `None` where no end is open. A river stays as it is: a longer gap in it looks worse than its end.
#[must_use]
pub fn left_out_open_ends(
    net: &FlowNetwork,
    spans: &Spans,
    sheets: &[WaterSheet],
    ground: &dyn Fn(Pt) -> f64,
) -> Option<Spans> {
    let all = Sheets::of(sheets);
    let mut by_water: BTreeMap<&str, Vec<&WaterSheet>> = BTreeMap::new();
    for sheet in sheets {
        by_water.entry(&sheet.water).or_default().push(sheet);
    }
    let mut out = spans.clone();
    let mut found = false;
    for reach in &net.reaches {
        let taken = spans.get(&reach.id).map_or(&[][..], Vec::as_slice);
        if reach.class == WaterClass::River
            || !taken.iter().any(|span| span.kind == SpanKind::LeftOut)
        {
            continue;
        }
        let laid: Vec<(f64, &WaterSheet)> = by_water
            .get(reach.id.as_str())
            .into_iter()
            .flatten()
            .filter_map(|&sheet| Some((nearest_on(&reach.points, sheet.centre)?.1, sheet)))
            .collect();
        let length = reach.length_m();
        let mut more = Vec::new();
        let left_out = || taken.iter().filter(|s| s.kind == SpanKind::LeftOut);
        for span in left_out() {
            // the last sheet before the stretch and the first one after it
            let before = laid.iter().filter(|(at, _)| *at < span.from_m);
            let after = laid.iter().filter(|(at, _)| *at > span.to_m);
            let before = before.max_by(|a, b| a.0.total_cmp(&b.0));
            let after = after.min_by(|a, b| a.0.total_cmp(&b.0));
            // an end within the next stretch, or at it, is no end of the water
            let ends =
                |at: f64, out: f64| !left_out().any(|s| s.from_m <= at + out && at + out <= s.to_m);
            if ends(span.from_m, -0.01)
                && before.is_some_and(|(at, sheet)| {
                    span.from_m - at <= sheet.half_length_m + OPEN_END_STEP_M
                        && ends_open(sheet, along_at(&reach.points, *at), &all, ground)
                })
            {
                more.push(ReachSpan::left_out(
                    (span.from_m - OPEN_END_STEP_M).max(0.0),
                    span.from_m,
                ));
            }
            if ends(span.to_m, 0.01)
                && after.is_some_and(|(at, sheet)| {
                    let (x, y) = along_at(&reach.points, *at);
                    at - span.to_m <= sheet.half_length_m + OPEN_END_STEP_M
                        && ends_open(sheet, (-x, -y), &all, ground)
                })
            {
                more.push(ReachSpan::left_out(
                    span.to_m,
                    (span.to_m + OPEN_END_STEP_M).min(length),
                ));
            }
        }
        more.retain(|span| span.to_m > span.from_m);
        if more.is_empty() {
            continue;
        }
        found = true;
        let of_reach = out.entry(reach.id.clone()).or_default();
        of_reach.extend(more);
        of_reach.sort_by(|a, b| a.from_m.total_cmp(&b.from_m));
    }
    found.then_some(out)
}

/// The way `points` run at `at` metres along them.
fn along_at(points: &[Pt], at: f64) -> Pt {
    let mut from = 0.0;
    let mut way = (0.0, 0.0);
    for pair in points.windows(2) {
        let &[a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length > 0.0 {
            way = (b.0 - a.0, b.1 - a.1);
        }
        from += length;
        if from >= at {
            break;
        }
    }
    way
}

/// Whether the end of `sheet` on its side towards `way` stands over `ground` with no other water of `all` to hide it.
fn ends_open(sheet: &WaterSheet, way: Pt, all: &Sheets<'_>, ground: &dyn Fn(Pt) -> f64) -> bool {
    let (ux, uy) = sheet.along;
    let into = if way.0 * ux + way.1 * uy < 0.0 {
        -1.0
    } else {
        1.0
    };
    let at_the_end = sheet.surface_m + into * sheet.half_length_m * sheet.slope;
    let out = into * (sheet.half_length_m + OPEN_END_PAST_M);
    let count = (2.0 * sheet.half_width_m / STEP_M)
        .ceil()
        .clamp(1.0, STEPS_MAX);
    std::iter::successors(Some(0.0), |k| Some(k + 1.0))
        .take_while(|k| *k <= count)
        .any(|k| {
            let across = sheet.half_width_m * (2.0 * k / count - 1.0);
            // a streambed is tilted sideways too
            let surface = at_the_end - across * sheet.bank;
            let p = (
                sheet.centre.0 + ux * out - uy * across,
                sheet.centre.1 + uy * out + ux * across,
            );
            surface - ground(p) > OPEN_END_M
                && !all
                    .at(p)
                    .is_some_and(|(other, _)| other > surface - OTHER_WATER_M)
        })
}

/// The stretch of a reach that is left out for the water at `at` metres along it. Where that lies in a stretch that is left
/// out already (`taken`), a piece reaches past one of its ends, and which one cannot be told from the place: the stretch
/// grows at both.
fn past_a_span(taken: &[ReachSpan], at: f64) -> (f64, f64) {
    taken
        .iter()
        .find(|s| s.kind == SpanKind::LeftOut && at > s.from_m && at < s.to_m)
        .map_or((at - LEFT_OUT_PAST_M, at + LEFT_OUT_PAST_M), |span| {
            let more = (at - span.from_m).min(span.to_m - at) + LEFT_OUT_PAST_M;
            (span.from_m - more, span.to_m + more)
        })
}

/// A stretch of the edge of a lake that hangs over the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct HangingEdge {
    /// The lake.
    pub lake: String,
    /// The worst place.
    pub at: Pt,
    /// How long it is, in metres.
    pub length_m: f64,
    /// How far over the ground it hangs at the worst place, in metres.
    pub hang_m: f64,
}

/// The stretches of the edges of the planes among `sheets` that stand more than [`SHEET_SHOWS_M`] over `ground`, a single
/// corner too, in the order of the sheets. `lake` tells the sheets of the lakes from the others. An edge with
/// other water at about its height beyond it is no edge.
#[must_use]
pub fn hanging_edges(
    sheets: &[WaterSheet],
    lake: &dyn Fn(&str) -> bool,
    ground: &dyn Fn(Pt) -> f64,
) -> Vec<HangingEdge> {
    let all = Sheets::of(sheets);
    let mut out = Vec::new();
    for sheet in sheets.iter().filter(|sheet| lake(&sheet.water)) {
        for (along, across) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            // the middle of the side, out along its normal, and the way along it
            let place = |out_m: f64, s: f64| {
                let u = along * (sheet.half_length_m + out_m) + across * s * sheet.half_length_m;
                let v = across * (sheet.half_width_m + out_m) + along * s * sheet.half_width_m;
                (
                    sheet.centre.0 + u * sheet.along.0 - v * sheet.along.1,
                    sheet.centre.1 + u * sheet.along.1 + v * sheet.along.0,
                )
            };
            let length = 2.0
                * if across == 0.0 {
                    sheet.half_width_m
                } else {
                    sheet.half_length_m
                };
            if !(length.is_finite() && length > 0.0) {
                continue;
            }
            let count = (length / STEP_M).ceil().clamp(1.0, STEPS_MAX);
            let mut run: Option<HangingEdge> = None;
            let mut k = 0.0;
            // from corner to corner, both among the places
            while k <= count {
                let s = 2.0 * k / count - 1.0;
                k += 1.0;
                let at = place(0.0, s);
                let hang = sheet.surface_m - ground(at);
                let goes_on = all
                    .at(place(OUTSIDE_M, s))
                    .is_some_and(|(surface, _)| surface > sheet.surface_m - OTHER_WATER_M);
                if !hang.is_finite() || hang <= SHEET_SHOWS_M || goes_on {
                    out.extend(run.take());
                    continue;
                }
                let run = run.get_or_insert_with(|| HangingEdge {
                    lake: sheet.water.clone(),
                    at,
                    length_m: 0.0,
                    hang_m: 0.0,
                });
                run.length_m += length / count;
                if hang > run.hang_m {
                    run.hang_m = hang;
                    run.at = at;
                }
            }
            out.extend(run.take());
        }
    }
    out
}
