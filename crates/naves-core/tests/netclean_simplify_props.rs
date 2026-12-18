// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Property tests of the road simplification steps (islands, carriageways, staggered junctions, square joins and
//! bypasses and the four in the clean-up's order) on small random planar graphs with islands and one-way pairs planted in them.
#![expect(
    clippy::indexing_slicing,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    reason = "test generator code; failing loudly is the point"
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::road_with;
use naves_core::catalog::Family;
use naves_core::features::{Feature, Oneway};
use naves_core::netclean::bypass::drop_bypasses;
use naves_core::netclean::carriageway::merge_carriageways;
use naves_core::netclean::island::collapse_islands;
use naves_core::netclean::square::square_joins;
use naves_core::netclean::{components, merge_staggered};
use naves_core::roadnet::{RoadGraph, build_graph};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

const CELL_M: f64 = 4.0;
const DETOUR_M: f64 = 20.0;
const EPS: f64 = 1e-6;

fn width(family: Family) -> f64 {
    family.width_m()
}

// ----- generator -----

/// splitmix64: a small deterministic generator for building one graph from one seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "53 bits")]
        let v = (self.next() >> 11) as f64 / (1_u64 << 53) as f64;
        v
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
    }
}

const FAMILIES: [Family; 6] = [
    Family::Asf1,
    Family::Asf2,
    Family::City,
    Family::Asf3,
    Family::Grav,
    Family::Mud,
];

struct Builder {
    rng: Rng,
    way: i64,
    node: i64,
    features: Vec<Feature>,
}

impl Builder {
    fn family(&mut self) -> Family {
        FAMILIES[self.rng.below(FAMILIES.len())]
    }
    fn fresh_node(&mut self) -> i64 {
        self.node += 1;
        self.node
    }
    fn add(&mut self, family: Family, oneway: Oneway, nodes: &[i64], points: &[(f64, f64)]) {
        self.way += 1;
        self.features.push(road_with(
            self.way, family, oneway, false, false, nodes, points,
        ));
    }
}

