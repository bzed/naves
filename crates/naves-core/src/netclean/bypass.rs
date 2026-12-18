// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Step 2b of the road simplification: a bypass, a short way that leaves a road and comes back to the same road
//! with nothing else on it, is not placed (see
//! `docs/superpowers/specs/2026-12-08-road-simplification-design.md`, "Step 2b: bypasses").
//!
//! The step works on the graph, not on faces, so it also sees a loop that passes under its own road in a tunnel.
//! It only drops stretches; nothing moves and no node is made.

use std::collections::{BTreeMap, BTreeSet};

use super::island::{TWIN_LENGTH_RATIO, every_metre, nearest};
use super::{components, degrees, middle, rebuilt};
use crate::roadnet::{Chain, RoadGraph, Stretch, chains_with, family_rank, polyline_length, rings};

/// The longest chain that is a bypass (metres).
pub const BYPASS_MAX_M: f64 = 80.0;

/// The furthest a point of the bypass lies from the way that stays (metres).
pub const BYPASS_REACH_M: f64 = 30.0;

/// The furthest a point of a chain that is about as long as the way that stays (see
/// [`TWIN_LENGTH_RATIO`]) may lie from that way (metres): two such ways are the sides of a block, not a loop and its
/// road, unless they run close together.
pub const BYPASS_TWIN_REACH_M: f64 = 15.0;

/// How often the chains are found and tried again.
pub const BYPASS_ROUNDS: usize = 3;

type Point = (f64, f64);

/// A bypass that was dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedBypass {
    /// The ids of the chain's stretches, sorted.
    pub dropped: Vec<String>,
    /// The id of the first stretch of the way that stays.
    pub road: String,
    /// The length of the chain in metres.
    pub length_m: f64,
    /// The length of the way that stays in metres.
    pub way_m: f64,
    /// The furthest point of the chain from that way, in metres.
    pub reach_m: f64,
    /// The middle of the chain.
    pub at: Point,
}

/// A loop that passes the length, way and reach tests and was left as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptBypass {
    /// The ids of the chain's stretches, sorted.
    pub stretches: Vec<String>,
    /// The id of the first stretch of the way beside it.
    pub road: String,
    /// Why: `fixed_roads` (a bridge, roundabout or held stretch), `lot_entry` (a node inside the chain), `higher_road`, `twin_way` (the chain is shorter than
    /// [`TWIN_LENGTH_RATIO`] times the way and lies further than [`BYPASS_TWIN_REACH_M`] from it) or `would_split`.
    pub reason: &'static str,
    /// The middle of the chain.
    pub at: Point,
}

/// A chain of stretches between two nodes of three or more arms, with nothing leaving it in between.
struct Candidate {
    /// The stretch ids in walking order.
    ids: Vec<String>,
    /// The nodes in walking order, both ends included.
    nodes: Vec<i64>,
    /// The line from the first node to the last.
    points: Vec<Point>,
    length: f64,
}

/// The way that stays: a part of a through road between the ends of a chain.
struct Way {
    first_id: String,
    length: f64,
    points: Vec<Point>,
    lowest_family: u8,
}

/// The line of the stretches `links` (index, reversed) in walking order.
fn line_of(graph: &RoadGraph, links: &[(usize, bool)]) -> Vec<Point> {
    let mut line: Vec<Point> = Vec::new();
    for &(index, reversed) in links {
        let Some(s) = graph.stretches.get(index) else {
            continue;
        };
        let skip = usize::from(!line.is_empty());
        if reversed {
            line.extend(s.points.iter().rev().skip(skip).copied());
        } else {
            line.extend(s.points.iter().skip(skip).copied());
        }
    }
    line
}

/// Whether every point of the line is a finite number.
fn finite(points: &[Point]) -> bool {
    points.iter().all(|p| p.0.is_finite() && p.1.is_finite())
}

/// The chains of the graph that are bypass candidates, each once (from the end with the lower node id).
fn candidates(graph: &RoadGraph) -> Vec<Candidate> {
    let degree = degrees(graph);
    let mut arms: BTreeMap<i64, Vec<(usize, i64)>> = BTreeMap::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        arms.entry(s.start).or_default().push((i, s.end));
        arms.entry(s.end).or_default().push((i, s.start));
    }
    let mut found = Vec::new();
    for (&a, &d) in &degree {
        if d < 3 {
            continue;
        }
        for &(first, to) in arms.get(&a).map_or(&[][..], Vec::as_slice) {
            let mut walk = vec![(first, a)];
            let mut nodes = vec![a, to];
            let (mut at, mut came) = (to, first);
            let mut whole = true;
            while degree.get(&at).copied() == Some(2) {
                let next = arms
                    .get(&at)
                    .and_then(|v| v.iter().find(|e| e.0 != came))
                    .copied();
                let Some((next, onto)) = next else {
                    whole = false;
                    break;
                };
                if walk.len() > graph.stretches.len() {
                    whole = false;
                    break;
                }
                walk.push((next, at));
                nodes.push(onto);
                (at, came) = (onto, next);
            }
            if !whole || at <= a || degree.get(&at).copied().unwrap_or(0) < 3 {
                continue;
            }
            let links: Vec<(usize, bool)> = walk
                .iter()
                .map(|&(i, from)| (i, graph.stretches.get(i).is_some_and(|s| s.start != from)))
                .collect();
            let points = line_of(graph, &links);
            let length = if finite(&points) {
                polyline_length(&points)
            } else {
                f64::NAN
            };
            let ids = walk
                .iter()
                .filter_map(|&(i, _)| graph.stretches.get(i).map(|s| s.id.clone()))
                .collect();
            found.push(Candidate {
                ids,
                nodes,
                points,
                length,
            });
        }
    }
    found
}

