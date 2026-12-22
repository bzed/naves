// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bridges over water (water plan Task 7): where a road or a railway crosses a river that OpenStreetMap gives no
//! bridge, one is added, and every bridge over water keeps [`WATER_CLEARANCE_M`]
//! over its surface.
//!
//! A road gets its bridge the way an OpenStreetMap bridge gets its part: [`road_cuts`] cuts the road from bank to
//! bank, over all the ground the river's bed and banks take, and
//! [`fit_spanning_bridges`](crate::bridgekind::fit_spanning_bridges) picks what stands there. A railway's bridge is
//! planned by [`added_bridges`] as its bridges over roads are: as long as the channel at the top of its banks divided
//! by the sine of the crossing angle, grown to whole models. Where there is none the crossing is [`Refused`] with the
//! reason, and the culvert rule takes it (a causeway, see [`leave_out`](crate::water::crossings::leave_out)).
//! [`under_bridges`] reads what water a bridge has under it, which both height solves keep its deck above.
//!
//! No input makes it panic.

use std::collections::BTreeMap;

use crate::bridgekind::{
    BridgeKind, BridgeSite, Choice, FILL_MAX_M, Fallback, choose, continuation,
};
use crate::catalog::{BridgeModel, Family, LineKind, PieceCatalog, RailPart, SLICE_M};
use crate::conform::BRIDGE_AIR_M;
use crate::dips::fit_span;
use crate::rail::along_line;
use crate::roadnet::{
    BridgeSpan, Rails, RoadGraph, Stretch, polyline_length, rail_graph, slice_points,
};
use crate::roadplace::place_rail_bridge;
use crate::water::beds::{MAX_CUT_REACH_M, Water, figures, nearest_on};
use crate::water::crossings::{CrossingKind, WaterCrossing, closes_water};
use crate::water::levels::Levels;
use crate::water::network::FlowNetwork;
use crate::water::{WATER_CLEARANCE_M, WATER_CLEARANCE_OSM_M};

type Pt = (f64, f64);

/// How often a bridge's line is read for the water under it, in metres.
const SAMPLE_M: f64 = 1.0;
/// The sine of the angle of a crossing is not taken smaller than this.
const SIN_MIN: f64 = 0.01;

/// The length of the longest straight rail bridge model of `catalog`, if there is one.
#[must_use]
pub fn longest_rail_bridge_m(catalog: &PieceCatalog) -> Option<f64> {
    catalog
        .rail(Family::Rail)
        .iter()
        .filter(|p| p.part == RailPart::Bridge && !p.model.contains("curve"))
        .map(|p| p.length_m)
        .filter(|length| length.is_finite() && *length > 0.0)
        .reduce(f64::max)
}

/// How far a road is read for the ground the carve takes, to each side of a crossing, in metres.
const CUT_WALK_M: f64 = 150.0;
/// The step it is read at, in metres.
const CUT_STEP_M: f64 = 0.5;
/// Ground lowered by less than this is no cut a bridge has to span, in metres.
const CUT_MIN_M: f64 = 0.5;

/// Beyond the channel a road is still on its way out of the water while its distance to it grows by at least this much
/// per metre of road: 45 degrees to the water or steeper.
const AWAY_MIN: f64 = 0.7;
/// A span stops this far short of a junction, a dead end or a bend (see
/// [`with_bridge_spans`](crate::roadnet::with_bridge_spans)).
const END_CLEAR_M: f64 = 1.0;

/// The length of the rail models a bridge on stretch `s` is laid with.
fn model_length(catalog: &PieceCatalog, s: &Stretch) -> Option<f64> {
    (s.family == Family::Rail && !s.path)
        .then(|| longest_rail_bridge_m(catalog))
        .flatten()
}

/// What [`road_cuts`] found for the roads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoadCuts {
    /// The spans to cut as bridge stretches ([`with_bridge_spans`](crate::roadnet::with_bridge_spans)).
    pub spans: Vec<BridgeSpan>,
    /// The crossings the spans are for.
    pub planned: Vec<WaterCrossing>,
    /// The crossings whose cut the road cannot span.
    pub refused: Vec<Refused>,
}

