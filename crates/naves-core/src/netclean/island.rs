// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Step 2 of the road simplification: a traffic island, a small face of the road graph with no free ground, is
//! collapsed onto the through road that runs along it (see
//! `docs/superpowers/specs/2026-12-08-road-simplification-design.md`, "Step 2: islands").
//!
//! The roads around the island that are not the spine go; every node on them that still has a road leading away (a
//! gate) moves onto the spine, and the roads leading away are straightened to the new place. Every step works on
//! the graph by stretch id, so what an island leaves untouched stays as it was.

use std::collections::{BTreeMap, BTreeSet};

use super::face::{Face, faces, free_radius};
use super::sidepath::{segment_distance, tangent_at};
use super::{
    JUNCTION_MERGE_M, SPECK_M, components, crosses_more_with, degrees, moved_stretch_with, rebuilt,
    without_specks,
};
use crate::catalog::{Family, RoadLook};
use crate::roadnet::{
    Chain, Ring, RoadGraph, Stretch, angle_between, arm_heading, chain_rank, chains_with,
    overlay_rank, polyline_length, rings, slice_points, stretch_rank,
};
use crate::roadplace::JUNCTION_SPACING_M;

/// A face with less free ground than this is an island (metres).
pub const ISLAND_FREE_M: f64 = 0.0;

/// A face with a longer boundary is not tested (metres; the limit only keeps the test cheap).
pub const ISLAND_MAX_PERIMETER_M: f64 = 400.0;

/// The two sides of a lens leave their end nodes within this angle of each other (degrees).
pub const TWIN_END_ANGLE_DEG: f64 = 8.0;

/// The furthest a gate moves (metres).
pub const ISLAND_MOVE_MAX_M: f64 = 20.0;

/// How often the faces are traced and collapsed again.
pub const ISLAND_ROUNDS: usize = 3;

/// Two paths around an island are twins if their lengths are within this ratio.
pub const TWIN_LENGTH_RATIO: f64 = 1.25;

type Point = (f64, f64);

/// A node that was moved by a collapse.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedNode {
    /// The node as it was.
    pub node: i64,
    /// The node it is now (the same id where it kept its id).
    pub onto: i64,
    /// The distance it moved, in metres.
    pub by_m: f64,
}

/// An island that was collapsed.
#[derive(Debug, Clone, PartialEq)]
pub struct CollapsedIsland {
    /// The ids of the stretches that went, sorted.
    pub dropped: Vec<String>,
    /// The ids of the stretches that stay as the spine (before a cut), sorted.
    pub spine: Vec<String>,
    /// The nodes that moved, sorted by node.
    pub moved: Vec<MovedNode>,
    /// Whether the spine is the middle line of two twin paths.
    pub midline: bool,
    /// The area of the island in square metres.
    pub area_m2: f64,
    /// The largest number of arms of a node the collapse made or moved.
    pub arms: usize,
    /// The middle of the island.
    pub at: Point,
}

/// An island that was left as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptIsland {
    /// The ids of the stretches around it, sorted.
    pub stretches: Vec<String>,
    /// Why: `fixed_roads`, `too_far`, `spur_inside`, `would_cross`, `deck_end`, `would_split`, `rounds`, or
    /// `no_spine` (the whole boundary is one road, so there is nothing to drop and no spine to choose).
    pub reason: &'static str,
    /// The middle of the island.
    pub at: Point,
}

/// What a collapse of one island does, keyed by stretch id so that it applies to any graph that has them.
struct Plan {
    /// Boundary stretches that go.
    dropped: BTreeSet<String>,
    /// The spine stretches.
    spine: BTreeSet<String>,
    /// Where a spine stretch is cut: along its line and the gate node that ends the pieces there.
    cuts: BTreeMap<String, Vec<Cut>>,
    /// Gate node to the node it becomes and the place of that node.
    moved: BTreeMap<i64, (i64, Point)>,
    /// How far each gate moves.
    by: BTreeMap<i64, f64>,
    /// The roads leading away from the gates.
    leading: BTreeSet<String>,
    /// New stretches the collapse makes (the middle line of twins); they are the spine.
    added: Vec<Stretch>,
}

/// One cut of a spine stretch.
#[derive(Clone)]
struct Cut {
    along: f64,
    at: Point,
    node: i64,
}

/// One maximal run of the boundary inside one chain.
struct Run {
    stretches: Vec<usize>,
    chain: usize,
    goes_on: bool,
}

