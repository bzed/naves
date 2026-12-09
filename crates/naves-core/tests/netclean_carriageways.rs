// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Finding the two one-way carriageways of one divided road.

mod common;

use common::{deck_road, ring_road, road_of, road_on_layer, road_with};
use naves_core::catalog::Family;
use naves_core::features::{Feature, Oneway};
use naves_core::netclean::carriageway::{
    CarriagewayPair, KeptCarriageways, MergedCarriageways, carriageway_pairs, merge_carriageways,
    twin_decks,
};
use naves_core::netclean::components;
use naves_core::roadnet::{RoadGraph, Stretch, build_graph};

fn width(family: Family) -> f64 {
    match family {
        Family::Asf1 => 12.0,
        _ => 8.0,
    }
}

/// One road of 200 m (or `len`) along x at `y = apart / 2` and a second at `y = -apart / 2`, each made of two ways
/// with a node at the middle where a short side road leaves (so that the node stays the end of a stretch). The
/// first is drawn from x = 0 to `len`; the second is drawn the other way round if `against`.
fn dual_with(
    apart: f64,
    len: f64,
    directions: (Oneway, Oneway),
    against: bool,
    family_b: Family,
    layer_b: i8,
) -> Vec<Feature> {
    let (h, f, mid) = (apart / 2.0, Family::Asf1, len / 2.0);
    let (nodes, pts): ([i64; 3], [(f64, f64); 3]) = if against {
        ([6, 5, 4], [(len, -h), (mid, -h), (0.0, -h)])
    } else {
        ([4, 5, 6], [(0.0, -h), (mid, -h), (len, -h)])
    };
    vec![
        road_on_layer(1, f, directions.0, 0, &[1, 2], &[(0.0, h), (mid, h)]),
        road_on_layer(2, f, directions.0, 0, &[2, 3], &[(mid, h), (len, h)]),
        road_on_layer(3, family_b, directions.1, layer_b, &nodes[..2], &pts[..2]),
        road_on_layer(4, family_b, directions.1, layer_b, &nodes[1..], &pts[1..]),
        road_of(Family::Asf3, 5, &[2, 7], &[(mid, h), (mid, h + 20.0)]),
        road_of(Family::Asf3, 6, &[5, 8], &[(mid, -h), (mid, -h - 20.0)]),
    ]
}

const FWD: (Oneway, Oneway) = (Oneway::Forward, Oneway::Forward);

fn dual(apart: f64) -> Vec<Feature> {
    dual_with(apart, 200.0, FWD, true, Family::Asf1, 0)
}

fn pairs(features: &[Feature]) -> Vec<CarriagewayPair> {
    carriageway_pairs(&build_graph(features), &width, 4.0)
}

#[test]
fn two_roads_against_each_other_are_a_pair() {
    let found = pairs(&dual(6.0));
    assert_eq!(found.len(), 1, "{found:?}");
    let p = &found[0];
    assert!((p.run_m - 200.0).abs() <= 2.0, "{p:?}");
    assert!((p.max_apart_m - 6.0).abs() <= 0.1, "{p:?}");
    assert!(p.disturbs);
    assert_eq!(p.a.len(), 2, "{p:?}");
    assert_eq!(p.b.len(), 2, "{p:?}");
}

#[test]
fn a_wide_median_does_not_disturb() {
    let found = pairs(&dual(18.0));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].disturbs);
}

#[test]
fn too_far_apart_is_no_pair() {
    assert_eq!(pairs(&dual(30.0)), Vec::new());
}

#[test]
fn the_same_direction_is_no_pair() {
    let f = dual_with(6.0, 200.0, FWD, false, Family::Asf1, 0);
    assert_eq!(pairs(&f), Vec::new());
}

#[test]
fn roads_without_a_direction_are_no_pair() {
    let f = dual_with(6.0, 200.0, (Oneway::No, Oneway::No), true, Family::Asf1, 0);
    assert_eq!(pairs(&f), Vec::new());
}

#[test]
fn a_short_split_is_no_pair() {
    let f = dual_with(6.0, 20.0, FWD, true, Family::Asf1, 0);
    assert_eq!(pairs(&f), Vec::new());
}

#[test]
fn different_families_and_layers_are_no_pair() {
    let f = dual_with(6.0, 200.0, FWD, true, Family::Asf2, 0);
    assert_eq!(pairs(&f), Vec::new());
    let f = dual_with(6.0, 200.0, FWD, true, Family::Asf1, 1);
    assert_eq!(pairs(&f), Vec::new());
}