/// With `crossovers`, a road between the two carriageways of a pair at some columns (a cross road that goes through
/// the pair); the islands step finds islands between such roads, which the carriageway step would have merged first,
/// so only the carriageway step gets them.
///
/// A grid of 3 to 5 by 3 to 5 nodes 60 m apart, each edge present with probability 0.8, up to four islands (a
/// triangle or a lens) planted at random junctions, up to two grid rows doubled into a one-way pair; in the order
/// of the construction.
fn build_features(seed: u64, crossovers: bool) -> Vec<Feature> {
    let mut b = Builder {
        rng: Rng(seed),
        way: 0,
        node: 10_000,
        features: Vec::new(),
    };
    let (w, h) = (3 + b.rng.below(3), 3 + b.rng.below(3));
    let grid_id = |i: usize, j: usize| 100 + i64::try_from(j * 10 + i).unwrap_or(0);
    let mut doubled: BTreeSet<usize> = BTreeSet::new();
    for _ in 0..b.rng.below(3) {
        doubled.insert(b.rng.below(h));
    }
    let half: BTreeMap<usize, f64> = doubled
        .iter()
        .map(|&j| (j, b.rng.range(4.0, 10.0) / 2.0))
        .collect();
    #[expect(clippy::cast_precision_loss, reason = "tiny")]
    let pos = |i: usize, j: usize| {
        (
            200.0 + 60.0 * i as f64,
            200.0 + 60.0 * j as f64 + half.get(&j).copied().unwrap_or(0.0),
        )
    };
    for j in 0..h {
        for i in 0..w {
            if i + 1 < w && !doubled.contains(&j) && b.rng.unit() < 0.8 {
                let f = b.family();
                b.add(
                    f,
                    Oneway::No,
                    &[grid_id(i, j), grid_id(i + 1, j)],
                    &[pos(i, j), pos(i + 1, j)],
                );
            }
            if j + 1 < h && b.rng.unit() < 0.8 {
                let f = b.family();
                b.add(
                    f,
                    Oneway::No,
                    &[grid_id(i, j), grid_id(i, j + 1)],
                    &[pos(i, j), pos(i, j + 1)],
                );
            }
        }
    }
    for (&j, &hh) in &half {
        // side A is the grid row moved up (its nodes are the grid nodes); side B runs the other way, hh * 2 below
        let f = b.family();
        let a_nodes: Vec<i64> = (0..w).map(|i| grid_id(i, j)).collect();
        let a_pts: Vec<(f64, f64)> = (0..w).map(|i| pos(i, j)).collect();
        let b_nodes: Vec<i64> = (0..w).map(|_| b.fresh_node()).collect();
        // (with crossovers the nodes of side B between the ends lie up to 8 m along the road from those of side A, so
        // that a cross road between them is oblique; the numbers are drawn either way)
        let shifts: Vec<f64> = (0..w).map(|_| b.rng.range(-8.0, 8.0)).collect();
        let b_pts: Vec<(f64, f64)> = a_pts
            .iter()
            .enumerate()
            .map(|(k, p)| {
                let shift = if crossovers && k > 0 && k + 1 < w {
                    shifts[k]
                } else {
                    0.0
                };
                (p.0 + shift, p.1 - 2.0 * hh)
            })
            .collect();
        // two ways each so that the middle nodes are ends of stretches where a column meets side A
        for k in 0..w - 1 {
            b.add(f, Oneway::Forward, &a_nodes[k..=k + 1], &a_pts[k..=k + 1]);
            let (n, p) = ([b_nodes[k + 1], b_nodes[k]], [b_pts[k + 1], b_pts[k]]);
            b.add(f, Oneway::Forward, &n, &p);
        }
        // a cross road through the pair: its piece between the two sides at some interior columns
        for k in 1..w - 1 {
            // (the numbers are drawn either way, so that the rest of the graph is the same with and without)
            let take = b.rng.unit() < 0.5;
            let c = b.family();
            if take && crossovers {
                b.add(
                    c,
                    Oneway::No,
                    &[a_nodes[k], b_nodes[k]],
                    &[a_pts[k], b_pts[k]],
                );
            }
        }
        let e = b.family();
        b.add(
            e,
            Oneway::No,
            &[a_nodes[0], b_nodes[0]],
            &[a_pts[0], b_pts[0]],
        );
        b.add(
            e,
            Oneway::No,
            &[a_nodes[w - 1], b_nodes[w - 1]],
            &[a_pts[w - 1], b_pts[w - 1]],
        );
    }
    // each planted place has its own junction: two places on one junction overlap, and a second run of a step
    // then legitimately finds what the first run refused because of the other place
    let mut planted: BTreeSet<(usize, usize)> = BTreeSet::new();
    for _ in 0..b.rng.below(5) {
        let (i, j) = (b.rng.below(w), b.rng.below(h));
        // (not on a doubled row: the merge of the pair moves that junction, which can turn an island there into a
        // pair for a second run; see the report of this test)
        if doubled.contains(&j) || !planted.insert((i, j)) {
            continue;
        }
        let (n0, p0) = (grid_id(i, j), pos(i, j));
        let angle = b.rng.range(10.0_f64, 80.0).to_radians();
        let dir = (angle.cos(), angle.sin());
        let at = |d: f64, side: f64| {
            (
                p0.0 + dir.0 * d - dir.1 * side,
                p0.1 + dir.1 * d + dir.0 * side,
            )
        };
        let f = b.family();
        let kind = b.rng.below(3);
        if kind == 2 {
            // a through road with two side roads 7 to 12 m apart on opposite sides (staggered junctions)
            let (s1, gap) = (b.rng.range(20.0, 30.0), b.rng.range(7.0, 12.0));
            let (t, n1, n2, n3, e1) = (
                b.fresh_node(),
                b.fresh_node(),
                b.fresh_node(),
                b.fresh_node(),
                b.fresh_node(),
            );
            let g = b.family();
            b.add(f, Oneway::No, &[n0, n1], &[p0, at(s1, 0.0)]);
            b.add(f, Oneway::No, &[n1, n2], &[at(s1, 0.0), at(s1 + gap, 0.0)]);
            b.add(
                f,
                Oneway::No,
                &[n2, t],
                &[at(s1 + gap, 0.0), at(s1 + gap + 25.0, 0.0)],
            );
            b.add(g, Oneway::No, &[n1, n3], &[at(s1, 0.0), at(s1, 30.0)]);
            b.add(
                g,
                Oneway::No,
                &[n2, e1],
                &[at(s1 + gap, 0.0), at(s1 + gap, -30.0)],
            );
        } else if kind == 0 {
            // a triangle with legs of 5 to 15 m, its two other corners leading on
            let l = b.rng.range(5.0, 15.0);
            let (p, q) = (at(l, 0.0), at(l * 0.5, l * 0.87));
            let (np, nq, ep, eq) = (
                b.fresh_node(),
                b.fresh_node(),
                b.fresh_node(),
                b.fresh_node(),
            );
            b.add(f, Oneway::No, &[n0, np], &[p0, p]);
            b.add(f, Oneway::No, &[np, nq], &[p, q]);
            b.add(f, Oneway::No, &[nq, n0], &[q, p0]);
            b.add(f, Oneway::No, &[np, ep], &[p, at(l + 30.0, 0.0)]);
            b.add(f, Oneway::No, &[nq, eq], &[q, at(l * 0.5, l * 0.87 + 30.0)]);
        } else {
            // a lens of 20 to 60 m and 2 to 6 m: one road drawn as two one-way ways around an island
            let (d, bulge) = (b.rng.range(20.0, 60.0), b.rng.range(2.0, 6.0));
            let (m, ne) = (b.fresh_node(), b.fresh_node());
            let (ma, mb) = (b.fresh_node(), b.fresh_node());
            let (pm, pe) = (at(d, 0.0), at(d + 30.0, 0.0));
            b.add(
                f,
                Oneway::Forward,
                &[n0, ma, m],
                &[p0, at(d / 2.0, bulge), pm],
            );
            b.add(
                f,
                Oneway::Forward,
                &[m, mb, n0],
                &[pm, at(d / 2.0, -bulge), p0],
            );
            b.add(f, Oneway::No, &[m, ne], &[pm, pe]);
        }
    }
    // loops that leave a road and come back to it, on roads of their own far from the grid (drawn last, so that the
    // graph above is the same as without them)
    for k in 0..b.rng.below(3) {
        let lift = b.rng.range(10.0, 25.0);
        #[expect(clippy::cast_precision_loss, reason = "tiny")]
        let y = 2000.0 + 300.0 * k as f64;
        let ids: Vec<i64> = (0..5).map(|_| b.fresh_node()).collect();
        let (f, g) = (b.family(), b.family());
        let (p, q) = ((0.0, y), (30.0, y));
        b.add(
            f,
            Oneway::No,
            &[ids[0], ids[1], ids[2], ids[3]],
            &[(-50.0, y), p, q, (80.0, y)],
        );
        b.add(
            g,
            Oneway::No,
            &[ids[1], ids[4], ids[2]],
            &[p, (15.0, y + lift), q],
        );
    }
    b.features
}

