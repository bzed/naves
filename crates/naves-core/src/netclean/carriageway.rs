// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Step 1 of the road simplification, the finding half: the two one-way carriageways of one divided road (see
//! `docs/superpowers/specs/2026-12-08-road-simplification-design.md`, "Step 1: two carriageways become one road").
//!
//! A pair is two sets of stretches, one per carriageway, that run against each other at a short distance for a
//! while. [`carriageway_pairs`] only finds them; the merge is the next step.

use std::collections::{BTreeMap, BTreeSet};

use super::island::nearest;
use super::sidepath::{side_of, tangent_at};
use super::{
    JUNCTION_MERGE_M, SPECK_M, components, crosses_more_with, middle, moved_stretch_with,
    reaimed_over, rebuilt, without_specks,
};
use crate::catalog::Family;
use crate::roadnet::{
    KeptPiece, RoadGraph, Stretch, chains, first_free_node, nearest_hit_within, polyline_length,
    samples, slice_points,
};

/// The furthest two carriageways of one road are apart, centre line to centre line, in map metres.
pub const CARRIAGEWAY_MAX_M: f64 = 20.0;
/// The shortest run of two carriageways side by side that makes a pair, in map metres. Shorter splits are islands.
pub const CARRIAGEWAY_MIN_RUN_M: f64 = 30.0;
/// How far the headings of the two carriageways may be from opposite, in degrees.
pub const CARRIAGEWAY_HEADING_DEG: f64 = 25.0;

/// The two carriageways of one divided road.
#[derive(Debug, Clone, PartialEq)]
pub struct CarriagewayPair {
    /// The stretch ids of the side that holds the lowest stretch id, in its driving order.
    pub a: Vec<String>,
    /// The stretch ids of the other side, in the order they lie along `a`.
    pub b: Vec<String>,
    /// The metres of `a` that have `b` beside them.
    pub run_m: f64,
    /// The largest distance between the two lines on the run, in metres.
    pub max_apart_m: f64,
    /// Whether the two roads overlap or leave less than one terrain cell between them somewhere on the run (the
    /// distance is below the road width plus the cell). A pair that does not disturb is not worth merging.
    pub disturbs: bool,
}

/// A part of a stretch with another stretch beside it, on one side, all the way.
struct Run {
    other: usize,
    side: i8,
    from: f64,
    to: f64,
    max_apart: f64,
    disturbs: bool,
}

/// Whether the stretch can be half of a pair.
fn eligible(s: &Stretch) -> bool {
    s.oneway != crate::features::Oneway::No
        && !s.roundabout
        && !s.link
        && !s.held
        && s.points.len() >= 2
        && s.points.iter().all(|p| p.0.is_finite() && p.1.is_finite())
}

/// The stretch with its line in driving direction.
fn driving(s: &Stretch) -> Stretch {
    let mut s = s.clone();
    if s.oneway == crate::features::Oneway::Backward {
        s.points.reverse();
        std::mem::swap(&mut s.start, &mut s.end);
    }
    s
}