// ---- the merge ----

fn merged(features: &[Feature]) -> (RoadGraph, Vec<MergedCarriageways>, Vec<KeptCarriageways>) {
    merge_carriageways(&build_graph(features), &width, 4.0)
}

/// How the right-hand ends of `closed_dual` finish.
#[derive(Clone, Copy)]
enum Right {
    /// Both carriageways meet in a node at (220, 0) with a road going on.
    Tip,
    /// Both end at the edge of the map in nodes with negative ids.
    Cuts,
    /// Both end at (200, 3) and (200, -3) on a road along x = 200.
    Third,
}

/// The end node of the upper carriageway, the start node of the lower and the points they add.
type Ends = (i64, i64, Vec<(f64, f64)>, Vec<(f64, f64)>);

/// `dual(apart)` with its ends meeting in a node at (-20, 0) (a road goes on from it) and the right-hand end of
/// `right`; every road of `sides` is added (they keep the nodes 2 and 5 at x = 100 as stretch ends).
fn closed_dual(apart: f64, right: Right, sides: Vec<Feature>) -> Vec<Feature> {
    let h = apart / 2.0;
    let f = Family::Asf1;
    let (a_end, b_start, a_tail, b_head): Ends = match right {
        Right::Tip => (101, 101, vec![(220.0, 0.0)], vec![(220.0, 0.0)]),
        Right::Cuts => (-1, -2, Vec::new(), Vec::new()),
        Right::Third => (201, 202, Vec::new(), Vec::new()),
    };
    let mut a2 = vec![(100.0, h), (200.0, h)];
    a2.extend(a_tail);
    let mut b1 = b_head;
    b1.extend([(200.0, -h), (100.0, -h)]);
    let mut out = vec![
        road_on_layer(
            1,
            f,
            Oneway::Forward,
            0,
            &nodes_of(1, 100, 2, 3),
            &[(-20.0, 0.0), (0.0, h), (100.0, h)],
        ),
        road_on_layer(
            2,
            f,
            Oneway::Forward,
            0,
            &nodes_of(2, 2, a_end, a2.len()),
            &a2,
        ),
        road_on_layer(
            3,
            f,
            Oneway::Forward,
            0,
            &nodes_of(3, b_start, 5, b1.len()),
            &b1,
        ),
        road_on_layer(
            4,
            f,
            Oneway::Forward,
            0,
            &nodes_of(4, 5, 100, 3),
            &[(100.0, -h), (0.0, -h), (-20.0, 0.0)],
        ),
        road_of(Family::Asf3, 7, &[100, 102], &[(-20.0, 0.0), (-80.0, 0.0)]),
    ];
    if matches!(right, Right::Tip) {
        out.push(road_of(
            Family::Asf3,
            8,
            &[101, 103],
            &[(220.0, 0.0), (280.0, 0.0)],
        ));
    }
    if matches!(right, Right::Third) {
        out.push(road_of(
            Family::Asf3,
            9,
            &[203, 201, 202, 204],
            &[(200.0, 60.0), (200.0, h), (200.0, -h), (200.0, -60.0)],
        ));
    }
    out.extend(sides);
    out
}

/// One node id per point: `first`, interior ids made from the way, `last`.
fn nodes_of(way: i64, first: i64, last: i64, count: usize) -> Vec<i64> {
    let mut v = vec![first];
    v.extend((1..count.saturating_sub(1)).map(|i| way * 1000 + i64::try_from(i).unwrap_or(0)));
    v.push(last);
    v
}

fn stubs(h: f64) -> Vec<Feature> {
    vec![
        road_of(Family::Asf3, 5, &[2, 7], &[(100.0, h), (100.0, h + 20.0)]),
        road_of(Family::Asf3, 6, &[5, 8], &[(100.0, -h), (100.0, -h - 20.0)]),
    ]
}

fn length_of(points: &[(f64, f64)]) -> f64 {
    points
        .windows(2)
        .filter_map(|w| Some((w.get(1)?.0 - w.first()?.0).hypot(w.get(1)?.1 - w.first()?.1)))
        .sum()
}

fn node_arms(graph: &RoadGraph) -> std::collections::BTreeMap<i64, usize> {
    let mut arms = std::collections::BTreeMap::new();
    for s in &graph.stretches {
        *arms.entry(s.start).or_default() += 1;
        *arms.entry(s.end).or_default() += 1;
    }
    arms
}