/// The distance of two points.
fn dist(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Whether `value` is a number not above `limit`.
fn within(value: f64, limit: f64) -> bool {
    value.is_finite() && value <= limit
}

/// The place of every node.
fn places(graph: &RoadGraph) -> BTreeMap<i64, Point> {
    graph.crossings.iter().map(|c| (c.node, c.point)).collect()
}

/// The chain each stretch is in.
fn chain_index(chains: &[Chain]) -> BTreeMap<usize, usize> {
    let mut of = BTreeMap::new();
    for (k, chain) in chains.iter().enumerate() {
        for link in &chain.links {
            of.insert(link.stretch, k);
        }
    }
    of
}

/// The maximal runs of the boundary that lie in one chain, in walking order.
fn runs_of(
    graph: &RoadGraph,
    boundary: &[(usize, bool)],
    chain_of: &BTreeMap<usize, usize>,
    chains: &[Chain],
) -> Vec<Run> {
    let key = |s: usize| chain_of.get(&s).copied().unwrap_or(usize::MAX - s);
    let n = boundary.len();
    let keys: Vec<usize> = boundary.iter().map(|&(s, _)| key(s)).collect();
    // start at a stretch whose predecessor is in another chain, so that no run wraps around
    let start = (0..n)
        .find(|&k| keys.get((k + n - 1) % n.max(1)) != keys.get(k))
        .unwrap_or(0);
    let mut runs: Vec<Run> = Vec::new();
    for offset in 0..n {
        let Some(&(stretch, _)) = boundary.get((start + offset) % n.max(1)) else {
            continue;
        };
        let chain = key(stretch);
        match runs.last_mut() {
            Some(run) if run.chain == chain => run.stretches.push(stretch),
            _ => runs.push(Run {
                stretches: vec![stretch],
                chain,
                goes_on: false,
            }),
        }
    }
    for run in &mut runs {
        run.goes_on = continues(run, chains, graph);
    }
    runs
}

/// Whether the road goes on beyond the run at both its ends (a closed run does not).
fn continues(run: &Run, chains: &[Chain], graph: &RoadGraph) -> bool {
    let Some(chain) = chains.get(run.chain) else {
        return false;
    };
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    for s in run.stretches.iter().filter_map(|&i| graph.stretches.get(i)) {
        for node in [s.start, s.end] {
            *counts.entry(node).or_default() += 1;
        }
    }
    let ends: Vec<i64> = counts
        .into_iter()
        .filter(|&(_, count)| count == 1)
        .map(|(node, _)| node)
        .collect();
    !ends.is_empty()
        && ends.iter().all(|&node| {
            chain
                .links
                .iter()
                .filter(|l| !run.stretches.contains(&l.stretch))
                .filter_map(|l| graph.stretches.get(l.stretch))
                .any(|s| s.start == node || s.end == node)
        })
}

/// The ray from `from` along the unit vector `along`, against a polyline: the nearest forward hit as
/// (distance along the polyline, point, distance from `from`).
fn ray_hit(points: &[Point], from: Point, along: Point) -> Option<(f64, Point, f64)> {
    let mut run = 0.0;
    let mut best: Option<(f64, Point, f64)> = None;
    for pair in points.windows(2) {
        let [first, second] = pair else { continue };
        let edge = (second.0 - first.0, second.1 - first.1);
        let len = edge.0.hypot(edge.1);
        let denom = along.0 * edge.1 - along.1 * edge.0;
        if denom.abs() > 1e-12 {
            let gap = (first.0 - from.0, first.1 - from.1);
            let reach = (gap.0 * edge.1 - gap.1 * edge.0) / denom;
            let frac = (gap.0 * along.1 - gap.1 * along.0) / denom;
            if reach > 1e-9
                && (0.0..=1.0).contains(&frac)
                && best.is_none_or(|(_, _, far)| reach < far)
            {
                best = Some((
                    run + frac * len,
                    (first.0 + frac * edge.0, first.1 + frac * edge.1),
                    reach,
                ));
            }
        }
        run += len;
    }
    best
}

/// The nearest point of a polyline to `from`: (distance along, point, distance from `from`).
pub(super) fn nearest(points: &[Point], from: Point) -> Option<(f64, Point, f64)> {
    let mut run = 0.0;
    let mut best: Option<(f64, Point, f64)> = None;
    for pair in points.windows(2) {
        let [first, second] = pair else { continue };
        let edge = (second.0 - first.0, second.1 - first.1);
        let len = edge.0.hypot(edge.1);
        let frac = if len > 0.0 {
            (((from.0 - first.0) * edge.0 + (from.1 - first.1) * edge.1) / (len * len))
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let gap = segment_distance(from, *first, *second);
        if best.is_none_or(|(_, _, far)| gap < far) {
            best = Some((
                run + frac * len,
                (first.0 + frac * edge.0, first.1 + frac * edge.1),
                gap,
            ));
        }
        run += len;
    }
    best
}

/// The nodes that are the end of a bridge or a tunnel.
fn deck_nodes(graph: &RoadGraph) -> BTreeSet<i64> {
    graph
        .stretches
        .iter()
        .filter(|s| s.bridge || s.tunnel)
        .flat_map(|s| [s.start, s.end])
        .collect()
}

/// What decides the plan of one island: the graph and what is derived from it once.
struct Ctx<'a> {
    graph: &'a RoadGraph,
    chains: Vec<Chain>,
    chain_of: BTreeMap<usize, usize>,
    rings: Vec<Ring>,
    at: BTreeMap<i64, Point>,
    decks: BTreeSet<i64>,
    /// The number of stretch ends at each node when nothing is dropped.
    degree: BTreeMap<i64, usize>,
}

impl Ctx<'_> {
    /// Whether the face is the inside of a roundabout.
    fn is_ring(&self, face: &Face) -> bool {
        let boundary: BTreeSet<usize> = face.boundary.iter().map(|b| b.0).collect();
        self.rings
            .iter()
            .any(|r| r.stretches.iter().copied().collect::<BTreeSet<_>>() == boundary)
    }

    /// The stretch at an index (the indices come from this graph).
    fn stretch(&self, index: usize) -> Option<&Stretch> {
        self.graph.stretches.get(index)
    }

    /// The runs of the boundary, best spine first.
    fn candidates(&self, face: &Face) -> Vec<Run> {
        let mut runs = runs_of(self.graph, &face.boundary, &self.chain_of, &self.chains);
        let key = |run: &Run| {
            // the road's rank, not that of its part here: a tertiary road may be small beside the island only
            let rank = self
                .chains
                .get(run.chain)
                .map_or(u8::MAX, |c| chain_rank(self.graph, c));
            let bad = run
                .stretches
                .iter()
                .filter_map(|&i| self.stretch(i))
                .any(|s| s.link || s.oneway != crate::features::Oneway::No);
            let lowest = run
                .stretches
                .iter()
                .filter_map(|&i| self.stretch(i))
                .map(|s| s.id.as_str())
                .min()
                .unwrap_or_default()
                .to_string();
            (rank, bad, lowest)
        };
        runs.sort_by(|a, b| {
            b.goes_on
                .cmp(&a.goes_on)
                .then_with(|| key(a).0.cmp(&key(b).0))
                .then_with(|| key(a).1.cmp(&key(b).1))
                .then_with(
                    || match (self.chains.get(a.chain), self.chains.get(b.chain)) {
                        (Some(ca), Some(cb)) => overlay_rank(ca, cb, self.graph),
                        _ => std::cmp::Ordering::Equal,
                    },
                )
                .then_with(|| key(a).2.cmp(&key(b).2))
        });
        runs
    }

    /// The boundary steps `from..to` (positions wrap around the boundary).
    fn steps(face: &Face, from: usize, to: usize) -> Vec<(usize, bool)> {
        let n = face.boundary.len().max(1);
        (from..to)
            .filter_map(|k| face.boundary.get(k % n).copied())
            .collect()
    }

    /// The points of a path in walking order.
    fn walked_points(&self, path: &[(usize, bool)]) -> Vec<Point> {
        let mut points: Vec<Point> = Vec::new();
        for &(i, forward) in path {
            let Some(s) = self.stretch(i) else { continue };
            let line: Vec<Point> = if forward {
                s.points.clone()
            } else {
                s.points.iter().rev().copied().collect()
            };
            points.extend(line.into_iter().skip(usize::from(!points.is_empty())));
        }
        points
    }

    /// Whether the through road of a path leaves it at a node in the middle of the path (a chain link outside the
    /// path touches the node). At the two ends the paths share the through roads that arrive there.
    fn leaves_inside(&self, path: &[(usize, bool)]) -> bool {
        let inner: BTreeSet<i64> = path
            .iter()
            .skip(1)
            .filter_map(|&(i, forward)| {
                self.stretch(i)
                    .map(|s| if forward { s.start } else { s.end })
            })
            .collect();
        path.iter()
            .filter_map(|p| self.chain_of.get(&p.0).and_then(|&k| self.chains.get(k)))
            .flat_map(|chain| chain.links.iter())
            .filter(|l| !path.iter().any(|p| p.0 == l.stretch))
            .filter_map(|l| self.stretch(l.stretch))
            .any(|s| inner.contains(&s.start) || inner.contains(&s.end))
    }

    /// Whether the two paths leave both their end nodes in nearly one direction (within
    /// [`TWIN_END_ANGLE_DEG`]). The two sides of a lens do; a flat slip triangle does not: its base goes straight
    /// on as the through road while its legs turn away, and the middle line would bend the through road.
    fn leave_together(&self, one: &[(usize, bool)], two: &[(usize, bool)]) -> bool {
        // (stretch, whether the path's end at the node is the stretch's start), first and last step of a path
        let ends = |path: &[(usize, bool)]| -> Option<[(usize, bool); 2]> {
            let (&(i0, f0), &(i1, f1)) = (path.first()?, path.last()?);
            Some([(i0, f0), (i1, !f1)])
        };
        let (Some(a), Some(b)) = (ends(one), ends(two)) else {
            return false;
        };
        // the second path runs from the first one's end node back to its start node
        a.iter().zip(b.iter().rev()).all(|(&(ia, sa), &(ib, sb))| {
            let (Some(x), Some(y)) = (self.stretch(ia), self.stretch(ib)) else {
                return false;
            };
            let node = if sa { x.start } else { x.end };
            let Some(&place) = self.at.get(&node) else {
                return false;
            };
            angle_between(arm_heading(x, sa, place), arm_heading(y, sb, place))
                <= TWIN_END_ANGLE_DEG.to_radians()
        })
    }

    /// The middle line of the boundary if it is two twin paths between the same two nodes: of one family, lengths
    /// within [`TWIN_LENGTH_RATIO`], neither is crossed by a through road in the middle where the other is not, and they leave both end nodes together
    /// (see [`Ctx::leave_together`]).
    /// (At the two ends the paths share the roads that arrive there, so the ends cannot tell them apart.)
    fn twins(&self, face: &Face, taken: &BTreeSet<String>) -> Option<Stretch> {
        let n = face.boundary.len();
        let all: Vec<&Stretch> = face
            .boundary
            .iter()
            .map(|b| self.stretch(b.0))
            .collect::<Option<_>>()?;
        // the node each step starts at, in walking order
        let nodes: Vec<i64> = face
            .boundary
            .iter()
            .zip(&all)
            .map(|(&(_, forward), s)| if forward { s.start } else { s.end })
            .collect();
        let first = all.first()?;
        if n < 2
            || nodes.iter().collect::<BTreeSet<_>>().len() != n
            || all.iter().any(|s| {
                s.family != first.family
                    || s.small_street != first.small_street
                    || s.held
                    || s.roundabout
                    || s.bridge
                    || s.tunnel
            })
        {
            return None;
        }
        // (ratio of the lengths, first split, second split)
        let mut best: Option<(f64, usize, usize)> = None;
        for i in 0..n {
            for j in (i + 1)..n {
                let (one, two) = (Self::steps(face, i, j), Self::steps(face, j, i + n));
                let (l1, l2) = (self.length_of(&one), self.length_of(&two));
                let (lo, hi) = (l1.min(l2), l1.max(l2));
                if !(lo > 0.0 && hi <= lo * TWIN_LENGTH_RATIO) {
                    continue;
                }
                let ends = [nodes.get(i).copied()?, nodes.get(j).copied()?];
                if ends
                    .iter()
                    .any(|node| self.degree.get(node).copied().unwrap_or(0) <= 2)
                    || self.leaves_inside(&one) != self.leaves_inside(&two)
                    || !self.leave_together(&one, &two)
                {
                    continue;
                }
                if best.is_none_or(|(r, ..)| hi / lo < r) {
                    best = Some((hi / lo, i, j));
                }
            }
        }
        let (_, i, j) = best?;
        self.middle_line(face, i, j, taken)
    }

    /// The length of a path in metres.
    fn length_of(&self, path: &[(usize, bool)]) -> f64 {
        path.iter()
            .filter_map(|p| self.stretch(p.0))
            .map(|s| polyline_length(&s.points))
            .sum()
    }

    /// The stretch in the middle of the two paths `i..j` and `j..i+n` of the boundary.
    fn middle_line(
        &self,
        face: &Face,
        i: usize,
        j: usize,
        taken: &BTreeSet<String>,
    ) -> Option<Stretch> {
        let n = face.boundary.len();
        let (one, two) = (Self::steps(face, i, j), Self::steps(face, j, i + n));
        let (line1, mut line2) = (self.walked_points(&one), self.walked_points(&two));
        line2.reverse();
        let stretches: Vec<&Stretch> = one
            .iter()
            .chain(&two)
            .filter_map(|p| self.stretch(p.0))
            .collect();
        let lowest = stretches.iter().min_by(|a, b| a.id.cmp(&b.id))?;
        let (&(i0, f0), &(i1, f1)) = (one.first()?, one.last()?);
        let start = self.stretch(i0).map(|s| if f0 { s.start } else { s.end })?;
        let end = self.stretch(i1).map(|s| if f1 { s.end } else { s.start })?;
        // every metre along the first path: the midpoint to the nearest point of the second
        let length = polyline_length(&line1);
        let mut samples: Vec<Point> = Vec::new();
        let mut along = 0.0;
        while along < length {
            samples.push(slice_points(&line1, 0.0, along).last().copied()?);
            along += 1.0;
        }
        samples.push(*line1.last()?);
        let middle: Vec<Point> = samples
            .into_iter()
            .map(|p| {
                nearest(&line2, p).map_or(p, |(_, q, _)| {
                    (f64::midpoint(p.0, q.0), f64::midpoint(p.1, q.1))
                })
            })
            .collect();
        // the colour can change along the twins: the line takes the one of most of them
        let metres = |grey: bool| -> f64 {
            stretches
                .iter()
                .filter(|s| (s.look == RoadLook::Grey) == grey)
                .map(|s| polyline_length(&s.points))
                .sum()
        };
        let look = if metres(true) > metres(false) {
            RoadLook::Grey
        } else {
            RoadLook::Own
        };
        let mut line = Stretch {
            id: Self::middle_id(&lowest.id, taken),
            look,
            oneway: crate::features::Oneway::No,
            points: without_specks(&middle).0,
            start,
            end,
            paved_m: stretches.iter().map(|s| s.paved_m).sum::<f64>() / 2.0,
            unpaved_m: stretches.iter().map(|s| s.unpaved_m).sum::<f64>() / 2.0,
            ways: crate::roadnet::union_ways(stretches.iter().copied()),
            ..(*lowest).clone()
        };
        if line.start > line.end {
            line.turn_around();
        }
        Some(line)
    }

    /// `<way id>/island<n>` for the lowest stretch id of the twins, the first n not in `taken` (the ids of the
    /// graph as the earlier collapses of the round left it).
    fn middle_id(lowest: &str, taken: &BTreeSet<String>) -> String {
        let way = lowest.split(':').next().unwrap_or(lowest);
        (1_usize..=taken.len() + 1)
            .map(|n| format!("{way}/island{n}"))
            .find(|id| !taken.contains(id))
            .unwrap_or_else(|| format!("{way}/island"))
    }

    /// The plan to collapse the island, `Ok(None)` if there is nothing to drop, `Err` with the reason to keep it.
    fn plan(&self, face: &Face, taken: &BTreeSet<String>) -> Result<Option<Plan>, &'static str> {
        if !face.spurs.is_empty() {
            return Err("spur_inside");
        }
        let made = self.twins(face, taken);
        let (going, spine): (BTreeSet<usize>, Vec<&Stretch>) = if let Some(line) = &made {
            (face.boundary.iter().map(|b| b.0).collect(), vec![line])
        } else {
            let runs = self.candidates(face);
            let Some(spine_run) = runs.first() else {
                return Ok(None);
            };
            let spine_at: BTreeSet<usize> = spine_run.stretches.iter().copied().collect();
            let going: BTreeSet<usize> = face
                .boundary
                .iter()
                .map(|b| b.0)
                .filter(|i| !spine_at.contains(i))
                .collect();
            (
                going,
                spine_at.iter().filter_map(|&i| self.stretch(i)).collect(),
            )
        };
        if going.is_empty() {
            return Ok(None);
        }
        if going
            .iter()
            .filter_map(|&i| self.stretch(i))
            .any(|s| s.held || s.roundabout)
        {
            return Err("fixed_roads");
        }
        let spine_nodes: BTreeSet<i64> = spine.iter().flat_map(|s| [s.start, s.end]).collect();
        let gates: BTreeSet<i64> = going
            .iter()
            .filter_map(|&i| self.stretch(i))
            .flat_map(|s| [s.start, s.end])
            .filter(|n| !spine_nodes.contains(n))
            .collect();
        let going_ids: BTreeSet<String> = going
            .iter()
            .filter_map(|&i| self.stretch(i))
            .map(|s| s.id.clone())
            .collect();
        let spine_names: BTreeSet<String> = spine.iter().map(|s| s.id.clone()).collect();
        let mut plan = Plan {
            dropped: going_ids,
            spine: spine_names,
            cuts: BTreeMap::new(),
            moved: BTreeMap::new(),
            by: BTreeMap::new(),
            leading: BTreeSet::new(),
            added: made.iter().cloned().collect(),
        };
        // arms that stay at a node once the dropped stretches go
        let mut arms = self.degree.clone();
        for s in going.iter().filter_map(|&i| self.stretch(i)) {
            for node in [s.start, s.end] {
                if let Some(d) = arms.get_mut(&node) {
                    *d = d.saturating_sub(1);
                }
            }
        }
        for &gate in &gates {
            self.place_gate(&mut plan, &spine, &arms, gate)?;
        }
        Ok(Some(plan))
    }

    /// Decides where the gate goes and records it in the plan.
    fn place_gate(
        &self,
        plan: &mut Plan,
        spine: &[&Stretch],
        arms: &BTreeMap<i64, usize>,
        gate: i64,
    ) -> Result<(), &'static str> {
        let leading: Vec<&Stretch> = self
            .graph
            .stretches
            .iter()
            .filter(|s| (s.start == gate || s.end == gate) && !plan.dropped.contains(&s.id))
            .collect();
        if leading.is_empty() {
            return Ok(());
        }
        if leading.iter().any(|s| s.bridge || s.tunnel) {
            return Err("deck_end");
        }
        if leading.iter().any(|s| s.held || s.roundabout) {
            return Err("fixed_roads");
        }
        // a node with a negative id is a cut at the edge of the map: it is never moved or made a cut node
        if gate < 0 {
            return Err("fixed_roads");
        }
        let here = *self.at.get(&gate).ok_or("too_far")?;
        let highest = leading
            .iter()
            .min_by(|a, b| {
                stretch_rank(a)
                    .cmp(&stretch_rank(b))
                    .then_with(|| a.id.cmp(&b.id))
            })
            .ok_or("too_far")?;
        let toward: Vec<Point> = if highest.end == gate {
            highest.points.clone()
        } else {
            highest.points.iter().rev().copied().collect()
        };
        let heading = tangent_at(&toward, polyline_length(&toward));
        // (spine stretch, along it, the point, the distance from the gate)
        let mut hit: Option<(&Stretch, f64, Point, f64)> = None;
        if let Some(d) = heading {
            for s in spine {
                if let Some((along, p, t)) = ray_hit(&s.points, here, d)
                    && within(t, ISLAND_MOVE_MAX_M)
                    && hit.is_none_or(|h| t < h.3)
                {
                    hit = Some((s, along, p, t));
                }
            }
        }
        if hit.is_none() {
            for s in spine {
                if let Some((along, p, d)) = nearest(&s.points, here)
                    && within(d, ISLAND_MOVE_MAX_M)
                    && hit.is_none_or(|h| d < h.3)
                {
                    hit = Some((s, along, p, d));
                }
            }
        }
        let (stretch, along, point, _) = hit.ok_or("too_far")?;
        plan.leading.extend(leading.iter().map(|s| s.id.clone()));
        // a fixed spine stretch (a roundabout, a held road) keeps its points and its id: the gate becomes its node
        // nearest to the hit, however many arms it has
        let fixed = stretch.roundabout || stretch.held;
        // a node of the spine that still is a junction, near the hit
        let snap = spine
            .iter()
            .filter(|s| !fixed || s.roundabout || s.held)
            .flat_map(|s| [s.start, s.end])
            // a gate never becomes the end of a bridge or a tunnel
            .filter(|n| !self.decks.contains(n))
            .filter_map(|n| self.at.get(&n).map(|&p| (n, p)))
            .filter(|&(n, p)| {
                let d = dist(p, point);
                fixed
                    || (arms.get(&n).copied().unwrap_or(0) >= 3 && d < JUNCTION_SPACING_M)
                    || d <= SPECK_M
            })
            .filter(|&(_, p)| within(dist(here, p), ISLAND_MOVE_MAX_M))
            .min_by(|a, b| {
                dist(a.1, point)
                    .total_cmp(&dist(b.1, point))
                    .then(a.0.cmp(&b.0))
            });
        let (onto, at, by) = if let Some((node, p)) = snap {
            (node, p, dist(here, p))
        } else if fixed {
            return Err("fixed_roads");
        } else {
            let (along, at) = self.cut_place(stretch, along, point)?;
            let by = dist(here, at);
            if !within(by, ISLAND_MOVE_MAX_M) {
                return Err("too_far");
            }
            let cuts = plan.cuts.entry(stretch.id.clone()).or_default();
            // a gate that lands on the cut of another becomes that node
            if let Some(c) = cuts.iter().find(|c| (c.along - along).abs() <= SPECK_M) {
                (c.node, c.at, dist(here, c.at))
            } else {
                cuts.push(Cut {
                    along,
                    at,
                    node: gate,
                });
                (gate, at, by)
            }
        };
        plan.moved.insert(gate, (onto, at));
        plan.by.insert(gate, by);
        Ok(())
    }

    /// Where a new node on the spine stretch goes: `APPROACH_M` away from a bridge or tunnel end of the stretch.
    fn cut_place(
        &self,
        stretch: &Stretch,
        along: f64,
        point: Point,
    ) -> Result<(f64, Point), &'static str> {
        let length = polyline_length(&stretch.points);
        let (mut lo, mut hi) = (0.0, length);
        let mut clamped = false;
        if self.decks.contains(&stretch.start) {
            lo = super::APPROACH_M;
            clamped = true;
        }
        if self.decks.contains(&stretch.end) {
            hi = length - super::APPROACH_M;
            clamped = true;
        }
        if lo > hi {
            return Err("deck_end");
        }
        let along = along.clamp(lo, hi);
        if !clamped {
            return Ok((along, point));
        }
        let at = slice_points(&stretch.points, 0.0, along)
            .last()
            .copied()
            .unwrap_or(point);
        Ok((along, at))
    }
}