/// The runs of stretch `own` (driving) beside the `others`.
fn runs_of(
    own: &Stretch,
    others: &[&KeptPiece],
    by_index: &BTreeMap<usize, &Stretch>,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
) -> Vec<Run> {
    let cos = CARRIAGEWAY_HEADING_DEG.to_radians().cos();
    let near = widths(own.family) + cell_m;
    let mut found: Vec<Run> = Vec::new();
    let mut open: Option<Run> = None;
    for sample in samples(&own.points) {
        // the nearest piece that runs against the sample; a piece that runs the same way (the next stretch of the
        // same carriageway) must not hide the other carriageway
        let hit = others
            .iter()
            .filter_map(|piece| {
                let (d, h) = nearest_hit_within(
                    sample.at,
                    sample.dir,
                    &|_| CARRIAGEWAY_MAX_M,
                    cos,
                    std::slice::from_ref(piece),
                )?;
                let theirs = tangent_at(&by_index.get(&h.stretch)?.points, h.along)?;
                let opposite = sample.dir.0 * theirs.0 + sample.dir.1 * theirs.1 <= -cos;
                let side = side_of(sample.dir, sample.at, h.at);
                (opposite && side != 0).then_some((d, h.stretch, side))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        match (hit, open.as_mut()) {
            (Some((d, other, side)), Some(run)) if run.other == other && run.side == side => {
                run.to = sample.along;
                run.max_apart = run.max_apart.max(d);
                run.disturbs |= d < near;
            }
            (Some((d, other, side)), _) => {
                found.extend(open.take());
                open = Some(Run {
                    other,
                    side,
                    from: sample.along,
                    to: sample.along,
                    max_apart: d,
                    disturbs: d < near,
                });
            }
            (None, _) => found.extend(open.take()),
        }
    }
    found.extend(open);
    found.retain(|r| r.to > r.from);
    found
}

/// The stretches of one side in their driving order: head to tail where they join, else by id.
fn driving_order(members: &[usize], by_index: &BTreeMap<usize, &Stretch>) -> Vec<usize> {
    let ends = |i: usize| by_index.get(&i).map_or((0, 0), |s| (s.start, s.end));
    let mut left: Vec<usize> = members.to_vec();
    let mut out = Vec::new();
    while !left.is_empty() {
        let head = left
            .iter()
            .position(|&i| !left.iter().any(|&j| j != i && ends(j).1 == ends(i).0))
            .unwrap_or(0);
        let mut at = left.remove(head);
        out.push(at);
        while let Some(next) = left.iter().position(|&j| ends(j).0 == ends(at).1) {
            at = left.remove(next);
            out.push(at);
        }
    }
    out
}

/// The pairs of carriageways of `graph`: stretches (and chains of stretches) that are one-way, of one family and
/// layer, no roundabout, link or held road, and run against each other within [`CARRIAGEWAY_MAX_M`] with opposite
/// headings (within [`CARRIAGEWAY_HEADING_DEG`]) on one side for at least [`CARRIAGEWAY_MIN_RUN_M`]. `widths` gives a
/// family's road width, `cell_m` is the terrain cell. In the order of the lowest stretch id of each pair.
#[must_use]
pub fn carriageway_pairs(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
) -> Vec<CarriagewayPair> {
    let oriented: BTreeMap<usize, Stretch> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(_, s)| eligible(s))
        .map(|(i, s)| (i, driving(s)))
        .collect();
    let by_index: BTreeMap<usize, &Stretch> = oriented.iter().map(|(i, s)| (*i, s)).collect();
    let pieces: BTreeMap<usize, KeptPiece> = oriented
        .iter()
        .map(|(i, s)| (*i, KeptPiece::whole(*i, s, 0.0)))
        .collect();
    let mut runs: BTreeMap<usize, Vec<Run>> = BTreeMap::new();
    for (i, own) in &oriented {
        let others: Vec<&KeptPiece> = pieces
            .iter()
            .filter(|(j, _)| {
                **j != *i
                    && by_index.get(j).is_some_and(|o| {
                        o.family == own.family
                            && o.small_street == own.small_street
                            && o.layer == own.layer
                    })
            })
            .map(|(_, p)| p)
            .collect();
        runs.insert(*i, runs_of(own, &others, &by_index, widths, cell_m));
    }
    // sides: a link puts two stretches on opposite sides, a chain keeps the stretches of one side together
    let mut link: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut same: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (i, rs) in &runs {
        for r in rs {
            link.entry(*i).or_default().insert(r.other);
            link.entry(r.other).or_default().insert(*i);
        }
    }
    for chain in chains(graph) {
        for w in chain.links.windows(2) {
            if let [x, y] = w
                && link.contains_key(&x.stretch)
                && link.contains_key(&y.stretch)
            {
                same.entry(x.stretch).or_default().insert(y.stretch);
                same.entry(y.stretch).or_default().insert(x.stretch);
            }
        }
    }
    let id_of = |i: usize| {
        graph
            .stretches
            .get(i)
            .map(|s| s.id.as_str())
            .unwrap_or_default()
    };
    let mut order: Vec<usize> = link.keys().copied().collect();
    order.sort_by(|&x, &y| id_of(x).cmp(id_of(y)).then(x.cmp(&y)));
    let mut found: Vec<CarriagewayPair> = two_sided(&order, &link, &same)
        .iter()
        .filter_map(|members| pair_of(graph, members, &runs, &by_index))
        .collect();
    found.sort_by(|x, y| x.a.cmp(&y.a));
    found
}

/// The connected groups of linked stretches with a side for each (`false` for the side of the first), in the order of
/// `order`. A link puts two stretches on opposite sides, a chain keeps its stretches on one side; a group where that
/// is contradictory is left out.
fn two_sided(
    order: &[usize],
    link: &BTreeMap<usize, BTreeSet<usize>>,
    same: &BTreeMap<usize, BTreeSet<usize>>,
) -> Vec<Vec<(usize, bool)>> {
    let mut colour: BTreeMap<usize, bool> = BTreeMap::new();
    let mut groups = Vec::new();
    for &seed in order {
        if colour.contains_key(&seed) {
            continue;
        }
        let mut members: Vec<(usize, bool)> = vec![(seed, false)];
        colour.insert(seed, false);
        let mut consistent = true;
        let mut k = 0;
        while let Some(&(at, c)) = members.get(k) {
            k += 1;
            let around = link
                .get(&at)
                .into_iter()
                .flatten()
                .map(|&n| (n, !c))
                .chain(same.get(&at).into_iter().flatten().map(|&n| (n, c)));
            for (n, want) in around {
                if let Some(&have) = colour.get(&n) {
                    consistent &= have == want;
                } else {
                    colour.insert(n, want);
                    members.push((n, want));
                }
            }
        }
        if consistent {
            groups.push(members);
        }
    }
    groups
}

/// The pair a group of two-sided stretches makes, if its run is long enough and on one side throughout.
fn pair_of(
    graph: &RoadGraph,
    members: &[(usize, bool)],
    runs: &BTreeMap<usize, Vec<Run>>,
    by_index: &BTreeMap<usize, &Stretch>,
) -> Option<CarriagewayPair> {
    let id_of = |i: usize| {
        graph
            .stretches
            .get(i)
            .map(|s| s.id.as_str())
            .unwrap_or_default()
    };
    let low = members
        .iter()
        .min_by(|x, y| id_of(x.0).cmp(id_of(y.0)).then(x.0.cmp(&y.0)))
        .is_some_and(|m| m.1);
    let side_a: Vec<usize> = members.iter().filter(|m| m.1 == low).map(|m| m.0).collect();
    let side_b: Vec<usize> = members.iter().filter(|m| m.1 != low).map(|m| m.0).collect();
    let a_order = driving_order(&side_a, by_index);
    let mut run_m = 0.0;
    let mut max_apart_m: f64 = 0.0;
    let mut disturbs = false;
    let mut sides = BTreeSet::new();
    let mut b_order: Vec<usize> = Vec::new();
    for i in &a_order {
        let mut rs: Vec<&Run> = runs.get(i).into_iter().flatten().collect();
        rs.sort_by(|x, y| x.from.total_cmp(&y.from));
        for r in rs.into_iter().filter(|r| side_b.contains(&r.other)) {
            run_m += r.to - r.from;
            max_apart_m = max_apart_m.max(r.max_apart);
            disturbs |= r.disturbs;
            sides.insert(r.side);
            if !b_order.contains(&r.other) {
                b_order.push(r.other);
            }
        }
    }
    if run_m < CARRIAGEWAY_MIN_RUN_M || sides.len() != 1 {
        return None;
    }
    let mut rest: Vec<usize> = side_b
        .into_iter()
        .filter(|i| !b_order.contains(i))
        .collect();
    rest.sort_by(|&x, &y| id_of(x).cmp(id_of(y)));
    b_order.extend(rest);
    let ids = |v: &[usize]| v.iter().map(|&i| id_of(i).to_string()).collect::<Vec<_>>();
    Some(CarriagewayPair {
        a: ids(&a_order),
        b: ids(&b_order),
        run_m,
        max_apart_m,
        disturbs,
    })
}

/// Furthest apart, centre line to centre line, two decks may be and still become one bridge, in map metres.
pub const TWIN_BRIDGE_MAX_M: f64 = 16.0;
/// How far from parallel two twin decks may be, in degrees.
pub const TWIN_BRIDGE_HEADING_DEG: f64 = 15.0;
/// The share of each deck's length that has the other deck beside it.
pub const TWIN_BRIDGE_OVERLAP: f64 = 0.8;

/// A position in map metres.
type Point = (f64, f64);

/// Whether `value` is a number not above `limit`.
fn within(value: f64, limit: f64) -> bool {
    value.is_finite() && value <= limit
}

/// The distance of two points.
fn dist(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn is_deck(s: &Stretch) -> bool {
    s.bridge || s.tunnel
}

/// For each sample of `own` (1 m) whether `other` is beside it (the nearest point is not an end of `other`), and
/// whether the sample is within [`TWIN_BRIDGE_MAX_M`] and the headings fit. `None` if a sample that has the other
/// deck beside it fails one of the two; else the share of the samples that have it beside them.
fn beside_share(own: &Stretch, other: &Stretch) -> Option<f64> {
    let cos = TWIN_BRIDGE_HEADING_DEG.to_radians().cos();
    let length = polyline_length(&other.points);
    let both_directed =
        own.oneway != crate::features::Oneway::No && other.oneway != crate::features::Oneway::No;
    let all = samples(&own.points);
    let mut beside = 0_usize;
    for sample in &all {
        let Some((along, at, d)) = nearest(&other.points, sample.at) else {
            continue;
        };
        if along <= 1e-9 || along >= length - 1e-9 {
            continue;
        }
        beside += 1;
        let theirs = tangent_at(&other.points, along)?;
        let dot = sample.dir.0 * theirs.0 + sample.dir.1 * theirs.1;
        let parallel = if both_directed {
            dot <= -cos
        } else {
            dot.abs() >= cos
        };
        // not `d <= MAX` alone: a distance that is not a number is no twin either
        if !(d.is_finite() && d <= TWIN_BRIDGE_MAX_M && at.0.is_finite() && parallel) {
            return None;
        }
    }
    if all.is_empty() {
        return None;
    }
    // sample counts as integers in an f64 are exact here
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count of samples is far below 2^52"
    )]
    Some(beside as f64 / all.len() as f64)
}