fn point_of(graph: &RoadGraph, node: i64) -> (f64, f64) {
    graph
        .stretches
        .iter()
        .find_map(|s| {
            if s.start == node {
                s.points.first().copied()
            } else if s.end == node {
                s.points.last().copied()
            } else {
                None
            }
        })
        .unwrap_or_default()
}

#[test]
fn a_pair_becomes_one_road_in_the_middle() {
    let input = build_graph(&closed_dual(6.0, Right::Tip, stubs(3.0)));
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert_eq!((done.len(), kept.len()), (1, 0), "{done:?} {kept:?}");
    let m = &done[0];
    assert!((m.moved_m - 3.0).abs() <= 0.1, "{m:?}");
    assert_ne!(m.into.len(), 0);
    for id in m.a.iter().chain(&m.b) {
        assert!(g.stretches.iter().all(|s| &s.id != id), "{id} is left");
    }
    for s in g.stretches.iter().filter(|s| m.into.contains(&s.id)) {
        assert_eq!(s.oneway, Oneway::No);
        assert!(s.id.contains("/pair"), "{}", s.id);
        for p in s.points.iter().filter(|p| p.0 > 10.0 && p.0 < 190.0) {
            assert!(p.1.abs() < 0.05, "{p:?}");
        }
    }
    assert_eq!(components(&g), 1);
}

#[test]
fn side_roads_from_both_sides_meet_in_one_crossing() {
    let sides = vec![
        road_of(Family::Asf3, 5, &[9, 2], &[(100.0, 40.0), (100.0, 3.0)]),
        road_of(Family::Asf3, 6, &[10, 5], &[(100.0, -40.0), (100.0, -3.0)]),
    ];
    let (g, done, _) = merged(&closed_dual(6.0, Right::Tip, sides));
    assert_eq!(done.len(), 1);
    let crossing: Vec<i64> = node_arms(&g)
        .into_iter()
        .filter(|&(n, arms)| {
            let p = point_of(&g, n);
            arms == 4 && (p.0 - 100.0).abs() < 0.5
        })
        .map(|(n, _)| n)
        .collect();
    assert_eq!(crossing.len(), 1, "{:?}", node_arms(&g));
    let p = point_of(&g, crossing[0]);
    assert!((p.0 - 100.0).abs() <= 0.1 && p.1.abs() <= 0.1, "{p:?}");
}

#[test]
fn the_piece_of_a_cross_road_between_the_carriageways_goes() {
    let sides = vec![road_of(
        Family::Asf3,
        5,
        &[9, 2, 5, 10],
        &[(100.0, 40.0), (100.0, 3.0), (100.0, -3.0), (100.0, -40.0)],
    )];
    let (g, done, _) = merged(&closed_dual(6.0, Right::Tip, sides));
    assert_eq!(done.len(), 1);
    // the piece that went is in the report
    assert_eq!(done[0].dropped, vec!["5:2-5".to_string()], "{:?}", done[0]);
    assert!(g.stretches.iter().all(|s| s.id != "5:2-5"));
    let crossing: Vec<usize> = node_arms(&g)
        .into_values()
        .filter(|&arms| arms == 4)
        .collect();
    assert_eq!(crossing.len(), 1, "{:?}", node_arms(&g));
    for s in &g.stretches {
        assert!(
            length_of(&s.points) > 7.0,
            "{} is {} m",
            s.id,
            length_of(&s.points)
        );
    }
}

#[test]
fn a_pair_that_keeps_its_distance_stays() {
    let input = build_graph(&dual(18.0));
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert_eq!(g, input);
    assert!(done.is_empty() && kept.is_empty());
}

/// A divided road of 200 m: the carriageways are `road` apart outside x = 60 to 140 and `deck` apart inside it
/// (bends between 10 and 60 and between 140 and 190); each is cut into ways at the ends of its deck range
/// (`decks.0` for the upper carriageway, `decks.1` for the lower, the one drawn against), which is a bridge or a
/// tunnel on `layers.0` and `layers.1`.
/// The x range of a deck, if there is one.
type Span = Option<(f64, f64)>;