/// The shortest part between nodes `a` and `b` of a through road of `chains` that uses none of the stretches
/// `used` (the chain that holds it may go on into them).
fn way_between(
    graph: &RoadGraph,
    chains: &[Chain],
    a: i64,
    b: i64,
    used: &BTreeSet<usize>,
) -> Option<Way> {
    let mut best: Option<Way> = None;
    for chain in chains {
        let links: Vec<(usize, bool)> = chain
            .links
            .iter()
            .map(|l| (l.stretch, l.reversed))
            .collect();
        // The node before each link, and the last one.
        let mut nodes: Vec<i64> = links
            .iter()
            .filter_map(|&(i, rev)| {
                graph
                    .stretches
                    .get(i)
                    .map(|s| if rev { s.end } else { s.start })
            })
            .collect();
        nodes.extend(links.last().and_then(|&(i, rev)| {
            graph
                .stretches
                .get(i)
                .map(|s| if rev { s.start } else { s.end })
        }));
        for (i, _) in nodes.iter().enumerate().filter(|(_, n)| **n == a) {
            for (j, _) in nodes.iter().enumerate().filter(|(_, n)| **n == b) {
                let (lo, hi) = (i.min(j), i.max(j));
                let Some(part) = links.get(lo..hi) else {
                    continue;
                };
                if part.is_empty() || part.iter().any(|(k, _)| used.contains(k)) {
                    continue;
                }
                let points = line_of(graph, part);
                if !finite(&points) {
                    continue;
                }
                let length = polyline_length(&points);
                let first_id = part
                    .first()
                    .and_then(|&(k, _)| graph.stretches.get(k))
                    .map(|s| s.id.clone())
                    .unwrap_or_default();
                let lowest_family = part
                    .iter()
                    .filter_map(|&(k, _)| graph.stretches.get(k))
                    .map(|s| family_rank(s.family))
                    .max()
                    .unwrap_or(0);
                let better = best.as_ref().is_none_or(|w| {
                    length
                        .total_cmp(&w.length)
                        .then_with(|| first_id.cmp(&w.first_id))
                        .is_lt()
                });
                if better {
                    best = Some(Way {
                        first_id,
                        length,
                        points,
                        lowest_family,
                    });
                }
            }
        }
    }
    best
}

/// The furthest a point of `line`, sampled each metre, lies from `way`; `None` where that is not a number.
fn reach_of(line: &[Point], way: &[Point]) -> Option<f64> {
    let mut reach = 0.0_f64;
    for p in every_metre(line) {
        let (_, _, gap) = nearest(way, p)?;
        if !gap.is_finite() {
            return None;
        }
        reach = reach.max(gap);
    }
    Some(reach)
}

/// Why a chain that passed the length, way and reach tests stays, if it does (not `would_split`, which needs the
/// graph without the chain): `on_chain` are its stretches, `inside` whether a node inside it is a lot entry.
fn refusal(
    on_chain: &[&Stretch],
    inside: bool,
    length: f64,
    way: &Way,
    reach: f64,
) -> Option<&'static str> {
    let best_rank = on_chain
        .iter()
        .map(|s| family_rank(s.family))
        .min()
        .unwrap_or(0);
    if on_chain.iter().any(|s| s.bridge || s.roundabout || s.held) {
        Some("fixed_roads")
    } else if inside {
        Some("lot_entry")
    } else if way.lowest_family > best_rank {
        Some("higher_road")
    } else if length < way.length * TWIN_LENGTH_RATIO
        && reach.total_cmp(&BYPASS_TWIN_REACH_M).is_gt()
    {
        Some("twin_way")
    } else {
        None
    }
}

/// What one pass over the chains did.
struct Pass {
    graph: RoadGraph,
    dropped: Vec<DroppedBypass>,
}