/// The spans of the road crossings of `crossings` that need a bridge added: from bank to bank of the river, over
/// all the ground of the road's line that the carve lowers there, and at least as far as the channel is wide at the
/// top of its banks. A cut that goes on beyond a stretch goes on into the road that continues it. Where a junction,
/// the end of the road, another bridge or a tunnel stands in the lowered ground, the crossing is refused.
///
/// `ground` is the ground before any road shapes it, `cell_m` the terrain's cell.
#[must_use]
pub fn road_cuts(
    crossings: &[WaterCrossing],
    net: &FlowNetwork,
    levels: &Levels,
    graph: &RoadGraph,
    ground: &dyn Fn(Pt) -> f64,
    cell_m: f64,
) -> RoadCuts {
    let _span = tracing::debug_span!("fn.water.road_cuts").entered();
    let ids: BTreeMap<&str, usize> = graph
        .stretches
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let mut out = RoadCuts::default();
    for crossing in crossings
        .iter()
        .filter(|c| !c.rail && c.kind == (CrossingKind::Bridge { added: true }))
    {
        let (Some(&index), Some(reach)) = (
            ids.get(crossing.line.as_str()),
            net.reaches.iter().find(|r| r.id == crossing.reach),
        ) else {
            continue;
        };
        let Some(stretch) = graph.stretches.get(index) else {
            continue;
        };
        let (bed_m, _, slope) = figures(reach.channel);
        let bed_half = if bed_m < 2.0 * cell_m {
            cell_m / 2.0
        } else {
            bed_m / 2.0
        };
        let reach_out = MAX_CUT_REACH_M.max(reach.channel.top_m() / 2.0);
        let channel = reach.channel.top_m() / 2.0 + cell_m;
        // whether the carve lowers the ground at `p`, as `dig_reach` shapes it: the bed, then the bank top one cell
        // out, then up at the class's slope. Beyond the channel the road may shape that ground itself, so there it
        // counts only while the road, from `behind` to `ahead`, still leads away from the water
        let lowered = |p: Pt, behind: Pt, ahead: Pt| {
            let Some((distance, along)) = nearest_on(&reach.points, p) else {
                return false;
            };
            if distance <= bed_half {
                return true;
            }
            let leads_away = || {
                let off = |q: Pt| nearest_on(&reach.points, q).map(|(d, _)| d);
                off(behind).zip(off(ahead)).is_some_and(|(near, far)| {
                    far - near >= AWAY_MIN * (ahead.0 - behind.0).hypot(ahead.1 - behind.1)
                })
            };
            distance <= reach_out
                && (distance <= channel || leads_away())
                && levels.bank_top(&reach.id, along).is_some_and(|bank| {
                    ground(p) > bank + (distance - bed_half - cell_m).max(0.0) * slope + CUT_MIN_M
                })
        };
        let sin = crossing.angle_deg.to_radians().sin().max(SIN_MIN);
        let half = reach.channel.top_m() / sin / 2.0;
        let along = along_line(&stretch.points, crossing.at);
        let mut spans: Vec<BridgeSpan> = Vec::new();
        let mut refused = None;
        for forward in [false, true] {
            if let Err(why) = walk(graph, (index, along), forward, half, &lowered, &mut spans) {
                refused = Some(why);
            }
        }
        if let Some(why) = refused {
            out.refused.push(Refused {
                crossing: crossing.clone(),
                why,
            });
        } else {
            out.spans.append(&mut joined_up(spans));
            out.planned.push(crossing.clone());
        }
    }
    out
}

/// The spans with those of one stretch that meet or overlap made one.
fn joined_up(mut spans: Vec<BridgeSpan>) -> Vec<BridgeSpan> {
    spans.sort_by(|a, b| {
        a.stretch
            .cmp(&b.stretch)
            .then(a.from_m.total_cmp(&b.from_m))
    });
    let mut out: Vec<BridgeSpan> = Vec::new();
    for span in spans {
        match out.last_mut() {
            Some(last) if last.stretch == span.stretch && span.from_m <= last.to_m + 1e-6 => {
                last.to_m = last.to_m.max(span.to_m);
            }
            _ => out.push(span),
        }
    }
    out
}