/// Whether two decks are the two halves of one divided road's bridge or tunnel: both bridges or both tunnels, the
/// same `layer`, and measured deck against deck at every metre: where one has the other beside it (the nearest point
/// is not an end of the other) it is within [`TWIN_BRIDGE_MAX_M`] of the other's line, the lines are parallel within
/// [`TWIN_BRIDGE_HEADING_DEG`] and run in opposite driving directions, and at least [`TWIN_BRIDGE_OVERLAP`] of the
/// length of each deck has the other beside it.
#[must_use]
pub fn twin_decks(a: &Stretch, b: &Stretch) -> bool {
    let same_kind = (a.bridge && b.bridge) || (a.tunnel && b.tunnel);
    if !same_kind || a.layer != b.layer {
        return false;
    }
    let (a, b) = (driving(a), driving(b));
    match (beside_share(&a, &b), beside_share(&b, &a)) {
        (Some(x), Some(y)) => x >= TWIN_BRIDGE_OVERLAP && y >= TWIN_BRIDGE_OVERLAP,
        _ => false,
    }
}

/// Two carriageways that were merged into one road.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedCarriageways {
    /// The stretch ids of the first side (the side of the lowest stretch id), in driving order.
    pub a: Vec<String>,
    /// The stretch ids of the other side.
    pub b: Vec<String>,
    /// The ids of the new stretches, sorted.
    pub into: Vec<String>,
    /// The ids of the stretches that went without being a side: the piece of a cross road between the two
    /// carriageways, whose two ends became one node. Sorted.
    pub dropped: Vec<String>,
    /// The metres of the run.
    pub run_m: f64,
    /// The largest distance a point of a carriageway moved to the middle line, in metres.
    pub moved_m: f64,
    /// The middle of the merged line.
    pub at: (f64, f64),
}

/// A pair of carriageways that disturb each other and were left as they are.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptCarriageways {
    /// The stretch ids of the first side.
    pub a: Vec<String>,
    /// The stretch ids of the other side.
    pub b: Vec<String>,
    /// Why: `mixed_bridge`, `bridges_apart` (two decks of the pair that are no twins), `deck_end` (a bridge or
    /// tunnel of another road ends at a node that would move), `would_cross`, `held`, `would_split`, or one of the
    /// two shapes the merge does not handle: `not_a_path` (a side is no single line of stretches) and `ends_apart`
    /// (the sides run beside each other in more than one place, with a gap between, so that there is no one run).
    pub reason: &'static str,
    /// The middle of the first side.
    pub at: (f64, f64),
}

/// One end of the merged line: the node it ends in, where, and the nodes that go into it.
struct End {
    kept: i64,
    place: Point,
    moves: Vec<i64>,
}

/// What is looked at while one pair is merged.
struct Merge<'a> {
    graph: &'a RoadGraph,
    /// The stretch indices of the pair.
    in_pair: BTreeSet<usize>,
    /// Side a, driving, in order.
    a: Vec<Stretch>,
    /// Side b against its driving direction (along a), in order.
    b: Vec<Stretch>,
    at: BTreeMap<i64, Point>,
}

/// One sample of side a: its place, the stretch of a and of b it belongs to and the middle to the other side.
struct Sampled {
    a: usize,
    /// Metres along that stretch of a.
    a_along: f64,
    b: usize,
    /// Metres along that stretch of b.
    b_along: f64,
    mid: Point,
    d: f64,
    /// Whether side b runs beside the sample: within [`CARRIAGEWAY_MAX_M`] and in the same direction within
    /// [`CARRIAGEWAY_HEADING_DEG`].
    ok: bool,
}

fn reversed(mut s: Stretch) -> Stretch {
    s.points.reverse();
    std::mem::swap(&mut s.start, &mut s.end);
    s
}

/// The points and the nodes of stretches that follow each other head to tail; `None` if they do not.
fn path_of(stretches: &[Stretch]) -> Option<(Vec<Point>, Vec<i64>)> {
    let first = stretches.first()?;
    let mut points = first.points.clone();
    let mut nodes = vec![first.start, first.end];
    for s in stretches.iter().skip(1) {
        if nodes.last() != Some(&s.start) {
            return None;
        }
        points.extend(s.points.iter().skip(1));
        nodes.push(s.end);
    }
    Some((points, nodes))
}