/// The pieces a spine stretch is cut into, named `<id>/island<n>`, each ending at the gate and place of its cut.
fn pieces(s: &Stretch, cuts: &[Cut]) -> Vec<Stretch> {
    let mut cuts = cuts.to_vec();
    cuts.sort_by(|a, b| a.along.total_cmp(&b.along).then(a.node.cmp(&b.node)));
    let length = polyline_length(&s.points);
    let mut bounds = vec![0.0];
    bounds.extend(cuts.iter().map(|c| c.along));
    bounds.push(length);
    let mut nodes = vec![s.start];
    nodes.extend(cuts.iter().map(|c| c.node));
    nodes.push(s.end);
    let mut out = Vec::new();
    for (k, pair) in bounds.windows(2).enumerate() {
        let (Some(&from), Some(&to)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let (Some(&start), Some(&end)) = (nodes.get(k), nodes.get(k + 1)) else {
            continue;
        };
        let mut piece = s.clone();
        piece.id = format!("{}/island{}", s.id, k + 1);
        let mut points = slice_points(&s.points, from, to);
        if let (Some(c), Some(first)) = (
            k.checked_sub(1).and_then(|j| cuts.get(j)),
            points.first_mut(),
        ) {
            *first = c.at;
        }
        if let (Some(c), Some(last)) = (cuts.get(k), points.last_mut()) {
            *last = c.at;
        }
        piece.points = points;
        piece.start = start;
        piece.end = end;
        let share = if length > 0.0 {
            polyline_length(&piece.points) / length
        } else {
            0.0
        };
        piece.paved_m = s.paved_m * share;
        piece.unpaved_m = s.unpaved_m * share;
        if piece.start > piece.end {
            piece.turn_around();
        }
        out.push(piece);
    }
    out
}

/// The graph without the dropped stretches and with the spine cut, the roads leading away not yet moved.
fn cut_graph(graph: &RoadGraph, plan: &Plan) -> RoadGraph {
    let mut out: Vec<Stretch> = Vec::new();
    for s in &graph.stretches {
        if plan.dropped.contains(&s.id) {
            continue;
        }
        match plan.cuts.get(&s.id) {
            Some(cuts) => out.extend(pieces(s, cuts)),
            None => out.push(s.clone()),
        }
    }
    for s in &plan.added {
        match plan.cuts.get(&s.id) {
            Some(cuts) => out.extend(pieces(s, cuts)),
            None => out.push(s.clone()),
        }
    }
    rebuilt(out)
}

/// The over-distance of each gate: twice the way it moved, at least [`JUNCTION_MERGE_M`].
fn over_of(plan: &Plan) -> impl Fn(i64) -> f64 + '_ {
    move |node| {
        plan.by
            .get(&node)
            .map_or(JUNCTION_MERGE_M, |&by| JUNCTION_MERGE_M.max(2.0 * by))
    }
}