/// Walks the road from `from_m` of stretch `index` towards its end (`forward`) or its start, for as long as it is
/// within `half` metres of where it began or `lowered`, into the stretches that continue it, and adds the spans of
/// what it walked.
///
/// # Errors
///
/// Why the lowered ground cannot be spanned.
fn walk(
    graph: &RoadGraph,
    (mut index, mut from_m): (usize, f64),
    mut forward: bool,
    half: f64,
    lowered: &dyn Fn(Pt, Pt, Pt) -> bool,
    spans: &mut Vec<BridgeSpan>,
) -> Result<(), String> {
    let mut walked = 0.0_f64;
    loop {
        let Some(stretch) = graph.stretches.get(index) else {
            return Ok(());
        };
        let total = polyline_length(&stretch.points);
        if !total.is_finite() {
            return Ok(());
        }
        let next = continuation(graph, index, !forward);
        // where the road goes on nowhere, a span keeps clear of the end
        let clear = if next.is_ok() { 0.0 } else { END_CLEAR_M };
        let end = if forward { total - clear } else { clear };
        let mut at = from_m;
        // whether the ground the road takes at `at` is lowered under it
        let taken = |at: f64| {
            let step = if forward { CUT_STEP_M } else { -CUT_STEP_M };
            let point = |m: f64| {
                let m = m.clamp(0.0, total);
                slice_points(&stretch.points, m, m).first().copied()
            };
            point(at)
                .zip(point(at - step))
                .zip(point(at + step))
                .is_some_and(|((p, behind), ahead)| lowered(p, behind, ahead))
        };
        let done = loop {
            let wanted = walked < half || taken(at);
            if !wanted {
                break true;
            }
            if walked > CUT_WALK_M {
                return Err(format!(
                    "the river cuts the ground along more than {CUT_WALK_M:.0} m of the road"
                ));
            }
            let left = if forward { end - at } else { at - end };
            if left <= 0.0 {
                break false;
            }
            let step = CUT_STEP_M.min(left);
            walked += step;
            at += if forward { step } else { -step };
        };
        let (a, b) = (from_m.min(at), from_m.max(at));
        if b - a > 1e-6 {
            spans.push(BridgeSpan {
                stretch: index,
                from_m: a,
                to_m: b,
            });
        }
        if done {
            return Ok(());
        }
        match next {
            Ok(n) => {
                let node = if forward { stretch.end } else { stretch.start };
                let Some(neighbour) = graph.stretches.get(n) else {
                    return Ok(());
                };
                forward = neighbour.start == node;
                from_m = if forward {
                    0.0
                } else {
                    polyline_length(&neighbour.points)
                };
                index = n;
            }
            Err(why) => {
                // the clearance before a junction or an end may be all that is missing of the channel's width: only
                // lowered ground has to be spanned
                return if taken(end) {
                    Err(format!(
                        "the river cuts the ground up to {why}, which no bridge may span"
                    ))
                } else {
                    Ok(())
                };
            }
        }
    }
}

/// A bridge to add over the water.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    /// The crossing it is made for.
    pub crossing: WaterCrossing,
    /// The span; its `stretch` indexes the stretches of the roads, or of the rails for a rail crossing.
    pub span: BridgeSpan,
}

/// A river crossing without an OpenStreetMap bridge that gets none.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    /// The crossing.
    pub crossing: WaterCrossing,
    /// Why, in words.
    pub why: String,
}

/// What [`added_bridges`] found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Added {
    /// The bridges of railways.
    pub rails: Vec<Planned>,
    /// The crossings that get none.
    pub refused: Vec<Refused>,
}

/// The bridges of the railway crossings of `crossings` that need one added (rivers without an OpenStreetMap bridge),
/// on the railways of `rails` the crossings were read on.
#[must_use]
pub fn added_bridges(
    crossings: &[WaterCrossing],
    net: &FlowNetwork,
    rails: &Rails,
    catalog: &PieceCatalog,
) -> Added {
    let _span = tracing::debug_span!("fn.water.added_bridges").entered();
    let graph = rail_graph(rails);
    let ids: BTreeMap<&str, usize> = graph
        .stretches
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let tops: BTreeMap<&str, f64> = net
        .reaches
        .iter()
        .map(|r| (r.id.as_str(), r.channel.top_m()))
        .collect();
    let mut out = Added::default();
    for crossing in crossings
        .iter()
        .filter(|c| c.rail && c.kind == (CrossingKind::Bridge { added: true }))
    {
        let (Some(&index), Some(&top)) = (
            ids.get(crossing.line.as_str()),
            tops.get(crossing.reach.as_str()),
        ) else {
            continue;
        };
        let Some(stretch) = graph.stretches.get(index) else {
            continue;
        };
        match plan_one(crossing, &graph, (index, stretch), top, catalog) {
            Ok(span) => out.rails.push(Planned {
                crossing: crossing.clone(),
                span,
            }),
            Err(why) => out.refused.push(Refused {
                crossing: crossing.clone(),
                why,
            }),
        }
    }
    out
}