impl Merge<'_> {
    fn new<'a>(graph: &'a RoadGraph, pair: &CarriagewayPair) -> Result<Merge<'a>, &'static str> {
        let find = |id: &String| graph.stretches.iter().position(|s| &s.id == id);
        let a_idx: Vec<usize> = pair
            .a
            .iter()
            .map(find)
            .collect::<Option<_>>()
            .ok_or("not_a_path")?;
        let b_idx: Vec<usize> = pair
            .b
            .iter()
            .map(find)
            .collect::<Option<_>>()
            .ok_or("not_a_path")?;
        let take = |idx: &[usize]| -> Vec<Stretch> {
            idx.iter()
                .filter_map(|&i| graph.stretches.get(i))
                .map(driving)
                .collect()
        };
        let a = take(&a_idx);
        let b: Vec<Stretch> = take(&b_idx).into_iter().map(reversed).collect();
        let mut at: BTreeMap<i64, Point> = BTreeMap::new();
        for s in &graph.stretches {
            if let (Some(&first), Some(&last)) = (s.points.first(), s.points.last()) {
                at.entry(s.start).or_insert(first);
                at.entry(s.end).or_insert(last);
            }
        }
        let mut merge = Merge {
            graph,
            in_pair: a_idx.iter().chain(&b_idx).copied().collect(),
            a,
            b,
            at,
        };
        let (_, a_nodes) = path_of(&merge.a).ok_or("not_a_path")?;
        let (_, b_nodes) = path_of(&merge.b).ok_or("not_a_path")?;
        let place = |n: Option<&i64>| n.and_then(|n| merge.at.get(n)).copied();
        if let (Some(a0), Some(b0), Some(b1)) = (
            place(a_nodes.first()),
            place(b_nodes.first()),
            place(b_nodes.last()),
        ) && dist(a0, b1) < dist(a0, b0)
        {
            merge.b = merge.b.into_iter().rev().map(reversed).collect();
        }
        Ok(merge)
    }

    /// The decks of the pair: `mixed_bridge` where a deck has no deck beside it, `bridges_apart` where the decks
    /// beside each other are no twins.
    fn deck_check(&self) -> Result<(), &'static str> {
        let nearest_sets = |own: &[Stretch], other: &[Stretch]| -> Vec<BTreeSet<usize>> {
            own.iter()
                .map(|s| {
                    samples(&s.points)
                        .iter()
                        .filter_map(|p| {
                            other
                                .iter()
                                .enumerate()
                                .filter_map(|(i, o)| {
                                    nearest(&o.points, p.at).map(|(_, _, d)| (d, i))
                                })
                                .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)))
                                .filter(|(d, _)| *d <= CARRIAGEWAY_MAX_M)
                                .map(|(_, i)| i)
                        })
                        .collect()
                })
                .collect()
        };
        let mut mixed = false;
        let mut apart = false;
        for (own, other) in [(&self.a, &self.b), (&self.b, &self.a)] {
            for (s, beside) in own.iter().zip(nearest_sets(own, other)) {
                if !is_deck(s) {
                    continue;
                }
                let decks: Vec<&Stretch> = beside
                    .iter()
                    .filter_map(|&i| other.get(i))
                    .filter(|o| is_deck(o))
                    .collect();
                mixed |= decks.is_empty();
                apart |= decks.iter().any(|o| !twin_decks(s, o));
            }
        }
        if mixed {
            Err("mixed_bridge")
        } else if apart {
            Err("bridges_apart")
        } else {
            Ok(())
        }
    }

    /// Every metre of side a with the nearest point of side b.
    fn sample(&self) -> Result<Vec<Sampled>, &'static str> {
        let cos = CARRIAGEWAY_HEADING_DEG.to_radians().cos();
        let mut sampled: Vec<Sampled> = Vec::new();
        for (k, s) in self.a.iter().enumerate() {
            for sample in samples(&s.points).into_iter().skip(usize::from(k > 0)) {
                let (d, b, q, b_along) = self
                    .b
                    .iter()
                    .enumerate()
                    .filter_map(|(i, o)| {
                        nearest(&o.points, sample.at).map(|(along, q, d)| (d, i, q, along))
                    })
                    .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)))
                    .ok_or("not_a_path")?;
                let same_way = self
                    .b
                    .get(b)
                    .and_then(|o| tangent_at(&o.points, b_along))
                    .is_some_and(|t| sample.dir.0 * t.0 + sample.dir.1 * t.1 >= cos);
                sampled.push(Sampled {
                    a: k,
                    a_along: sample.along,
                    b,
                    b_along,
                    mid: (
                        f64::midpoint(sample.at.0, q.0),
                        f64::midpoint(sample.at.1, q.1),
                    ),
                    d,
                    ok: within(d, CARRIAGEWAY_MAX_M) && same_way,
                });
            }
        }
        Ok(sampled)
    }

    /// The nodes of the pair's stretches.
    fn nodes_of(side: &[Stretch]) -> BTreeSet<i64> {
        side.iter().flat_map(|s| [s.start, s.end]).collect()
    }

    /// Whether a road that is not part of the pair, and may not move or be dropped, ends at `node`.
    fn fixed_at(&self, node: i64) -> bool {
        self.others_at(node).any(|s| s.held || s.roundabout)
    }

    fn others_at(&self, node: i64) -> impl Iterator<Item = &Stretch> + '_ {
        self.graph
            .stretches
            .iter()
            .enumerate()
            .filter(move |(i, s)| !self.in_pair.contains(i) && (s.start == node || s.end == node))
            .map(|(_, s)| s)
    }

    /// How one end of the merged line finishes.
    fn end_plan(
        &self,
        a_node: i64,
        b_node: i64,
        reference: Point,
        new_id: i64,
    ) -> Result<End, &'static str> {
        let (Some(&pa), Some(&pb)) = (self.at.get(&a_node), self.at.get(&b_node)) else {
            return Err("not_a_path");
        };
        let middle_of = (f64::midpoint(pa.0, pb.0), f64::midpoint(pa.1, pb.1));
        if a_node == b_node {
            return Ok(End {
                kept: a_node,
                place: pa,
                moves: Vec::new(),
            });
        }
        if a_node < 0 && b_node < 0 {
            return Ok(End {
                kept: a_node.min(b_node),
                place: middle_of,
                moves: vec![a_node, b_node],
            });
        }
        let joined = self.graph.stretches.iter().enumerate().any(|(i, s)| {
            !self.in_pair.contains(&i)
                && (s.start.min(s.end), s.start.max(s.end))
                    == (a_node.min(b_node), a_node.max(b_node))
                && polyline_length(&s.points) < CARRIAGEWAY_MAX_M
        });
        if joined {
            // on a third road: the nearer of the two nodes to the line, the lower id on a tie
            let (da, db) = (dist(pa, reference), dist(pb, reference));
            let b_nearer = if (db - da).abs() > 1e-9 {
                db < da
            } else {
                b_node < a_node
            };
            let (kept, place) = if b_nearer { (b_node, pb) } else { (a_node, pa) };
            return Ok(End {
                kept,
                place,
                moves: Vec::new(),
            });
        }
        // a cut at the edge of the map is never moved: the other node goes to it
        if a_node < 0 || b_node < 0 {
            let (kept, place, other) = if a_node < 0 {
                (a_node, pa, b_node)
            } else {
                (b_node, pb, a_node)
            };
            return Ok(End {
                kept,
                place,
                moves: vec![other],
            });
        }
        Ok(End {
            kept: new_id,
            place: middle_of,
            moves: vec![a_node, b_node],
        })
    }
}