/// The features in another order, by a key.
fn shuffled(features: &[Feature], key: u64) -> Vec<Feature> {
    let mut keyed: Vec<(u64, &Feature)> = features
        .iter()
        .map(|f| {
            let mut r = Rng(key
                ^ u64::try_from(f.way_id)
                    .unwrap_or(0)
                    .wrapping_mul(0x2545_F491_4F6C_DD1D));
            (r.next(), f)
        })
        .collect();
    keyed.sort_by_key(|(k, _)| *k);
    keyed.into_iter().map(|(_, f)| f.clone()).collect()
}

// ----- the steps, in one shape -----

/// What a step reports, in the terms the invariants need.
#[derive(Debug, Clone, PartialEq, Default)]
struct Outcome {
    /// The number of reports that made a change (collapsed, merged).
    reports: usize,
    /// The reports of the steps that must not find more on their own output (all but the carriageways of a chain).
    settled: usize,
    /// Stretch ids that may be gone.
    gone: BTreeSet<String>,
    /// Stretch ids that were part of a simplified place.
    place_ids: BTreeSet<String>,
    /// Nodes that may be gone (moved onto another, merged).
    consumed_nodes: BTreeSet<i64>,
    /// The debug form of the whole report, for comparing runs.
    text: String,
}

type Step = fn(&RoadGraph) -> (RoadGraph, Outcome);