/// The span of the bridge of the rail `crossing` over a channel `top_m` wide at the top of its banks.
fn plan_one(
    crossing: &WaterCrossing,
    graph: &RoadGraph,
    (index, stretch): (usize, &Stretch),
    top_m: f64,
    catalog: &PieceCatalog,
) -> Result<BridgeSpan, String> {
    let length = model_length(catalog, stretch)
        .ok_or_else(|| "the game has no bridge model for this line".to_string())?;
    let sin = crossing.angle_deg.to_radians().sin().max(SIN_MIN);
    let need = top_m / sin;
    let along = along_line(&stretch.points, crossing.at);
    let span = fit_span(graph, index, along - need / 2.0, along + need / 2.0, length)
        .map_err(|no| no.reason().to_string())?;
    // a rail bridge is a chain of chords that may not follow a tight curve: asked before the track is cut
    let line = slice_points(&stretch.points, span.from_m, span.to_m);
    if !matches!(
        place_rail_bridge(catalog, stretch.family, &line, None),
        Some(Ok(_))
    ) {
        return Err("the rail bridge models cannot follow the line".to_string());
    }
    Ok(span)
}

/// Ground this much over the underside of a model is not held against it, in metres.
const HANG_TOL_M: f64 = 0.05;

/// [`choose`], and for a bridge Náves adds over water ([`BridgeSite::added`]): a model that cannot stand in the room the water leaves it is left
/// out, and the next one, or panels, takes its place.
///
/// The room is that between the deck and `ground`, the terrain as the carve leaves it, along the whole model: the
/// deck stands [`WATER_CLEARANCE_M`] and its thickness over the water (`water`, the surface at a place, if there is
/// water there), or higher where the line between the ground at the part's two ends does. What hangs under the model
/// must have that room, and at each end the ground must be no more than [`FILL_MAX_M`] under the deck. What hangs
/// within a cell (`cell_m`) of an end is where the deck meets the ground and is not asked about.
#[must_use]
pub fn choose_over_water(
    catalog: &PieceCatalog,
    site: &BridgeSite,
    ground: &dyn Fn(Pt) -> f64,
    water: &dyn Fn(Pt) -> Option<f64>,
    cell_m: f64,
) -> Choice {
    if !site.added {
        return choose(catalog, site);
    }
    let mut less = catalog.clone();
    let mut left_out = Vec::new();
    loop {
        let mut choice = choose(&less, site);
        let unfit = match &choice.kind {
            BridgeKind::Model { model, .. } | BridgeKind::Curve { model, .. } => less
                .bridges()
                .iter()
                .find(|b| &b.model == model)
                .and_then(|b| unfit(b, site, &choice, ground, water, cell_m)),
            _ => None,
        };
        let Some(why) = unfit else {
            left_out.append(&mut choice.fallback);
            choice.fallback = left_out;
            return choice;
        };
        if let Fallback::ModelTooDeep { model, .. } | Fallback::ModelEndsHigh { model, .. } = &why {
            less = less.without_bridge(model);
        }
        left_out.push(why);
    }
}