/// The deck a merged piece is: kind and layer, or none.
type Deck = Option<(bool, bool, i8)>;

/// Merges one pair; the whole graph or the reason it stays.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over one pair, in the order of the spec"
)]
fn merge_pair(
    graph: &RoadGraph,
    pair: &CarriagewayPair,
) -> Result<(RoadGraph, MergedCarriageways), &'static str> {
    let m = Merge::new(graph, pair)?;
    m.deck_check()?;
    let (a_points, a_nodes) = path_of(&m.a).ok_or("not_a_path")?;
    let (_, b_nodes) = path_of(&m.b).ok_or("not_a_path")?;
    let (a_set, b_set) = (Merge::nodes_of(&m.a), Merge::nodes_of(&m.b));
    // a held or roundabout road at a node between the ends of the pair would have to move; at an end node it only
    // matters if that node moves, which is checked below (a pair that ends on a roundabout joins its two legs)
    let ends: BTreeSet<i64> = [&a_nodes, &b_nodes]
        .into_iter()
        .flat_map(|nodes| [nodes.first().copied(), nodes.last().copied()])
        .flatten()
        .collect();
    if a_set
        .symmetric_difference(&b_set)
        .any(|n| !ends.contains(n) && m.fixed_at(*n))
    {
        return Err("held");
    }
    // the middle line: every metre of side a to the nearest point of side b, half way
    let sampled = m.sample()?;
    let (b_points, _) = path_of(&m.b).ok_or("not_a_path")?;
    let b_far = [b_nodes.first(), b_nodes.last()]
        .into_iter()
        .flatten()
        .filter_map(|n| m.at.get(n))
        .filter_map(|&p| nearest(&a_points, p).map(|(_, _, d)| d));
    if sampled.len() < 2
        || sampled.iter().any(|s| !within(s.d, CARRIAGEWAY_MAX_M))
        || b_far.into_iter().any(|d| !within(d, CARRIAGEWAY_MAX_M))
        || b_points.len() < 2
    {
        return Err("ends_apart");
    }
    let mut line: Vec<Point> = sampled.iter().map(|s| s.mid).collect();
    let a_ends = (a_nodes.first().copied(), a_nodes.last().copied());
    let b_ends = (b_nodes.first().copied(), b_nodes.last().copied());
    let (Some(a0), Some(a1), Some(b0), Some(b1)) = (a_ends.0, a_ends.1, b_ends.0, b_ends.1) else {
        return Err("not_a_path");
    };
    let next_id = first_free_node(graph);
    let near_start = slice_points(&line, 0.0, JUNCTION_MERGE_M)
        .last()
        .copied()
        .unwrap_or_default();
    let reversed_line: Vec<Point> = line.iter().rev().copied().collect();
    let near_end = slice_points(&reversed_line, 0.0, JUNCTION_MERGE_M)
        .last()
        .copied()
        .unwrap_or_default();
    let start = m.end_plan(a0, b0, near_start, next_id)?;
    let end = m.end_plan(a1, b1, near_end, next_id.saturating_add(1))?;
    let mut moved_m: f64 = sampled.iter().map(|s| s.d / 2.0).fold(0.0, f64::max);
    for (plan, at_end) in [(&start, false), (&end, true)] {
        let current = if at_end {
            line.last().copied()
        } else {
            line.first().copied()
        };
        let off = current.map_or(0.0, |c| dist(c, plan.place));
        moved_m = moved_m.max(off);
        if off > 1e-9 {
            let over = JUNCTION_MERGE_M.max(2.0 * off);
            if at_end {
                line.reverse();
                line = reaimed_over(&line, plan.place, over);
                line.reverse();
            } else {
                line = reaimed_over(&line, plan.place, over);
            }
        }
    }
    let line = without_specks(&line).0;
    let length = polyline_length(&line);
    if line.len() < 2 || !within(SPECK_M, length - 1e-9) {
        return Err("ends_apart");
    }
    // the nodes between the ends that become nodes of the merged line
    let differs = |n: i64| {
        let kinds: BTreeSet<(bool, bool, i8)> =
            m.a.iter()
                .chain(&m.b)
                .filter(|s| s.start == n || s.end == n)
                .map(|s| (s.bridge, s.tunnel, s.layer))
                .collect();
        kinds.len() > 1
    };
    let cut = |n: i64| m.others_at(n).next().is_some() || differs(n);
    let interior = |nodes: &[i64]| -> Vec<(i64, Point, f64, Point)> {
        nodes
            .iter()
            .skip(1)
            .take(nodes.len().saturating_sub(2))
            .filter(|&&n| cut(n))
            .filter_map(|&n| {
                let here = m.at.get(&n).copied()?;
                nearest(&line, here).map(|(along, p, _)| (n, p, along, here))
            })
            .collect()
    };
    let (a_cuts, b_cuts) = (interior(&a_nodes), interior(&b_nodes));
    let mut moved: BTreeMap<i64, (i64, Point)> = BTreeMap::new();
    for plan in [&start, &end] {
        for &n in &plan.moves {
            moved.insert(n, (plan.kept, plan.place));
        }
    }
    let mut taken: BTreeSet<i64> = BTreeSet::new();
    // (node, place, along)
    let mut stops: Vec<(i64, Point, f64)> = Vec::new();
    for &(n, p, _, _) in &a_cuts {
        let partner = b_cuts
            .iter()
            .filter(|b| !taken.contains(&b.0) && dist(b.1, p) < JUNCTION_MERGE_M)
            .min_by(|x, y| dist(x.1, p).total_cmp(&dist(y.1, p)).then(x.0.cmp(&y.0)));
        let (kept, place, along) = if let Some(&(bn, bp, _, _)) = partner {
            taken.insert(bn);
            let mean = (f64::midpoint(p.0, bp.0), f64::midpoint(p.1, bp.1));
            let (along, place, _) = nearest(&line, mean).ok_or("not_a_path")?;
            moved.insert(bn, (n.min(bn), place));
            (n.min(bn), place, along)
        } else {
            let along = nearest(&line, p).map_or(0.0, |x| x.0);
            (n, p, along)
        };
        moved.insert(n, (kept, place));
        stops.push((kept, place, along));
    }
    for &(n, p, along, _) in &b_cuts {
        if !taken.contains(&n) {
            moved.insert(n, (n, p));
            stops.push((n, p, along));
        }
    }
    stops.sort_by(|x, y| x.2.total_cmp(&y.2).then(x.0.cmp(&y.0)));
    let start_place = line.first().copied().ok_or("not_a_path")?;
    let end_place = line.last().copied().ok_or("not_a_path")?;
    let mut cuts: Vec<(i64, Point, f64)> = vec![(start.kept, start_place, 0.0)];
    cuts.extend(stops);
    cuts.push((end.kept, end_place, length));
    // what each piece of the merged line is
    let deck_of = |s: &Sampled| -> Deck {
        let (x, y) = (m.a.get(s.a)?, m.b.get(s.b)?);
        (is_deck(x) && is_deck(y) && twin_decks(x, y)).then_some((x.bridge, x.tunnel, x.layer))
    };
    let lowest =
        m.a.iter()
            .chain(&m.b)
            .min_by(|x, y| x.id.cmp(&y.id))
            .ok_or("not_a_path")?;
    let ordinary_layer =
        m.a.iter()
            .chain(&m.b)
            .find(|s| !is_deck(s))
            .map_or(lowest.layer, |s| s.layer);
    let way = lowest.id.split(':').next().unwrap_or(&lowest.id);
    let mut used: BTreeSet<String> = graph.stretches.iter().map(|s| s.id.clone()).collect();
    let all_paved: f64 = m.a.iter().chain(&m.b).map(|s| s.paved_m).sum::<f64>() / 2.0;
    let all_unpaved: f64 = m.a.iter().chain(&m.b).map(|s| s.unpaved_m).sum::<f64>() / 2.0;
    let mut pieces: Vec<Stretch> = Vec::new();
    for w in cuts.windows(2) {
        let [from, to] = w else { continue };
        if from.0 == to.0 {
            return Err("would_split");
        }
        let mut points = slice_points(&line, from.2, to.2);
        if let Some(first) = points.first_mut() {
            *first = from.1;
        }
        if let Some(last) = points.last_mut() {
            *last = to.1;
        }
        let at = middle(&points);
        let deck = sampled
            .iter()
            .min_by(|x, y| dist(x.mid, at).total_cmp(&dist(y.mid, at)))
            .and_then(deck_of);
        let id = (1_usize..=used.len() + 1)
            .map(|n| format!("{way}/pair{n}"))
            .find(|id| !used.contains(id))
            .ok_or("not_a_path")?;
        used.insert(id.clone());
        let share = (polyline_length(&points) / length).min(1.0);
        let mut piece = Stretch {
            id,
            oneway: crate::features::Oneway::No,
            points,
            start: from.0,
            end: to.0,
            bridge: deck.is_some_and(|d| d.0),
            tunnel: deck.is_some_and(|d| d.1),
            layer: deck.map_or(ordinary_layer, |d| d.2),
            bridge_kind: None,
            bridge_offset: 0.0,
            paved_m: all_paved * share,
            unpaved_m: all_unpaved * share,
            ways: crate::roadnet::union_ways(m.a.iter().chain(&m.b)),
            ..lowest.clone()
        };
        if piece.start > piece.end {
            piece.turn_around();
        }
        pieces.push(piece);
    }
    // the roads that led to the carriageways now end on the merged line
    moved.retain(|n, (kept, place)| {
        *kept != *n || m.at.get(n).is_none_or(|&p| dist(p, *place) > 1e-9)
    });
    let by = |n: i64| {
        moved
            .get(&n)
            .and_then(|(_, place)| m.at.get(&n).map(|&p| dist(p, *place)))
            .unwrap_or(0.0)
    };
    let over = |n: i64| JUNCTION_MERGE_M.max(2.0 * by(n));
    let new_ids: BTreeSet<String> = pieces.iter().map(|p| p.id.clone()).collect();
    let rest: Vec<Stretch> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(i, _)| !m.in_pair.contains(i))
        .map(|(_, s)| s.clone())
        .collect();
    let touches = |s: &Stretch| moved.contains_key(&s.start) || moved.contains_key(&s.end);
    let cut_graph = rebuilt(rest.iter().cloned().chain(pieces.iter().cloned()).collect());
    if crosses_more_with(&cut_graph, &moved, &over, &|s| !new_ids.contains(&s.id)) {
        return Err("would_cross");
    }
    if rest
        .iter()
        .filter(|s| touches(s))
        .any(|s| s.held || s.roundabout)
    {
        return Err("held");
    }
    if rest.iter().filter(|s| touches(s)).any(is_deck) {
        return Err("deck_end");
    }
    let mut out: Vec<Stretch> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    let piece_nodes: BTreeSet<i64> = pieces.iter().flat_map(|p| [p.start, p.end]).collect();
    for s in &rest {
        if touches(s) {
            let now = moved_stretch_with(s, &moved, &over);
            // a road between two nodes of the merged line that now lies on it (the piece of an oblique cross road
            // between the carriageways) would be built on top of it
            let on_line = piece_nodes.contains(&now.start)
                && piece_nodes.contains(&now.end)
                && super::island::every_metre(&now.points)
                    .iter()
                    .all(|&p| nearest(&line, p).is_some_and(|(_, _, d)| d <= DOUBLE_M));
            if (now.start == now.end && polyline_length(&now.points) < CARRIAGEWAY_MAX_M) || on_line
            {
                dropped.push(s.id.clone());
                continue;
            }
            out.push(now);
        } else {
            out.push(s.clone());
        }
    }
    out.extend(pieces);
    let after = rebuilt(out);
    if components(&after) > components(graph) {
        return Err("would_split");
    }
    let mut into: Vec<String> = new_ids.into_iter().collect();
    into.sort();
    dropped.sort();
    Ok((
        after,
        MergedCarriageways {
            a: pair.a.clone(),
            b: pair.b.clone(),
            into,
            dropped,
            run_m: pair.run_m,
            moved_m,
            at: middle(&line),
        },
    ))
}