fn step_islands(g: &RoadGraph) -> (RoadGraph, Outcome) {
    let (out, done, kept) = collapse_islands(g, &width);
    let mut o = Outcome {
        reports: done.len(),
        settled: done.len(),
        text: format!("{done:?}{kept:?}"),
        ..Outcome::default()
    };
    for c in &done {
        o.gone.extend(c.dropped.iter().cloned());
        o.place_ids.extend(c.dropped.iter().cloned());
        o.place_ids.extend(c.spine.iter().cloned());
        o.consumed_nodes.extend(c.moved.iter().map(|m| m.node));
        // a road between the carriageways of a pair (a crossover) that goes with the island it bounds may have been
        // the short way between its two end nodes: the report names the road, so it pays for that way
        for s in g.stretches.iter().filter(|s| c.dropped.contains(&s.id)) {
            o.consumed_nodes.extend([s.start, s.end]);
        }
    }
    (out, o)
}

fn step_carriageways(g: &RoadGraph) -> (RoadGraph, Outcome) {
    let (out, done, kept) = merge_carriageways(g, &width, CELL_M);
    let mut o = Outcome {
        reports: done.len(),
        settled: done.len(),
        text: format!("{done:?}{kept:?}"),
        ..Outcome::default()
    };
    for m in &done {
        // the pieces of cross roads between the carriageways that went are in the report too
        o.gone
            .extend(m.a.iter().chain(&m.b).chain(&m.dropped).cloned());
        o.place_ids
            .extend(m.a.iter().chain(&m.b).chain(&m.dropped).cloned());
        // the nodes of the dropped sides are consumed by the pair report
        for s in g
            .stretches
            .iter()
            .filter(|s| m.a.contains(&s.id) || m.b.contains(&s.id))
        {
            o.consumed_nodes.extend([s.start, s.end]);
        }
    }
    (out, o)
}

fn step_bypasses(g: &RoadGraph) -> (RoadGraph, Outcome) {
    let (out, done, kept) = drop_bypasses(g, &BTreeSet::new());
    let mut o = Outcome {
        reports: done.len(),
        settled: done.len(),
        text: format!("{done:?}{kept:?}"),
        ..Outcome::default()
    };
    for d in &done {
        o.gone.extend(d.dropped.iter().cloned());
        o.place_ids.extend(d.dropped.iter().cloned());
        // the nodes inside the chain go; the road that stays keeps its nodes, and the report pays for the rest
        for s in g.stretches.iter().filter(|s| d.dropped.contains(&s.id)) {
            o.consumed_nodes.extend([s.start, s.end]);
        }
    }
    (out, o)
}

fn step_staggered(g: &RoadGraph) -> (RoadGraph, Outcome) {
    let (out, done, kept) = merge_staggered(g);
    let mut o = Outcome {
        reports: done.len(),
        settled: done.len(),
        text: format!("{done:?}{kept:?}"),
        ..Outcome::default()
    };
    for m in &done {
        o.gone.extend(m.removed.iter().cloned());
        o.place_ids.extend(m.removed.iter().cloned());
        o.consumed_nodes.extend(m.merged.iter().copied());
    }
    (out, o)
}

fn step_square(g: &RoadGraph) -> (RoadGraph, Outcome) {
    let (out, done, kept) = square_joins(g, &|_| Some(10.0));
    let mut o = Outcome {
        reports: done.len(),
        settled: done.len(),
        text: format!("{done:?}{kept:?}"),
        ..Outcome::default()
    };
    // no stretch goes and no node is dropped, but the junction slides along the through road: the stretches of
    // the join and their end nodes are the place, and the way between them may grow by what the report says
    for j in &done {
        for s in g
            .stretches
            .iter()
            .filter(|s| s.id == j.stretch || s.id == j.onto)
        {
            o.place_ids.insert(s.id.clone());
            o.consumed_nodes.extend([s.start, s.end]);
        }
    }
    (out, o)
}

