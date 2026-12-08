// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Step 1 of the road simplification, the finding half: the two one-way carriageways of one divided road (see
//! `docs/superpowers/specs/2026-12-08-road-simplification-design.md`, "Step 1: two carriageways become one road").
//!
//! A pair is two sets of stretches, one per carriageway, that run against each other at a short distance for a
//! while. [`carriageway_pairs`] only finds them; the merge is the next step.

use std::collections::{BTreeMap, BTreeSet};

use super::sidepath::{side_of, tangent_at};
use crate::catalog::Family;
use crate::roadnet::{KeptPiece, RoadGraph, Stretch, chains, nearest_hit_within, samples};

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
                    && by_index
                        .get(j)
                        .is_some_and(|o| o.family == own.family && o.layer == own.layer)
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