/// Where a side is cut: the part of each of its stretches (metres along it, in the direction of side a) that runs
/// beside the other side; `None` leaves the stretch out of the run altogether.
struct Cuts {
    keep: Vec<Option<(f64, f64)>>,
}

impl Cuts {
    /// Whether nothing is cut: every stretch is whole and in the run.
    fn is_whole(&self, lengths: &[f64]) -> bool {
        self.keep
            .iter()
            .zip(lengths)
            .all(|(p, &l)| p.is_some_and(|(lo, hi)| lo <= 0.0 && hi >= l))
    }

    fn new(lengths: &[f64]) -> Cuts {
        Cuts {
            keep: lengths.iter().map(|&l| Some((0.0, l))).collect(),
        }
    }

    /// The run starts `along` metres into stretch `k`.
    fn from(&mut self, k: usize, along: f64) {
        for (i, part) in self.keep.iter_mut().enumerate() {
            if i < k {
                *part = None;
            } else if let (true, Some(p)) = (i == k, part.as_mut()) {
                p.0 = p.0.max(along);
            }
        }
    }

    /// The run ends `along` metres into stretch `k`.
    fn to(&mut self, k: usize, along: f64) {
        for (i, part) in self.keep.iter_mut().enumerate() {
            if i > k {
                *part = None;
            } else if let (true, Some(p)) = (i == k, part.as_mut()) {
                p.1 = p.1.min(along);
            }
        }
    }
}