/// The clean-up's order: carriageways, islands, bypasses, staggered junctions. (The square joins run after the clean-up, in
/// the export, and are checked on their own: squaring can make a small face that the island step would collapse
/// on a later build, so the chain's second run is not settled with it in.)
fn step_all(g: &RoadGraph) -> (RoadGraph, Outcome) {
    let (g1, o1) = step_carriageways(g);
    let (g2, o2) = step_islands(&g1);
    let (g2b, ob) = step_bypasses(&g2);
    let (g3, o3) = step_staggered(&g2b);
    // each step is checked on its own in the other properties; here the chain as a whole
    let mut o = Outcome {
        reports: o1.reports + o2.reports + ob.reports + o3.reports,
        // Islands collapsed by the second step can make a pair of carriageways findable that the first step did not see
        // (a lens at the end of a pair), so a second run of the chain may merge a pair; it finds no island and no
        // staggered junction.
        settled: o2.reports + ob.reports + o3.reports,
        text: format!("{}|{}|{}|{}", o1.text, o2.text, ob.text, o3.text),
        ..Outcome::default()
    };
    for part in [&o1, &o2, &ob, &o3] {
        o.gone.extend(part.gone.iter().cloned());
        o.place_ids.extend(part.place_ids.iter().cloned());
        o.consumed_nodes.extend(part.consumed_nodes.iter().copied());
    }
    (g3, o)
}

const STEPS: [(&str, Step, bool); 6] = [
    ("islands", step_islands, false),
    ("bypasses", step_bypasses, false),
    ("carriageways", step_carriageways, true),
    ("staggered", step_staggered, false),
    ("square", step_square, false),
    ("all", step_all, false),
];

// ----- the checks -----

fn nodes_of(g: &RoadGraph) -> BTreeMap<i64, (f64, f64)> {
    let mut m = BTreeMap::new();
    for s in &g.stretches {
        if let (Some(&a), Some(&b)) = (s.points.first(), s.points.last()) {
            m.insert(s.start, a);
            m.insert(s.end, b);
        }
    }
    m
}

fn length(points: &[(f64, f64)]) -> f64 {
    points
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum()
}