fn decks(
    road: f64,
    deck: f64,
    ranges: (Span, Span),
    layers: (i8, i8),
    tunnel: bool,
) -> Vec<Feature> {
    let half = |x: f64| {
        let t = if x <= 10.0 || x >= 190.0 {
            0.0
        } else if x < 60.0 {
            (x - 10.0) / 50.0
        } else if x <= 140.0 {
            1.0
        } else {
            (190.0 - x) / 50.0
        };
        f64::midpoint(road, (deck - road) * t)
    };
    let side = |sign: f64, base: i64, way0: i64, range: Option<(f64, f64)>, layer: i8| {
        let mut cuts = vec![0.0, 200.0];
        if let Some((lo, hi)) = range {
            cuts.extend([lo, hi]);
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        let mut ways = Vec::new();
        for (k, w) in cuts.windows(2).enumerate() {
            let [x0, x1] = *w else { continue };
            let mut xs = vec![x0];
            xs.extend(
                [10.0, 60.0, 140.0, 190.0]
                    .into_iter()
                    .filter(|x| *x > x0 && *x < x1),
            );
            xs.push(x1);
            let pts: Vec<(f64, f64)> = xs.iter().map(|&x| (x, sign * half(x))).collect();
            let is_deck = range.is_some_and(|(lo, hi)| x0 >= lo && x1 <= hi);
            let node = |i: usize| base + i64::try_from(i).unwrap_or(0);
            let way = way0 + i64::try_from(k).unwrap_or(0);
            let mut nodes = nodes_of(way, node(k), node(k + 1), pts.len());
            let mut pts = pts;
            if sign < 0.0 {
                pts.reverse();
                nodes.reverse();
            }
            ways.push(if is_deck {
                deck_road(
                    way,
                    Family::Asf1,
                    Oneway::Forward,
                    tunnel,
                    layer,
                    &nodes,
                    &pts,
                )
            } else {
                road_on_layer(way, Family::Asf1, Oneway::Forward, 0, &nodes, &pts)
            });
        }
        ways
    };
    let mut out = side(1.0, 10, 10, ranges.0, layers.0);
    out.extend(side(-1.0, 30, 30, ranges.1, layers.1));
    out
}

fn kept_reason(features: &[Feature]) -> (bool, Vec<&'static str>) {
    let input = build_graph(features);
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert!(done.is_empty(), "{done:?}");
    (g == input, kept.iter().map(|k| k.reason).collect())
}

#[test]
fn a_bridge_on_one_side_keeps_the_pair() {
    let f = decks(6.0, 6.0, (None, Some((0.0, 200.0))), (0, 0), false);
    assert_eq!(kept_reason(&f), (true, vec!["mixed_bridge"]));
}

#[test]
fn twin_bridges_become_one() {
    let deck = Some((60.0, 140.0));
    let features = decks(8.0, 8.0, (deck, deck), (1, 1), false);
    let input = build_graph(&features);
    let bridges: Vec<&Stretch> = input.stretches.iter().filter(|s| s.bridge).collect();
    assert_eq!(bridges.len(), 2);
    assert!(twin_decks(bridges[0], bridges[1]));
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert_eq!((done.len(), kept.len()), (1, 0), "{kept:?}");
    let new: Vec<&Stretch> = g
        .stretches
        .iter()
        .filter(|s| done[0].into.contains(&s.id))
        .collect();
    let (bridge, plain): (Vec<&Stretch>, Vec<&Stretch>) = new.into_iter().partition(|s| s.bridge);
    assert!(!bridge.is_empty() && !plain.is_empty());
    let xs: Vec<f64> = bridge
        .iter()
        .flat_map(|s| s.points.iter().map(|p| p.0))
        .collect();
    let lo = xs.iter().copied().fold(f64::MAX, f64::min);
    let hi = xs.iter().copied().fold(f64::MIN, f64::max);
    assert!(
        (lo - 60.0).abs() <= 1.0 && (hi - 140.0).abs() <= 1.0,
        "{lo} {hi}"
    );
    assert!(bridge.iter().all(|s| s.layer == 1));
    assert!(plain.iter().all(|s| !s.bridge && !s.tunnel));
    assert_eq!(components(&g), 1);
}

#[test]
fn bridges_18_m_apart_are_never_one_bridge() {
    let deck = Some((60.0, 140.0));
    for apart in [18.0, 16.5] {
        let features = decks(6.0, apart, (deck, deck), (1, 1), false);
        assert_eq!(
            kept_reason(&features),
            (true, vec!["bridges_apart"]),
            "{apart}"
        );
        let input = build_graph(&features);
        let b: Vec<&Stretch> = input.stretches.iter().filter(|s| s.bridge).collect();
        assert!(!twin_decks(b[0], b[1]), "{apart}");
    }
}

/// Two decks (bridges or tunnels): the upper from x = `a.0` to `a.1` at y = 4 driving east, the lower from `b.0` to
/// `b.1` at y = `-lower` driving west, turned by `turn` degrees about its middle.
fn two_decks(
    a: (f64, f64),
    b: (f64, f64),
    lower: f64,
    turn: f64,
    layers: (i8, i8),
    tunnel: bool,
) -> Vec<Feature> {
    let mid = f64::midpoint(b.0, b.1);
    let (s, c) = turn.to_radians().sin_cos();
    let rot = |x: f64| ((x - mid) * c + mid, (x - mid) * s - lower);
    vec![
        deck_road(
            1,
            Family::Asf1,
            Oneway::Forward,
            tunnel,
            layers.0,
            &[1, 2],
            &[(a.0, 4.0), (a.1, 4.0)],
        ),
        deck_road(
            2,
            Family::Asf1,
            Oneway::Forward,
            tunnel,
            layers.1,
            &[3, 4],
            &[rot(b.1), rot(b.0)],
        ),
    ]
}

fn twins(features: &[Feature]) -> bool {
    let g = build_graph(features);
    let d: Vec<&Stretch> = g
        .stretches
        .iter()
        .filter(|s| s.bridge || s.tunnel)
        .collect();
    assert_eq!(d.len(), 2);
    let [x, y] = d.as_slice() else { return false };
    twin_decks(x, y)
}

#[test]
fn bridges_at_an_angle_are_no_twins() {
    assert!(twins(&two_decks(
        (60.0, 140.0),
        (60.0, 140.0),
        4.0,
        0.0,
        (1, 1),
        false
    )));
    assert!(!twins(&two_decks(
        (60.0, 140.0),
        (60.0, 140.0),
        4.0,
        20.0,
        (1, 1),
        false
    )));
}

#[test]
fn a_bridge_behind_the_other_is_no_twin() {
    let at = |a, b| twins(&two_decks(a, b, 4.0, 0.0, (1, 1), false));
    assert!(!at((60.0, 100.0), (100.0, 140.0)));
    assert!(!at((60.0, 140.0), (90.0, 140.0)));
    assert!(at((60.0, 140.0), (70.0, 140.0)));
}

#[test]
fn bridges_on_different_layers_are_no_twins() {
    assert!(!twins(&two_decks(
        (60.0, 140.0),
        (60.0, 140.0),
        4.0,
        0.0,
        (1, 2),
        false
    )));
}

#[test]
fn twin_tunnels_follow_the_same_rule() {
    let at = |lower| {
        twins(&two_decks(
            (60.0, 140.0),
            (60.0, 140.0),
            lower,
            0.0,
            (1, 1),
            true,
        ))
    };
    assert!(at(4.0)); // 8 m apart
    assert!(!at(14.0)); // 18 m apart
}

#[test]
fn a_pair_cut_at_the_map_edge_ends_between_the_cuts() {
    let (g, done, _) = merged(&closed_dual(6.0, Right::Cuts, stubs(3.0)));
    assert_eq!(done.len(), 1);
    let ends: Vec<i64> = done[0]
        .into
        .iter()
        .filter_map(|id| g.stretches.iter().find(|s| &s.id == id))
        .flat_map(|s| [s.start, s.end])
        .filter(|n| *n < 0)
        .collect();
    assert_eq!(ends.len(), 1, "{ends:?}");
    let p = point_of(&g, ends[0]);
    assert!((p.0 - 200.0).abs() <= 0.1 && p.1.abs() <= 0.1, "{p:?}");
}

#[test]
fn a_pair_that_ends_on_a_third_road_ends_in_one_node() {
    let input = build_graph(&closed_dual(6.0, Right::Third, stubs(3.0)));
    let (g, done, _) = merge_carriageways(&input, &width, 4.0);
    assert_eq!(done.len(), 1);
    let ends: Vec<i64> = done[0]
        .into
        .iter()
        .filter_map(|id| g.stretches.iter().find(|s| &s.id == id))
        .flat_map(|s| [s.start, s.end])
        .filter(|n| [201, 202].contains(n))
        .collect();
    assert_eq!(ends.len(), 1, "{ends:?}");
    let third = |graph: &RoadGraph| -> Vec<Vec<(f64, f64)>> {
        graph
            .stretches
            .iter()
            .filter(|s| s.id.starts_with("9:"))
            .map(|s| s.points.clone())
            .collect()
    };
    assert_eq!(third(&g), third(&input));
}

#[test]
fn a_held_carriageway_keeps_the_pair() {
    let mut f = closed_dual(6.0, Right::Tip, Vec::new());
    f.push(road_with(
        5,
        Family::Asf3,
        Oneway::No,
        false,
        true,
        &[2, 7],
        &[(100.0, 3.0), (100.0, 23.0)],
    ));
    f.push(road_of(
        Family::Asf3,
        6,
        &[5, 8],
        &[(100.0, -3.0), (100.0, -23.0)],
    ));
    assert_eq!(kept_reason(&f), (true, vec!["held"]));
}

#[test]
fn without_directions_nothing_is_merged() {
    let f = dual_with(6.0, 200.0, (Oneway::No, Oneway::No), true, Family::Asf1, 0);
    let input = build_graph(&f);
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert_eq!(g, input);
    assert!(done.is_empty() && kept.is_empty());
}

/// `dual(6.0)` closed on the left like `closed_dual`; beyond x = 200 the carriageways diverge to y = +40 and y = -40
/// at x = 260, where a road goes on from each (`bridge` makes the road at the upper end a bridge).
fn parting(bridge: bool) -> Vec<Feature> {
    let f = Family::Asf1;
    let mut out = vec![
        road_on_layer(
            1,
            f,
            Oneway::Forward,
            0,
            &nodes_of(1, 100, 2, 3),
            &[(-20.0, 0.0), (0.0, 3.0), (100.0, 3.0)],
        ),
        road_on_layer(
            2,
            f,
            Oneway::Forward,
            0,
            &nodes_of(2, 2, 301, 3),
            &[(100.0, 3.0), (200.0, 3.0), (260.0, 40.0)],
        ),
        road_on_layer(
            3,
            f,
            Oneway::Forward,
            0,
            &nodes_of(3, 302, 5, 3),
            &[(260.0, -40.0), (200.0, -3.0), (100.0, -3.0)],
        ),
        road_on_layer(
            4,
            f,
            Oneway::Forward,
            0,
            &nodes_of(4, 5, 100, 3),
            &[(100.0, -3.0), (0.0, -3.0), (-20.0, 0.0)],
        ),
        road_of(Family::Asf3, 7, &[100, 102], &[(-20.0, 0.0), (-80.0, 0.0)]),
        road_of(
            Family::Asf3,
            31,
            &[302, 304],
            &[(260.0, -40.0), (330.0, -40.0)],
        ),
    ];
    out.push(if bridge {
        deck_road(
            30,
            Family::Asf3,
            Oneway::No,
            false,
            1,
            &[301, 303],
            &[(260.0, 40.0), (330.0, 40.0)],
        )
    } else {
        road_of(
            Family::Asf3,
            30,
            &[301, 303],
            &[(260.0, 40.0), (330.0, 40.0)],
        )
    });
    out.extend(stubs(3.0));
    out
}

#[test]
fn a_pair_that_parts_ends_in_one_node() {
    let input = build_graph(&parting(false));
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert_eq!((done.len(), kept.len()), (1, 0), "{kept:?}");
    // the two remainders keep their ids and meet the merged road in one node with three arms
    let ends: Vec<i64> = node_arms(&g)
        .into_iter()
        .filter(|&(n, arms)| {
            let p = point_of(&g, n);
            arms == 3 && (p.0 - 200.0).abs() <= 2.0 && p.1.abs() <= 0.5
        })
        .map(|(n, _)| n)
        .collect();
    assert_eq!(ends.len(), 1, "{:?}", node_arms(&g));
    for id in ["2:2-301", "3:5-302"] {
        assert!(g.stretches.iter().any(|s| s.id == id), "{id}");
    }
    assert_eq!(components(&g), components(&input));
}

#[test]
fn a_pair_that_runs_beside_each_other_twice_stays() {
    // beside each other, apart by 74 m, beside each other again
    let h = |x: f64| {
        if x < 80.0 || x > 180.0 {
            3.0
        } else if x < 110.0 {
            3.0 + (x - 80.0) * 37.0 / 30.0
        } else if x < 150.0 {
            40.0
        } else {
            40.0 - (x - 150.0) * 37.0 / 30.0
        }
    };
    let xs = [0.0, 80.0, 110.0, 150.0, 180.0, 260.0];
    let up: Vec<(f64, f64)> = xs.iter().map(|&x| (x, h(x))).collect();
    let down: Vec<(f64, f64)> = xs.iter().rev().map(|&x| (x, -h(x))).collect();
    let f = vec![
        road_on_layer(
            1,
            Family::Asf1,
            Oneway::Forward,
            0,
            &nodes_of(1, 1, 2, 6),
            &up,
        ),
        road_on_layer(
            2,
            Family::Asf1,
            Oneway::Forward,
            0,
            &nodes_of(2, 3, 4, 6),
            &down,
        ),
    ];
    assert_eq!(kept_reason(&f), (true, vec!["ends_apart"]));
}

#[test]
fn a_re_aimed_road_that_would_cross_a_road_keeps_the_pair() {
    let mut f = closed_dual(6.0, Right::Tip, stubs(3.0));
    // a road between the carriageways that the stub of node 2 crosses once it runs to the middle line
    f.push(road_of(
        Family::Asf3,
        20,
        &[300, 301],
        &[(90.0, 1.5), (110.0, 1.5)],
    ));
    assert_eq!(kept_reason(&f), (true, vec!["would_cross"]));
}

#[test]
fn a_bridge_of_another_road_at_a_moved_node_keeps_the_pair() {
    let mut f = closed_dual(6.0, Right::Tip, Vec::new());
    f.push(deck_road(
        5,
        Family::Asf3,
        Oneway::No,
        false,
        1,
        &[2, 7],
        &[(100.0, 3.0), (100.0, 40.0)],
    ));
    f.push(road_of(
        Family::Asf3,
        6,
        &[5, 8],
        &[(100.0, -3.0), (100.0, -23.0)],
    ));
    assert_eq!(kept_reason(&f), (true, vec!["deck_end"]));
}

#[test]
fn pairs_that_an_earlier_merge_consumed_are_not_looked_at_again() {
    // the same road twice: the second pair has the ids of the first and nothing left of them
    let input = build_graph(&closed_dual(6.0, Right::Tip, stubs(3.0)));
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert_eq!((done.len(), kept.len()), (1, 0));
    let (again, done2, kept2) = merge_carriageways(&g, &width, 4.0);
    assert_eq!(again, g);
    assert!(done2.is_empty() && kept2.is_empty());
}

/// A roundabout of 20 m radius around (220, 0) whose nodes 201 and 202 lie 6 m apart on its left side.
fn ring_on_the_right() -> Vec<Feature> {
    let on = |deg: f64| {
        let r = deg.to_radians();
        (220.0 + 20.0 * r.cos(), 20.0 * r.sin())
    };
    let arc = |from: f64, to: f64, steps: u32| -> Vec<(f64, f64)> {
        (0..=steps)
            .map(|k| on(from + (to - from) * f64::from(k) / f64::from(steps)))
            .collect()
    };
    let f = Family::Asf1;
    let (a, b) = (171.4_f64, 188.6_f64);
    // clockwise: 201 -> over the top -> 204 (bottom) -> 202, then the short arc 202 -> 201
    let top = arc(a, 90.0, 4);
    let right = arc(90.0, -90.0, 8);
    let bottom = arc(-90.0, b - 360.0, 4);
    let mut ways = vec![
        ring_road(f, 21, &[202, 201], &[on(b), on(a)]),
        ring_road(f, 22, &nodes_of(22, 201, 203, top.len()), &top),
        ring_road(f, 23, &nodes_of(23, 203, 204, right.len()), &right),
        ring_road(f, 24, &nodes_of(24, 204, 202, bottom.len()), &bottom),
    ];
    ways.push(road_of(
        Family::Asf3,
        25,
        &[205, 203],
        &[(260.0, 60.0), on(90.0)],
    ));
    ways
}

#[test]
fn a_pair_that_ends_on_a_roundabout_at_two_nodes_merges() {
    let mut f = closed_dual(6.0, Right::Third, stubs(3.0));
    f.retain(|x| x.way_id != 9);
    f.extend(ring_on_the_right());
    let input = build_graph(&f);
    let (g, done, kept) = merge_carriageways(&input, &width, 4.0);
    assert_eq!((done.len(), kept.len()), (1, 0), "{done:?} {kept:?}");
    let ring = |graph: &RoadGraph| -> Vec<Vec<(f64, f64)>> {
        graph
            .stretches
            .iter()
            .filter(|s| s.roundabout)
            .map(|s| s.points.clone())
            .collect()
    };
    assert_eq!(ring(&g), ring(&input));
}

/// Whether two stretches of the graph run between the same two nodes on the same line (every point of each within
/// half a metre of the other).
fn coincident(graph: &RoadGraph) -> Vec<(String, String)> {
    let near = |a: &Stretch, b: &Stretch| {
        a.points.iter().all(|&p| {
            b.points.windows(2).any(|w| match w {
                [x, y] => {
                    let (dx, dy) = (y.0 - x.0, y.1 - x.1);
                    let len2 = dx * dx + dy * dy;
                    let t = if len2 > 0.0 {
                        (((p.0 - x.0) * dx + (p.1 - x.1) * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (p.0 - x.0 - t * dx).hypot(p.1 - x.1 - t * dy) < 0.5
                }
                _ => false,
            })
        })
    };
    let mut found = Vec::new();
    for (i, a) in graph.stretches.iter().enumerate() {
        for b in graph.stretches.iter().skip(i + 1) {
            if (a.start.min(a.end), a.start.max(a.end)) == (b.start.min(b.end), b.start.max(b.end))
                && near(a, b)
                && near(b, a)
            {
                found.push((a.id.clone(), b.id.clone()));
            }
        }
    }
    found
}

#[test]
fn a_cross_road_that_meets_the_sides_10_m_apart_leaves_no_double() {
    let f = Family::Asf1;
    let n = |way, first, last, count| nodes_of(way, first, last, count);
    let features = vec![
        road_on_layer(
            1,
            f,
            Oneway::Forward,
            0,
            &n(1, 100, 20, 3),
            &[(-20.0, 0.0), (0.0, 3.0), (95.0, 3.0)],
        ),
        road_on_layer(
            2,
            f,
            Oneway::Forward,
            0,
            &n(2, 20, 101, 3),
            &[(95.0, 3.0), (200.0, 3.0), (220.0, 0.0)],
        ),
        road_on_layer(
            3,
            f,
            Oneway::Forward,
            0,
            &n(3, 101, 21, 3),
            &[(220.0, 0.0), (200.0, -3.0), (105.0, -3.0)],
        ),
        road_on_layer(
            4,
            f,
            Oneway::Forward,
            0,
            &n(4, 21, 100, 3),
            &[(105.0, -3.0), (0.0, -3.0), (-20.0, 0.0)],
        ),
        road_of(Family::Asf3, 7, &[100, 102], &[(-20.0, 0.0), (-80.0, 0.0)]),
        road_of(Family::Asf3, 8, &[101, 103], &[(220.0, 0.0), (280.0, 0.0)]),
        road_of(
            Family::Asf3,
            9,
            &[30, 20, 21, 31],
            &[(95.0, 40.0), (95.0, 3.0), (105.0, -3.0), (105.0, -40.0)],
        ),
    ];
    let (g, done, kept) = merged(&features);
    assert_eq!((done.len(), kept.len()), (1, 0), "{done:?} {kept:?}");
    assert_eq!(coincident(&g), Vec::new());
}

#[test]
fn a_pair_that_meets_at_a_sharp_tip_runs_to_the_tip() {
    let f = Family::Asf1;
    let n = |way, first, last, count| nodes_of(way, first, last, count);
    let features = vec![
        road_on_layer(
            1,
            f,
            Oneway::Forward,
            0,
            &n(1, 100, 2, 3),
            &[(-20.0, 0.0), (0.0, 3.0), (100.0, 3.0)],
        ),
        road_on_layer(
            2,
            f,
            Oneway::Forward,
            0,
            &n(2, 2, 101, 3),
            &[(100.0, 3.0), (190.0, 3.0), (200.0, 0.0)],
        ),
        road_on_layer(
            3,
            f,
            Oneway::Forward,
            0,
            &n(3, 101, 5, 3),
            &[(200.0, 0.0), (190.0, -3.0), (100.0, -3.0)],
        ),
        road_on_layer(
            4,
            f,
            Oneway::Forward,
            0,
            &n(4, 5, 100, 3),
            &[(100.0, -3.0), (0.0, -3.0), (-20.0, 0.0)],
        ),
        road_of(Family::Asf3, 7, &[100, 102], &[(-20.0, 0.0), (-80.0, 0.0)]),
        road_of(Family::Asf3, 8, &[101, 103], &[(200.0, 0.0), (260.0, 0.0)]),
        road_of(Family::Asf3, 5, &[2, 7], &[(100.0, 3.0), (100.0, 23.0)]),
        road_of(Family::Asf3, 6, &[5, 8], &[(100.0, -3.0), (100.0, -23.0)]),
    ];
    let (g, done, kept) = merged(&features);
    assert_eq!((done.len(), kept.len()), (1, 0), "{done:?} {kept:?}");
    assert_eq!(coincident(&g), Vec::new());
    // the merged line starts at the tip node
    let tip = g
        .stretches
        .iter()
        .filter(|s| s.id.contains("/pair") && (s.start == 101 || s.end == 101))
        .count();
    assert_eq!(
        tip,
        1,
        "{:?}",
        g.stretches
            .iter()
            .map(|s| (&s.id, s.start, s.end))
            .collect::<Vec<_>>()
    );
}