/// How close to the end of a stretch a cut has to be to count as at the end (no stretch is cut).
const CUT_END_M: f64 = 1.0;

/// The longest stretch at the tip of an island where the carriageways may turn away from each other and still be
/// one line to the tip (samples of one metre, so metres).
const TIP_MAX_SAMPLES: usize = 25;

/// A road between two nodes of the merged line that lies within this distance of it all along is a double (metres).
const DOUBLE_M: f64 = 1.0;

/// Cuts the stretches `ids` of one side at `cuts`; returns the ids of what lies inside the run. `forward` is whether
/// the side is side a (driven as drawn when `Forward`) or side b (driven against a).
fn cut_side(
    stretches: &mut Vec<Stretch>,
    next: &mut i64,
    ids: &[String],
    cuts: &Cuts,
    forward: bool,
) -> Result<Vec<String>, &'static str> {
    let mut inside: Vec<String> = Vec::new();
    for (id, part) in ids.iter().zip(&cuts.keep) {
        let Some((lo, hi)) = *part else { continue };
        let at = stretches
            .iter()
            .position(|s| &s.id == id)
            .ok_or("not_a_path")?;
        let orig = stretches.get(at).cloned().ok_or("not_a_path")?;
        let length = polyline_length(&orig.points);
        if lo <= 0.0 && hi >= length {
            inside.push(id.clone());
            continue;
        }
        // side a is driven as drawn when the stretch is `Forward`, side b (against a) when it is `Backward`
        let same = if forward {
            orig.oneway != crate::features::Oneway::Backward
        } else {
            orig.oneway == crate::features::Oneway::Backward
        };
        let (u0, u1) = if same {
            (lo, hi)
        } else {
            (length - hi, length - lo)
        };
        let (u0, u1) = (u0.max(0.0), u1.min(length));
        let cut_at_start = u0 > 0.0;
        let cut_at_end = u1 < length;
        let n0 = cut_at_start.then(|| {
            *next += 1;
            *next - 1
        });
        let n1 = cut_at_end.then(|| {
            *next += 1;
            *next - 1
        });
        let piece = |id: String, from: f64, to: f64, start: i64, end: i64| {
            let mut p = Stretch {
                id,
                points: slice_points(&orig.points, from, to),
                start,
                end,
                ..orig.clone()
            }
            .rescaled(length);
            if p.start > p.end {
                p.turn_around();
            }
            p
        };
        let mut made: Vec<Stretch> = Vec::new();
        if let Some(n) = n0 {
            made.push(piece(orig.id.clone(), 0.0, u0, orig.start, n));
        }
        let inner_id = format!("{}/run", orig.id);
        made.push(piece(
            inner_id.clone(),
            u0,
            u1,
            n0.unwrap_or(orig.start),
            n1.unwrap_or(orig.end),
        ));
        if let Some(n) = n1 {
            let rest_id = if cut_at_start {
                format!("{}/rest", orig.id)
            } else {
                orig.id.clone()
            };
            made.push(piece(rest_id, u1, length, n, orig.end));
        }
        stretches.remove(at);
        stretches.extend(made);
        inside.push(inner_id);
    }
    Ok(inside)
}

