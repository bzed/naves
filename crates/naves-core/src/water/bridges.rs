// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bridges over water (water plan Task 7): where a road or a railway crosses a river that OpenStreetMap gives no
//! bridge, one is added, and every bridge over water keeps [`WATER_CLEARANCE_M`](crate::water::WATER_CLEARANCE_M)
//! over its surface.
//!
//! [`added_bridges`] plans the spans as the build plans a bridge over a dip or a road over a rail
//! ([`with_bridge_spans`](crate::roadnet::with_bridge_spans) cuts them): as long as the channel at the top of its
//! banks divided by the sine of the crossing angle, grown to whole models. Where there is no model or no room for one
//! the crossing is [`Refused`] with the reason, and the culvert rule takes it (a causeway, see
//! [`leave_out`](crate::water::crossings::leave_out)). [`under_bridges`] reads what water a bridge has under it, which
//! both height solves keep its deck above.
//!
//! No input makes it panic.

use std::collections::BTreeMap;

use crate::catalog::{Family, LineKind, PieceCatalog, RailPart};
use crate::dips::fit_span;
use crate::rail::along_line;
use crate::roadnet::{
    BridgeSpan, Rails, RoadGraph, Stretch, polyline_length, rail_graph, slice_points,
};
use crate::roadplace::{longest_bridge, place_rail_bridge};
use crate::water::beds::Water;
use crate::water::crossings::{CrossingKind, WaterCrossing, closes_water};
use crate::water::network::FlowNetwork;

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

/// The length of the models a bridge on stretch `s` is laid with.
fn model_length(catalog: &PieceCatalog, s: &Stretch) -> Option<f64> {
    if s.family.line_kind() == LineKind::Rail {
        (s.family == Family::Rail && !s.path)
            .then(|| longest_rail_bridge_m(catalog))
            .flatten()
    } else {
        longest_bridge(catalog, s.family).map(|model| model.length)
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
    /// The bridges of roads.
    pub roads: Vec<Planned>,
    /// The bridges of railways.
    pub rails: Vec<Planned>,
    /// The crossings that get none.
    pub refused: Vec<Refused>,
}

/// The bridges of the crossings of `crossings` that need one added (rivers without an OpenStreetMap bridge), on the
/// roads of `graph` and the railways of `rails` the crossings were read on.
#[must_use]
pub fn added_bridges(
    crossings: &[WaterCrossing],
    net: &FlowNetwork,
    graph: &RoadGraph,
    rails: &Rails,
    catalog: &PieceCatalog,
) -> Added {
    let _span = tracing::debug_span!("fn.water.added_bridges").entered();
    let rail = rail_graph(rails);
    let by_id = |graph: &RoadGraph| -> BTreeMap<String, usize> {
        graph
            .stretches
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.clone(), i))
            .collect()
    };
    let (road_ids, rail_ids) = (by_id(graph), by_id(&rail));
    let tops: BTreeMap<&str, f64> = net
        .reaches
        .iter()
        .map(|r| (r.id.as_str(), r.channel.top_m()))
        .collect();
    let mut out = Added::default();
    for crossing in crossings
        .iter()
        .filter(|c| c.kind == (CrossingKind::Bridge { added: true }))
    {
        let (graph, ids) = if crossing.rail {
            (&rail, &rail_ids)
        } else {
            (graph, &road_ids)
        };
        let (Some(&index), Some(&top)) =
            (ids.get(&crossing.line), tops.get(crossing.reach.as_str()))
        else {
            continue;
        };
        let Some(stretch) = graph.stretches.get(index) else {
            continue;
        };
        match plan_one(crossing, graph, (index, stretch), top, catalog) {
            Ok(span) => {
                let planned = Planned {
                    crossing: crossing.clone(),
                    span,
                };
                if crossing.rail {
                    out.rails.push(planned);
                } else {
                    out.roads.push(planned);
                }
            }
            Err(why) => out.refused.push(Refused {
                crossing: crossing.clone(),
                why,
            }),
        }
    }
    out
}

/// The span of the bridge of `crossing` over a channel `top_m` wide at the top of its banks.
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
    if crossing.rail {
        let line = slice_points(&stretch.points, span.from_m, span.to_m);
        if !matches!(
            place_rail_bridge(catalog, stretch.family, &line, None),
            Some(Ok(_))
        ) {
            return Err("the rail bridge models cannot follow the line".to_string());
        }
    }
    Ok(span)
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
    let union = |out: &mut Vec<BridgeSpan>, span: BridgeSpan| {
        let meets = out.iter().position(|o| {
            o.stretch == span.stretch && o.from_m < span.to_m && span.from_m < o.to_m
        });
        let Some(position) = meets else {
            out.push(span);
            return;
        };
        let Some(slot) = out.get_mut(position) else {
            return;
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
    };
    for planned in water {
        union(&mut out, planned.span.clone());
    }
    for span in others {
        if causeways
            .iter()
            .any(|&(stretch, at)| stretch == span.stretch && span.from_m <= at && at <= span.to_m)
        {
            continue;
        }
        union(&mut out, span);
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
    /// Whether the bridge is a railway's: rail heights are constants, so the solve never raises it.
    pub rail: bool,
}

/// The places of every bridge of `graph` (roads and, joined to them, railways) that the water under it sets the
/// height of its deck at: of every stretch of the bridge that lies over water, its two ends over the water, its
/// middle, and the place where the surface and the deck ask most. Closed bridges (fills, embankments, culverts,
/// levelled pieces) have no water under them.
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