/// Why the part `choice` of `model` on `site` cannot stand there; `None` where it can, or where nothing can be read
/// (no water, a site of no length).
fn unfit(
    model: &BridgeModel,
    site: &BridgeSite,
    choice: &Choice,
    ground: &dyn Fn(Pt) -> f64,
    water: &dyn Fn(Pt) -> Option<f64>,
    cell_m: f64,
) -> Option<Fallback> {
    let (&a, &b) = (site.points.first()?, site.points.last()?);
    let chord = (b.0 - a.0).hypot(b.1 - a.1);
    let (length, part) = (model.length, choice.length);
    if !(chord > 1e-6 && length > 1e-6 && part.is_finite() && part > 0.0) {
        return None;
    }
    let u = ((b.0 - a.0) / chord, (b.1 - a.1) / chord);
    let at = |along: f64, across: f64| {
        let s = along - choice.grown.0;
        (a.0 + u.0 * s - u.1 * across, a.1 + u.1 * s + u.0 * across)
    };
    let stations = std::iter::successors(Some(0.0_f64), move |x| {
        (*x < part).then(|| (x + CUT_STEP_M).min(part))
    });
    let surface = stations
        .clone()
        .filter_map(|x| water(at(x, 0.0)))
        .reduce(f64::max)?;
    let over_water = surface + WATER_CLEARANCE_M + model.deck_thickness;
    let (first, second) = (ground(at(0.0, 0.0)), ground(at(part, 0.0)));
    let deck = |x: f64| over_water.max(first + (second - first) * x / part);
    let too_deep = stations
        .filter(|x| *x > cell_m && *x < part - cell_m)
        .flat_map(|x| {
            let under = deck(x) - hang_at(model, x % length) - BRIDGE_AIR_M;
            [-model.width / 2.0, 0.0, model.width / 2.0].map(|across| ground(at(x, across)) - under)
        })
        .reduce(f64::max)
        .filter(|missing| *missing > HANG_TOL_M);
    if let Some(missing_m) = too_deep {
        return Some(Fallback::ModelTooDeep {
            model: model.model.clone(),
            missing_m,
        });
    }
    // the parts run past the cut and off the rise the cut goes through: no embankment fills up under their end
    [(a, 0.0, first), (b, part, second)]
        .into_iter()
        .filter(|(cut_end, _, end)| ground(*cut_end) - end > BRIDGE_AIR_M)
        .map(|(_, x, end)| deck(x) - end)
        .reduce(f64::max)
        .filter(|above| *above > FILL_MAX_M)
        .map(|above_m| Fallback::ModelEndsHigh {
            model: model.model.clone(),
            above_m,
        })
}

/// What hangs under `model` at `along` metres from its first port, without what stands.
fn hang_at(model: &BridgeModel, along: f64) -> f64 {
    let under = &model.underside;
    let slices = under.depth.len();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a slice index, clamped to the slices"
    )]
    let slice =
        ((along.max(0.0) / SLICE_M).floor().min(1.0e9) as usize).min(slices.saturating_sub(1));
    under
        .hang
        .get(slice)
        .or_else(|| under.depth.get(slice))
        .copied()
        .unwrap_or(0.0)
        .max(0.0)
}

/// The spans of the water bridges `water` of one kind of line with the spans of other reasons (dips, separations)
/// `others` added: spans of two sources never overlap, and a crossing the water table decided is no dip.
///
/// Where another span meets a water span, one span covering both takes their place if there is room for it, else the
/// water span stays alone. A span that lies over a crossing that needs a bridge and has none (`crossed`, the stretch
/// index and the metres along it of each) is dropped as well: that crossing is a causeway.
#[must_use]
pub fn join_spans(
    water: &[Planned],
    others: Vec<BridgeSpan>,
    refused: &[&Refused],
    graph: &RoadGraph,
    catalog: &PieceCatalog,
) -> Vec<BridgeSpan> {
    // where each crossing that gets none lies: the stretch and the metres along it
    let causeways: Vec<(usize, f64)> = refused
        .iter()
        .filter_map(|r| {
            let index = graph
                .stretches
                .iter()
                .position(|s| s.id == r.crossing.line)?;
            let along = along_line(&graph.stretches.get(index)?.points, r.crossing.at);
            Some((index, along))
        })
        .collect();
    let mut out: Vec<BridgeSpan> = Vec::new();
    for planned in water {
        out.push(planned.span.clone());
    }
    let waters = out.len();
    for span in others {
        if causeways
            .iter()
            .any(|&(stretch, at)| stretch == span.stretch && span.from_m <= at && at <= span.to_m)
        {
            continue;
        }
        let meets = out.iter().take(waters).position(|o| {
            o.stretch == span.stretch && o.from_m < span.to_m && span.from_m < o.to_m
        });
        let Some(slot) = meets.and_then(|position| out.get_mut(position)) else {
            out.push(span);
            continue;
        };
        let joined = graph
            .stretches
            .get(span.stretch)
            .and_then(|s| model_length(catalog, s))
            .and_then(|length| {
                fit_span(
                    graph,
                    span.stretch,
                    slot.from_m.min(span.from_m),
                    slot.to_m.max(span.to_m),
                    length,
                )
                .ok()
            });
        if let Some(joined) = joined {
            *slot = joined;
        }
    }
    out
}