/// The graph with the stretches of the pair cut where the run of the two sides ends (the median widens beyond
/// [`CARRIAGEWAY_MAX_M`] or the headings part), and the pair of what lies inside. A stretch that runs on beyond the
/// run is cut in two: the outer part keeps the stretch's id (the inner part is `<id>/run`), the cut is a node of its
/// own. Whole stretches outside the run are not part of the pair. The two sides run beside each other in one run;
/// more than one run with a gap is `ends_apart`.
fn trimmed(
    graph: &RoadGraph,
    pair: &CarriagewayPair,
) -> Result<(RoadGraph, CarriagewayPair), &'static str> {
    let m = Merge::new(graph, pair)?;
    let sampled = m.sample()?;
    let mut first = sampled.iter().position(|s| s.ok).ok_or("ends_apart")?;
    let mut last = sampled.iter().rposition(|s| s.ok).ok_or("ends_apart")?;
    if sampled
        .get(first..=last)
        .is_none_or(|run| run.iter().any(|s| !s.ok))
    {
        return Err("ends_apart");
    }
    // sides that meet in one node (the tip of an island) turn away from each other there: the line runs to the tip
    // instead of being cut short of it, if only a short stretch of near samples is not beside the other side
    if let (Some((_, a_nodes)), Some((_, b_nodes))) = (path_of(&m.a), path_of(&m.b)) {
        let near_only = |run: &[Sampled]| {
            run.len() <= TIP_MAX_SAMPLES && run.iter().all(|s| within(s.d, CARRIAGEWAY_MAX_M))
        };
        if a_nodes.first().is_some_and(|n| b_nodes.first() == Some(n))
            && sampled.get(..first).is_some_and(near_only)
        {
            first = 0;
        }
        if a_nodes.last().is_some_and(|n| b_nodes.last() == Some(n))
            && sampled.get(last + 1..).is_some_and(near_only)
        {
            last = sampled.len().saturating_sub(1);
        }
    }
    let len = |side: &[Stretch]| -> Vec<f64> {
        side.iter().map(|s| polyline_length(&s.points)).collect()
    };
    let (a_len, b_len) = (len(&m.a), len(&m.b));
    let (mut a_cuts, mut b_cuts) = (Cuts::new(&a_len), Cuts::new(&b_len));
    let at_end = |lengths: &[f64], k: usize, along: f64| {
        lengths.get(k).is_some_and(|&l| l - along <= CUT_END_M)
    };
    if let Some(s) = sampled.get(first).filter(|_| first > 0) {
        a_cuts.from(
            s.a,
            if s.a_along <= CUT_END_M {
                0.0
            } else {
                s.a_along
            },
        );
        b_cuts.from(
            s.b,
            if s.b_along <= CUT_END_M {
                0.0
            } else {
                s.b_along
            },
        );
    }
    if let Some(s) = sampled.get(last).filter(|_| last + 1 < sampled.len()) {
        let end = |lengths: &[f64], k: usize, along: f64| {
            if at_end(lengths, k, along) {
                lengths.get(k).copied().unwrap_or(along)
            } else {
                along
            }
        };
        a_cuts.to(s.a, end(&a_len, s.a, s.a_along));
        b_cuts.to(s.b, end(&b_len, s.b, s.b_along));
    }
    if a_cuts.is_whole(&a_len) && b_cuts.is_whole(&b_len) {
        return Ok((graph.clone(), pair.clone()));
    }
    let mut next = first_free_node(graph);
    let mut stretches: Vec<Stretch> = graph.stretches.clone();
    let mut sides: Vec<Vec<String>> = Vec::new();
    for (ids, cuts, forward) in [(&pair.a, &a_cuts, true), (&pair.b, &b_cuts, false)] {
        sides.push(cut_side(&mut stretches, &mut next, ids, cuts, forward)?);
    }
    let mut sides = sides.into_iter();
    let (a, b) = (
        sides.next().unwrap_or_default(),
        sides.next().unwrap_or_default(),
    );
    if a.is_empty() || b.is_empty() {
        return Err("ends_apart");
    }
    Ok((
        rebuilt(stretches),
        CarriagewayPair {
            a,
            b,
            ..pair.clone()
        },
    ))
}

/// Merges the carriageway pairs of `graph` that disturb each other (see [`carriageway_pairs`]) into one two-way
/// road each, on the middle line between the two, with the twin-bridge rule for decks. A pair that stays (a bridge
/// on one side only, decks that are no twins, a re-aimed road that would cross one it did not cross, a held road
/// that would have to move, a component that would split) is reported with the reason and left exactly as it was.
/// Pairs that do not disturb are not touched and not reported. In the order of the lowest stretch id of each pair.
#[must_use]
pub fn merge_carriageways(
    graph: &RoadGraph,
    widths: &dyn Fn(Family) -> f64,
    cell_m: f64,
) -> (RoadGraph, Vec<MergedCarriageways>, Vec<KeptCarriageways>) {
    let mut working = graph.clone();
    let mut merged = Vec::new();
    let mut kept = Vec::new();
    for pair in carriageway_pairs(graph, widths, cell_m)
        .iter()
        .filter(|p| p.disturbs)
    {
        // a pair whose stretches an earlier merge took altogether is not looked at again
        let gone = |ids: &[String]| {
            ids.iter()
                .all(|id| working.stretches.iter().all(|s| &s.id != id))
        };
        if gone(&pair.a) && gone(&pair.b) {
            continue;
        }
        let attempt = trimmed(&working, pair).and_then(|(cut, inner)| {
            merge_pair(&cut, &inner).map(|(after, done)| {
                (
                    after,
                    MergedCarriageways {
                        a: pair.a.clone(),
                        b: pair.b.clone(),
                        ..done
                    },
                )
            })
        });
        match attempt {
            Ok((after, done)) => {
                working = after;
                merged.push(done);
            }
            Err(reason) => {
                let line: Vec<Point> = pair
                    .a
                    .iter()
                    .filter_map(|id| graph.stretches.iter().find(|s| &s.id == id))
                    .flat_map(|s| s.points.iter().copied())
                    .collect();
                kept.push(KeptCarriageways {
                    a: pair.a.clone(),
                    b: pair.b.clone(),
                    reason,
                    at: middle(&line),
                });
            }
        }
    }
    (working, merged, kept)
}