/// The graph with the roads leading away moved to the places of the gates.
fn move_gates(graph: &RoadGraph, plan: &Plan) -> RoadGraph {
    let over = over_of(plan);
    rebuilt(
        graph
            .stretches
            .iter()
            .map(|s| {
                if plan.leading.contains(&s.id) {
                    moved_stretch_with(s, &plan.moved, &over)
                } else {
                    s.clone()
                }
            })
            .collect(),
    )
}

/// The islands of the graph, smallest free radius first (ties: the lowest stretch id on the boundary).
fn islands_of(ctx: &Ctx, widths: &dyn Fn(Family) -> f64) -> Vec<Face> {
    let graph = ctx.graph;
    let mut islands: Vec<(f64, Face)> = faces(graph)
        .into_iter()
        .filter(|f| f.perimeter_m <= ISLAND_MAX_PERIMETER_M && !ctx.is_ring(f))
        .map(|f| (free_radius(graph, &f, widths), f))
        .filter(|(free, _)| *free < ISLAND_FREE_M)
        .collect();
    let lowest = |f: &Face| {
        f.boundary
            .iter()
            .filter_map(|b| graph.stretches.get(b.0))
            .map(|s| s.id.clone())
            .min()
            .unwrap_or_default()
    };
    islands.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| lowest(&a.1).cmp(&lowest(&b.1)))
    });
    islands.into_iter().map(|(_, face)| face).collect()
}