/// [`join_spans`] for the spans of the railways, which index the stretches of `rails`.
#[must_use]
pub fn join_rail_spans(
    water: &[Planned],
    others: Vec<BridgeSpan>,
    refused: &[&Refused],
    rails: &Rails,
    catalog: &PieceCatalog,
) -> Vec<BridgeSpan> {
    join_spans(water, others, refused, &rail_graph(rails), catalog)
}

/// The water under the deck of a bridge at one place.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterUnderDeck {
    /// The id of the bridge stretch.
    pub stretch: String,
    /// The place on the bridge's line, in map metres.
    pub at: Pt,
    /// The water surface there, in metres.
    pub surface: f64,
    /// How thick the deck is there, in metres.
    pub thickness: f64,
    /// How far over the surface the height solves keep the underside of this deck, in metres:
    /// [`WATER_CLEARANCE_M`] for a bridge Náves adds,
    /// [`WATER_CLEARANCE_OSM_M`] for one of OpenStreetMap, whose height the roads
    /// beside it decide.
    pub wanted: f64,
    /// Whether the bridge is a railway's: rail heights are constants, so the solve never raises it.
    pub rail: bool,
}

/// The places of every bridge of `graph` (roads and, joined to them, railways) that the water under it sets the
/// height of its deck at: of every stretch of the bridge that lies over water, its two ends over the water, its
/// middle, and the place where the surface and the deck ask most. Closed bridges (fills, embankments, culverts,
/// levelled pieces) have no water under them. Which bridges of the roads Náves added,
/// [`Water::with_added_decks`] says; a railway's added bridge keeps its height anyway.
#[must_use]
pub fn under_bridges(
    graph: &RoadGraph,
    water: &Water<'_>,
    thickness: &dyn Fn(&Stretch) -> Option<f64>,
) -> Vec<WaterUnderDeck> {
    let _span = tracing::debug_span!("fn.water.under_bridges").entered();
    let mut out = Vec::new();
    for stretch in graph
        .stretches
        .iter()
        .filter(|s| s.bridge && !s.tunnel && !closes_water(s))
    {
        let total = polyline_length(&stretch.points);
        if !total.is_finite() {
            continue;
        }
        let rail = stretch.family.line_kind() == LineKind::Rail;
        let mut run: Vec<WaterUnderDeck> = Vec::new();
        let Some(thickness) = thickness(stretch) else {
            continue;
        };
        let wanted = if water.is_added_deck(&stretch.id) {
            WATER_CLEARANCE_M
        } else {
            WATER_CLEARANCE_OSM_M
        };
        let mut s = 0.0_f64;
        loop {
            let at = slice_points(&stretch.points, s, s).first().copied();
            let here = at.and_then(|at| {
                let surface = water.surface_over(at)?;
                Some(WaterUnderDeck {
                    stretch: stretch.id.clone(),
                    at,
                    surface,
                    thickness,
                    wanted,
                    rail,
                })
            });
            match here {
                Some(here) => run.push(here),
                None => {
                    keep(&mut out, &mut run);
                }
            }
            if s >= total {
                break;
            }
            s = (s + SAMPLE_M).min(total);
        }
        keep(&mut out, &mut run);
    }
    out
}

/// The stations of one run of water under a deck that are kept.
fn keep(out: &mut Vec<WaterUnderDeck>, run: &mut Vec<WaterUnderDeck>) {
    let Some(last) = run.len().checked_sub(1) else {
        return;
    };
    let most = run
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.surface.total_cmp(&b.1.surface).then(b.0.cmp(&a.0)))
        .map_or(0, |(i, _)| i);
    let mut picked = vec![0, last / 2, most, last];
    picked.sort_unstable();
    picked.dedup();
    for index in picked {
        if let Some(station) = run.get(index) {
            out.push(station.clone());
        }
    }
    run.clear();
}