/// Shortest ways (along stretch lengths) from `from` to every node.
fn dijkstra(g: &RoadGraph, from: i64) -> BTreeMap<i64, f64> {
    let mut dist: BTreeMap<i64, f64> = BTreeMap::from([(from, 0.0)]);
    let edges: Vec<(i64, i64, f64)> = g
        .stretches
        .iter()
        .map(|s| (s.start, s.end, length(&s.points)))
        .collect();
    loop {
        let mut changed = false;
        for &(a, b, l) in &edges {
            for (x, y) in [(a, b), (b, a)] {
                if let Some(&dx) = dist.get(&x) {
                    let nd = dx + l;
                    if dist.get(&y).is_none_or(|&dy| nd < dy - 1e-12) {
                        dist.insert(y, nd);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return dist;
        }
    }
}

/// The pairs of stretches between the same two nodes that lie on one line (every point of each within half a metre
/// of the other).
fn coincident(g: &RoadGraph) -> BTreeSet<(String, String)> {
    let near = |a: &[(f64, f64)], b: &[(f64, f64)]| {
        a.iter().all(|&p| {
            b.windows(2).any(|w| {
                let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 {
                    (((p.0 - w[0].0) * dx + (p.1 - w[0].1) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (p.0 - w[0].0 - t * dx).hypot(p.1 - w[0].1 - t * dy) < 0.5
            })
        })
    };
    let mut found = BTreeSet::new();
    for (i, a) in g.stretches.iter().enumerate() {
        for b in g.stretches.iter().skip(i + 1) {
            let nodes = |s: &naves_core::roadnet::Stretch| (s.start.min(s.end), s.start.max(s.end));
            if nodes(a) == nodes(b) && near(&a.points, &b.points) && near(&b.points, &a.points) {
                found.insert((a.id.clone(), b.id.clone()));
            }
        }
    }
    found
}

fn check(
    name: &str,
    before: &RoadGraph,
    after: &RoadGraph,
    o: &Outcome,
    samples: &[(usize, usize)],
) -> Result<(), TestCaseError> {
    prop_assert!(
        components(after) <= components(before),
        "{name}: components grew {} -> {}",
        components(before),
        components(after)
    );
    // no two stretches have one id, and none lies on another between the same two nodes
    let mut ids: Vec<&str> = after.stretches.iter().map(|s| s.id.as_str()).collect();
    let total = ids.len();
    ids.sort_unstable();
    ids.dedup();
    prop_assert_eq!(ids.len(), total, "{}: two stretches have one id", name);
    let fresh = |g: &RoadGraph| coincident(g);
    let (then, now) = (fresh(before), fresh(after));
    prop_assert!(
        now.iter().all(|pair| then.contains(pair)),
        "{name}: stretches lie on each other: {now:?} (before: {then:?})"
    );
    let (nb, na) = (nodes_of(before), nodes_of(after));
    // every node that had an arm outside every simplified place is still a node, or consumed by a report
    for &n in nb.keys() {
        let outside = before
            .stretches
            .iter()
            .any(|s| (s.start == n || s.end == n) && !o.place_ids.contains(&s.id));
        prop_assert!(
            !outside || na.contains_key(&n) || o.consumed_nodes.contains(&n),
            "{name}: node {n} is gone without a report"
        );
    }
    // every id that is gone is reported or continues as `<id>/<word><n>`
    let after_ids: BTreeSet<&str> = after.stretches.iter().map(|s| s.id.as_str()).collect();
    for s in &before.stretches {
        let prefix = format!("{}/", s.id);
        prop_assert!(
            after_ids.contains(s.id.as_str())
                || o.gone.contains(&s.id)
                || after_ids.iter().any(|a| a.starts_with(&prefix)),
            "{name}: stretch {} is gone without a report",
            s.id
        );
    }
    for s in &after.stretches {
        prop_assert!(
            s.points.len() >= 2,
            "{name}: {} has {} points",
            s.id,
            s.points.len()
        );
        prop_assert!(
            s.points.iter().all(|p| p.0.is_finite() && p.1.is_finite()),
            "{name}: {} has a non-finite point",
            s.id
        );
    }
    // the way between surviving nodes grows by at most the move limit per place
    // (a node a report names as consumed, merged or moved is no survivor even where its id stays: its roads were
    // re-attached, and the report is what pays for the way that changed)
    let survivors: Vec<i64> = nb
        .keys()
        .filter(|n| na.contains_key(n) && !o.consumed_nodes.contains(n))
        .copied()
        .collect();
    if survivors.len() >= 2 {
        #[expect(clippy::cast_precision_loss, reason = "tiny")]
        let allowed = DETOUR_M * o.reports as f64 + EPS;
        for &(x, y) in samples {
            let (a, b) = (
                survivors[x % survivors.len()],
                survivors[y % survivors.len()],
            );
            let d0 = dijkstra(before, a);
            let (Some(&d_before), d1) = (d0.get(&b), dijkstra(after, a)) else {
                continue;
            };
            let d_after = d1.get(&b).copied();
            prop_assert!(
                d_after.is_some_and(|d| d <= d_before + allowed),
                "{name}: {a} -> {b}: {d_before} before, {d_after:?} after, {} reports",
                o.reports
            );
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(Config {
        cases: 1500,
        rng_seed: RngSeed::Fixed(0x99),
        ..Config::default()
    })]

    #[test]
    fn the_simplification_keeps_reach_ids_and_order(
        seed in any::<u64>(),
        key in any::<u64>(),
        samples in proptest::collection::vec((0_usize..1000, 0_usize..1000), 10),
    ) {
        for (name, step, crossovers) in STEPS {
            let features = build_features(seed, crossovers);
            let before = build_graph(&features);
            let other = build_graph(&shuffled(&features, key));
            // (build_graph puts its stretches in the order of their ids, so the steps get one input either way)
            prop_assert_eq!(&before, &other, "build_graph depends on the order");
            let (after, o) = step(&before);
            check(name, &before, &after, &o, &samples)?;
            // the same features in another order: the same graph and the same reports
            let (after2, o2) = step(&other);
            prop_assert_eq!(&after, &after2, "{}: the graph depends on the order", name);
            prop_assert_eq!(&o.text, &o2.text, "{}: the reports depend on the order", name);
            // the step on its own output reports nothing collapsed or merged
            let (after_again, again) = step(&after);
            prop_assert_eq!(again.settled, 0, "{}: a second run still changes: {}", name, again.text);
            // and then it leaves the graph as it is
            if again.reports == 0 {
                prop_assert_eq!(&after_again, &after, "{}: a second run changed the graph", name);
            }
        }
    }
}