/// The graph with the plan applied, or the reason it cannot be.
///
/// A road that led away from a moved gate and now runs from one spine node to another along the spine (all of its
/// points within half the two widths of the spine line) would be a second road on top of the spine: it goes too, and
/// its id is returned.
fn apply(
    working: &RoadGraph,
    plan: &Plan,
    widths: &dyn Fn(Family) -> f64,
) -> Result<(RoadGraph, Vec<String>), &'static str> {
    let cut = cut_graph(working, plan);
    let over = over_of(plan);
    if crosses_more_with(&cut, &plan.moved, &over, &|s| plan.leading.contains(&s.id)) {
        return Err("would_cross");
    }
    let after = move_gates(&cut, plan);
    let (after, twins) = drop_doubles(&after, plan, widths);
    if components(&after) > components(working) {
        return Err("would_split");
    }
    Ok((after, twins))
}

/// The points of a polyline every metre along it, and its last point.
pub(super) fn every_metre(points: &[Point]) -> Vec<Point> {
    let length = polyline_length(points);
    let mut out: Vec<Point> = Vec::new();
    let mut along = 0.0;
    while along < length {
        out.extend(slice_points(points, 0.0, along).last().copied());
        along += 1.0;
    }
    out.extend(points.last().copied());
    out
}

/// The graph without the roads that lead away from the gates and now lie on the spine, and their ids.
fn drop_doubles(
    after: &RoadGraph,
    plan: &Plan,
    widths: &dyn Fn(Family) -> f64,
) -> (RoadGraph, Vec<String>) {
    let on_spine = |s: &Stretch| {
        let is = |id: &str| {
            plan.spine.contains(id)
                || plan.added.iter().any(|a| a.id == id)
                || id
                    .rsplit_once("/island")
                    .is_some_and(|(whole, _)| plan.spine.contains(whole))
        };
        is(&s.id)
    };
    let spine: Vec<&Stretch> = after.stretches.iter().filter(|s| on_spine(s)).collect();
    let nodes: BTreeSet<i64> = spine.iter().flat_map(|s| [s.start, s.end]).collect();
    let doubles: BTreeSet<String> = after
        .stretches
        .iter()
        .filter(|s| plan.leading.contains(&s.id) && !on_spine(s))
        .filter(|s| s.start != s.end)
        .filter(|s| !(s.held || s.roundabout || s.bridge || s.tunnel))
        .filter(|s| {
            // the road it lies on: the spine, or another road between the same two nodes
            let under: Vec<&Stretch> = after
                .stretches
                .iter()
                .filter(|t| {
                    t.id != s.id
                        && !plan.leading.contains(&t.id)
                        && ((nodes.contains(&s.start)
                            && nodes.contains(&s.end)
                            && spine.iter().any(|x| x.id == t.id))
                            || (t.start.min(t.end), t.start.max(t.end))
                                == (s.start.min(s.end), s.start.max(s.end)))
                })
                .collect();
            // every metre of the road, not only its vertices: a straight road between two spine nodes must not
            // be taken for a double of a spine that bends away in between
            let samples = every_metre(&s.points);
            !samples.is_empty()
                && samples.iter().all(|&p| {
                    under
                        .iter()
                        .filter_map(|t| {
                            nearest(&t.points, p).map(|(_, _, d)| {
                                (d, f64::midpoint(widths(t.family), widths(s.family)))
                            })
                        })
                        .any(|(d, limit)| d <= limit)
                })
        })
        .map(|s| s.id.clone())
        .collect();
    if doubles.is_empty() {
        return (after.clone(), Vec::new());
    }
    let kept: Vec<Stretch> = after
        .stretches
        .iter()
        .filter(|s| !doubles.contains(&s.id))
        .cloned()
        .collect();
    (rebuilt(kept), doubles.into_iter().collect())
}