/// One pass: every candidate, longest first, is judged against the graph as it is after the drops before it.
fn pass(
    graph: &RoadGraph,
    protected: &BTreeSet<i64>,
    kept: &mut BTreeMap<Vec<String>, KeptBypass>,
) -> Pass {
    let mut all = candidates(graph);
    all.retain(|c| c.length.is_finite() && c.length > 0.0 && c.length <= BYPASS_MAX_M);
    all.sort_by(|a, b| {
        b.length
            .total_cmp(&a.length)
            .then_with(|| a.ids.first().cmp(&b.ids.first()))
    });
    let mut working = graph.clone();
    let mut dropped: Vec<DroppedBypass> = Vec::new();
    // The chains of the working graph, found when a candidate needs them and again after every drop.
    let mut chains: Option<Vec<Chain>> = None;
    for c in &all {
        let index_of: BTreeMap<&str, usize> = working
            .stretches
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.as_str(), i))
            .collect();
        let used: Option<BTreeSet<usize>> = c
            .ids
            .iter()
            .map(|id| index_of.get(id.as_str()).copied())
            .collect();
        let Some(used) = used else { continue };
        let degree = degrees(&working);
        let (Some(&a), Some(&b)) = (c.nodes.first(), c.nodes.last()) else {
            continue;
        };
        let inner = c
            .nodes
            .get(1..c.nodes.len().saturating_sub(1))
            .unwrap_or(&[]);
        let intact = degree.get(&a).copied().unwrap_or(0) >= 3
            && degree.get(&b).copied().unwrap_or(0) >= 3
            && inner.iter().all(|n| degree.get(n).copied() == Some(2));
        if !intact {
            continue;
        }
        let chains_now = chains.get_or_insert_with(|| chains_with(&working, &rings(&working)));
        let Some(way) = way_between(&working, chains_now, a, b, &used) else {
            continue;
        };
        if !way.length.is_finite() || way.length.total_cmp(&c.length).is_gt() {
            continue;
        }
        let Some(reach) = reach_of(&c.points, &way.points) else {
            continue;
        };
        if reach.total_cmp(&BYPASS_REACH_M).is_gt() {
            continue;
        }
        let at = middle(&c.points);
        let on_chain: Vec<&Stretch> = used
            .iter()
            .filter_map(|&i| working.stretches.get(i))
            .collect();
        let inside = inner.iter().any(|n| protected.contains(n));
        let reason = refusal(&on_chain, inside, c.length, &way, reach);
        let mut sorted = c.ids.clone();
        sorted.sort();
        let after = rebuilt(
            working
                .stretches
                .iter()
                .enumerate()
                .filter(|(i, _)| !used.contains(i))
                .map(|(_, s)| s.clone())
                .collect(),
        );
        let reason =
            reason.or_else(|| (components(&after) > components(&working)).then_some("would_split"));
        if let Some(reason) = reason {
            kept.entry(sorted.clone()).or_insert(KeptBypass {
                stretches: sorted,
                road: way.first_id,
                reason,
                at,
            });
            continue;
        }
        dropped.push(DroppedBypass {
            dropped: sorted,
            road: way.first_id,
            length_m: c.length,
            way_m: way.length,
            reach_m: reach,
            at,
        });
        working = after;
        chains = None;
    }
    Pass {
        graph: working,
        dropped,
    }
}

/// Drops the bypasses of the graph: chains of at most [`BYPASS_MAX_M`] from a road back to the same road that lie
/// within [`BYPASS_REACH_M`] of the way that stays, which is not longer than they are. The better road is never the
/// one dropped, a chain shorter than [`TWIN_LENGTH_RATIO`] times that way is dropped only within
/// [`BYPASS_TWIN_REACH_M`] of it (`twin_way` otherwise), and bridges, roundabouts, held roads and the lot entries in `protected` (see
/// `LotStep::entries`) keep their loop. Returns the graph, what was dropped and the loops that were left, both
/// sorted by their stretch ids.
#[must_use]
pub fn drop_bypasses(
    graph: &RoadGraph,
    protected: &BTreeSet<i64>,
) -> (RoadGraph, Vec<DroppedBypass>, Vec<KeptBypass>) {
    let mut working = graph.clone();
    let mut dropped: Vec<DroppedBypass> = Vec::new();
    let mut kept: BTreeMap<Vec<String>, KeptBypass> = BTreeMap::new();
    for _ in 0..BYPASS_ROUNDS {
        let done = pass(&working, protected, &mut kept);
        let any = !done.dropped.is_empty();
        working = done.graph;
        dropped.extend(done.dropped);
        if !any {
            break;
        }
    }
    dropped.sort_by(|a, b| a.dropped.cmp(&b.dropped));
    // A loop that was kept in an early pass and dropped later is no longer a kept one.
    let gone: BTreeSet<&String> = dropped.iter().flat_map(|d| &d.dropped).collect();
    let kept = kept
        .into_values()
        .filter(|k| k.stretches.iter().all(|id| !gone.contains(id)))
        .collect();
    (working, dropped, kept)
}