/// The report of a collapse; `arms` is filled in when the final graph is known.
fn report(plan: &Plan, area_m2: f64, at: Point) -> CollapsedIsland {
    let mut moved: Vec<MovedNode> = plan
        .moved
        .iter()
        .map(|(&node, &(onto, _))| MovedNode {
            node,
            onto,
            by_m: plan.by.get(&node).copied().unwrap_or(0.0),
        })
        .collect();
    moved.sort_by_key(|m| m.node);
    CollapsedIsland {
        dropped: plan.dropped.iter().cloned().collect(),
        spine: plan.spine.iter().cloned().collect(),
        moved,
        midline: !plan.added.is_empty(),
        area_m2,
        arms: 0,
        at,
    }
}

/// Collapses the islands of the graph: faces with a boundary of at most [`ISLAND_MAX_PERIMETER_M`], not the inside
/// of a roundabout, with a free radius below [`ISLAND_FREE_M`]. In the order of the free radius, smallest first,
/// each onto the best through road along it (the spine); an island that shares a stretch or a node with one already
/// collapsed in a round waits for the next round. At most [`ISLAND_ROUNDS`] rounds are made, the faces traced anew
/// each time; an island still waiting after the last round is kept with the reason `"rounds"`.
///
/// Returns the graph, the islands that were collapsed and those that were kept with the reason (each once, with the
/// reason of the last round that looked at it). The graph is returned unchanged if nothing was collapsed.
#[must_use]
pub fn collapse_islands(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
) -> (RoadGraph, Vec<CollapsedIsland>, Vec<KeptIsland>) {
    let mut working = graph.clone();
    let mut collapsed: Vec<CollapsedIsland> = Vec::new();
    let mut kept: Vec<KeptIsland> = Vec::new();
    for round_no in 1..=ISLAND_ROUNDS {
        let (after, done, left) = round(&working, widths, round_no == ISLAND_ROUNDS);
        kept = left;
        if done.is_empty() {
            break;
        }
        working = after;
        collapsed.extend(done);
    }
    collapsed.sort_by(|a, b| a.dropped.cmp(&b.dropped));
    (working, collapsed, kept)
}

/// One round of [`collapse_islands`]; with `last`, an island that has to wait is kept with `"rounds"`.
fn round(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    last: bool,
) -> (RoadGraph, Vec<CollapsedIsland>, Vec<KeptIsland>) {
    let rings = rings(graph);
    let chains = chains_with(graph, &rings);
    let ctx = Ctx {
        graph,
        chain_of: chain_index(&chains),
        chains,
        rings,
        at: places(graph),
        decks: deck_nodes(graph),
        degree: degrees(graph),
    };
    let islands = islands_of(&ctx, widths);
    let mut working = graph.clone();
    let mut done: Vec<(CollapsedIsland, Vec<i64>)> = Vec::new();
    let mut kept: Vec<KeptIsland> = Vec::new();
    let mut used_stretches: BTreeSet<usize> = BTreeSet::new();
    let mut used_nodes: BTreeSet<i64> = BTreeSet::new();
    for face in &islands {
        let nodes: BTreeSet<i64> = face
            .boundary
            .iter()
            .filter_map(|b| graph.stretches.get(b.0))
            .flat_map(|s| [s.start, s.end])
            .collect();
        let waits = face.boundary.iter().any(|b| used_stretches.contains(&b.0))
            || !nodes.is_disjoint(&used_nodes);
        if waits && !last {
            continue;
        }
        let mut ids: Vec<String> = face
            .boundary
            .iter()
            .filter_map(|b| graph.stretches.get(b.0))
            .map(|s| s.id.clone())
            .collect();
        ids.sort();
        let at = face.middle(graph);
        let keep = |reason| KeptIsland {
            stretches: ids.clone(),
            reason,
            at,
        };
        if waits {
            kept.push(keep("rounds"));
            continue;
        }
        let taken: BTreeSet<String> = working.stretches.iter().map(|s| s.id.clone()).collect();
        let plan = match ctx.plan(face, &taken) {
            Ok(Some(plan)) => plan,
            // nothing to drop: the whole boundary is one road, so there is no spine to choose
            Ok(None) => {
                kept.push(keep("no_spine"));
                continue;
            }
            Err(reason) => {
                kept.push(keep(reason));
                continue;
            }
        };
        let mut plan = plan;
        match apply(&working, &plan, widths) {
            Ok((after, doubles)) => {
                working = after;
                plan.dropped.extend(doubles);
            }
            Err(reason) => {
                kept.push(keep(reason));
                continue;
            }
        }
        used_stretches.extend(face.boundary.iter().map(|b| b.0));
        used_nodes.extend(nodes);
        let targets: Vec<i64> = plan.moved.values().map(|v| v.0).collect();
        done.push((report(&plan, face.area_m2, at), targets));
    }
    if done.is_empty() {
        return (graph.clone(), Vec::new(), kept);
    }
    let degree = degrees(&working);
    let mut collapsed: Vec<CollapsedIsland> = done
        .into_iter()
        .map(|(mut island, targets)| {
            island.arms = targets
                .iter()
                .filter_map(|n| degree.get(n))
                .copied()
                .max()
                .unwrap_or(0);
            island
        })
        .collect();
    collapsed.sort_by(|a, b| a.dropped.cmp(&b.dropped));
    kept.sort_by(|a, b| a.stretches.cmp(&b.stretches));
    (working, collapsed, kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::{Feature, FeatureKind, Oneway, Source};
    use crate::roadnet::build_graph;

    fn road(way: i64, family: Family, nodes: &[i64], points: &[Point]) -> Feature {
        Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: Source::Osm,
            kind: FeatureKind::Road {
                service: false,
                family,
                drivable: true,
                bridge: false,
                tunnel: false,
                roundabout: false,
                layer: 0,
                use_sidepath: false,
                oneway: Oneway::No,
                paving: None,
                held: false,
                plan: false,
                earthwork: true,
                link: false,
                unclassified: false,
                small_street: false,
                look: crate::catalog::RoadLook::Own,
            },
            points: points.to_vec(),
            nodes: nodes.to_vec(),
        }
    }

    #[test]
    fn a_straight_road_is_no_double_of_a_spine_that_bends_away() {
        // both ends of the leading road are on the spine, its middle is 24 m from it
        let g = build_graph(&[
            road(
                1,
                Family::Asf1,
                &[1, 5, 2],
                &[(0.0, 0.0), (30.0, 40.0), (60.0, 0.0)],
            ),
            road(2, Family::Asf3, &[1, 2], &[(0.0, 0.0), (60.0, 0.0)]),
        ]);
        let plan = Plan {
            dropped: BTreeSet::new(),
            spine: g
                .stretches
                .iter()
                .filter(|s| s.id.starts_with("1:"))
                .map(|s| s.id.clone())
                .collect(),
            cuts: BTreeMap::new(),
            moved: BTreeMap::new(),
            by: BTreeMap::new(),
            leading: g
                .stretches
                .iter()
                .filter(|s| s.id.starts_with("2:"))
                .map(|s| s.id.clone())
                .collect(),
            added: Vec::new(),
        };
        let (out, doubles) = drop_doubles(&g, &plan, &Family::width_m);
        assert!(doubles.is_empty(), "{doubles:?}");
        assert_eq!(out, g);
    }
}
