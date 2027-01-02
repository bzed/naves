// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The road graph: stretches from crossing to crossing, and the chains of through roads.

#![expect(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::bridgekind::BridgeWater;
use naves_core::catalog::Family;
use naves_core::features::{Feature, FeatureKind, Oneway, Source, WaterKind, WaterLine};
use naves_core::lot::Paving;
use naves_core::roadnet::{
    BridgeSpan, DUPLICATE_MAX_HEADING_DEG, DUPLICATE_MIN_M, JunctionAngles, RoadGraph, Stretch,
    UNDERPASS_MAX_M, build_graph, chains, crossings_under, drop_duplicates, drop_levelled_ramps,
    junction_angles, level_low_crossings, open_underpasses, over_crossings, overlay_rank, rings,
    with_bridge_spans,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

fn feature(
    way: i64,
    family: Family,
    bridge: bool,
    nodes: &[i64],
    points: &[(f64, f64)],
) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family,
            drivable: true,
            bridge,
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
            look: naves_core::catalog::RoadLook::Own,
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

fn road(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    feature(way, Family::Asf3, false, nodes, points)
}

fn ids(graph: &RoadGraph) -> Vec<&str> {
    graph.stretches.iter().map(|s| s.id.as_str()).collect()
}

/// A readable form of the chains: per chain the stretch ids, with a `~` before a stretch that is walked
/// against its stored direction.
fn chain_ids(graph: &RoadGraph) -> Vec<Vec<String>> {
    chains(graph)
        .iter()
        .map(|c| {
            c.links
                .iter()
                .map(|l| {
                    let id = &graph.stretches[l.stretch].id;
                    if l.reversed {
                        format!("~{id}")
                    } else {
                        id.clone()
                    }
                })
                .collect()
        })
        .collect()
}

#[test]
fn degree_two_nodes_are_joined() {
    let g = build_graph(&[
        road(1, &[1, 2, 3], &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)]),
        road(2, &[3, 4, 5], &[(100.0, 0.0), (150.0, 0.0), (200.0, 0.0)]),
    ]);
    assert_eq!(g.stretches.len(), 1);
    let s = &g.stretches[0];
    assert_eq!(s.id, "1:1-5");
    assert_eq!((s.start, s.end), (1, 5));
    assert_eq!(s.points.len(), 5);
    assert!((s.points[4].0 - 200.0).abs() < 1e-9);
    assert!(g.crossings.iter().all(|c| c.node == 1 || c.node == 5) || g.crossings.is_empty());
}

#[test]
fn a_crossing_ends_stretches() {
    // a T: the side road meets the middle of a straight road
    let g = build_graph(&[
        road(1, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(2, &[2, 4], &[(100.0, 0.0), (100.0, 100.0)]),
    ]);
    assert_eq!(g.stretches.len(), 3);
    assert_eq!(ids(&g), vec!["1:1-2", "1:2-3", "2:2-4"]);
    let c = g.crossings.iter().find(|c| c.node == 2).unwrap();
    assert_eq!(c.stretches.len(), 3);
    assert!((c.point.0 - 100.0).abs() < 1e-9 && c.point.1.abs() < 1e-9);
}

#[test]
fn two_ways_between_the_same_crossings_stay_two_stretches() {
    let g = build_graph(&[
        road(1, &[1, 2, 9], &[(0.0, 0.0), (50.0, 20.0), (100.0, 0.0)]),
        road(2, &[1, 3, 9], &[(0.0, 0.0), (50.0, -20.0), (100.0, 0.0)]),
        road(3, &[1, 10], &[(0.0, 0.0), (-50.0, 0.0)]),
        road(4, &[9, 11], &[(100.0, 0.0), (150.0, 0.0)]),
    ]);
    let between: Vec<&str> = ids(&g).into_iter().filter(|i| i.ends_with("1-9")).collect();
    assert_eq!(between.len(), 2, "{:?}", ids(&g));
    assert_ne!(between[0], between[1]);
}

#[test]
fn held_part_is_its_own_stretch() {
    let mut held = road(2, &[3, 4, 5], &[(100.0, 0.0), (150.0, 0.0), (200.0, 0.0)]);
    if let FeatureKind::Road { held, .. } = &mut held.kind {
        *held = true;
    }
    let g = build_graph(&[
        road(1, &[1, 2, 3], &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)]),
        held,
    ]);
    assert_eq!(g.stretches.len(), 2);
    let flags: Vec<(bool, bool)> = g.stretches.iter().map(|s| (s.held, s.plan)).collect();
    assert_eq!(flags, vec![(false, false), (true, false)]);
}

#[test]
fn family_change_splits() {
    let g = build_graph(&[
        feature(
            1,
            Family::Asf3,
            false,
            &[1, 2, 3],
            &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)],
        ),
        feature(
            2,
            Family::City,
            false,
            &[3, 4, 5],
            &[(100.0, 0.0), (150.0, 0.0), (200.0, 0.0)],
        ),
    ]);
    assert_eq!(g.stretches.len(), 2);
    assert_eq!(g.crossings.len(), 1);
    assert_eq!(g.crossings[0].node, 3);
}

#[test]
fn bridge_splits() {
    let g = build_graph(&[
        feature(1, Family::Asf3, false, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)]),
        feature(2, Family::Asf3, true, &[2, 3], &[(50.0, 0.0), (100.0, 0.0)]),
        feature(
            3,
            Family::Asf3,
            false,
            &[3, 4],
            &[(100.0, 0.0), (150.0, 0.0)],
        ),
    ]);
    assert_eq!(g.stretches.len(), 3);
    assert_eq!(g.stretches.iter().filter(|s| s.bridge).count(), 1);
}

#[test]
fn a_tunnel_splits() {
    let mut tunnel = road(2, &[2, 3], &[(50.0, 0.0), (100.0, 0.0)]);
    if let FeatureKind::Road { tunnel: t, .. } = &mut tunnel.kind {
        *t = true;
    }
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)]),
        tunnel,
        road(3, &[3, 4], &[(100.0, 0.0), (150.0, 0.0)]),
    ]);
    assert_eq!(g.stretches.len(), 3);
    assert_eq!(g.stretches.iter().filter(|s| s.tunnel).count(), 1);
}

#[test]
fn paths_are_not_in_the_graph() {
    let mut p = road(1, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)]);
    p.kind = FeatureKind::Path {
        width_m: 1.6,
        street: false,
        trackbed: false,
        paving: None,
    };
    assert_eq!(build_graph(&[p]).stretches.len(), 0);
}

#[test]
fn a_t_has_one_through_road() {
    let g = build_graph(&[
        road(1, &[1, 2, 3], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]),
        road(2, &[2, 4], &[(100.0, 0.0), (100.0, 100.0)]),
    ]);
    let c = chain_ids(&g);
    assert_eq!(
        c,
        vec![
            vec!["1:1-2".to_string(), "1:2-3".to_string()],
            vec!["2:2-4".to_string()]
        ]
    );
}

/// Three arms leave node 0 at the given compass headings (degrees, clockwise from north), 100 m long.
fn star(headings: &[f64], families: &[Family]) -> RoadGraph {
    let features: Vec<Feature> = headings
        .iter()
        .zip(families)
        .enumerate()
        .map(|(i, (h, f))| {
            let (dx, dy) = (h.to_radians().sin() * 100.0, h.to_radians().cos() * 100.0);
            let way = i64::try_from(i).unwrap() + 1;
            feature(way, *f, false, &[0, way * 10], &[(0.0, 0.0), (dx, dy)])
        })
        .collect();
    build_graph(&features)
}

#[test]
fn the_straighter_pair_is_the_through_road() {
    // west, and east turned 30 degrees one way or 60 the other
    let g = star(&[270.0, 120.0, 30.0], &[Family::Asf3; 3]);
    let c = chain_ids(&g);
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!(c[0].len(), 2);
    let first: Vec<&str> = c[0].iter().map(|s| s.trim_start_matches('~')).collect();
    assert!(
        first.contains(&"1:0-10") && first.contains(&"2:0-20"),
        "{c:?}"
    );
    assert_eq!(c[1].len(), 1);
}

#[test]
fn no_through_road_above_45_degrees() {
    let g = star(&[0.0, 120.0, 240.0], &[Family::Asf3; 3]);
    let c = chain_ids(&g);
    assert_eq!(c.len(), 3, "{c:?}");
    assert!(c.iter().all(|chain| chain.len() == 1));
}

#[test]
fn different_families_are_not_through() {
    let g = star(
        &[270.0, 90.0, 0.0],
        &[Family::Asf3, Family::City, Family::Asf3],
    );
    let c = chain_ids(&g);
    assert_eq!(c.len(), 3, "{c:?}");
}

#[test]
fn chains_are_walked_in_either_direction() {
    // both ways end at node 5, so the chain has to run through one of them from its end to its start
    let g = build_graph(&[
        road(1, &[1, 5], &[(0.0, 0.0), (100.0, 0.0)]),
        road(2, &[3, 5], &[(200.0, 0.0), (100.0, 0.0)]),
        road(3, &[5, 4], &[(100.0, 0.0), (100.0, 100.0)]),
    ]);
    let c = chain_ids(&g);
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!(c[0].len(), 2);
    assert!(
        c[0].iter().filter(|s| s.starts_with('~')).count() == 1,
        "{c:?}"
    );
}

#[test]
fn chains_run_family_by_family_longest_first() {
    let g = build_graph(&[
        feature(1, Family::Mud, false, &[1, 2], &[(0.0, 0.0), (500.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            false,
            &[3, 4],
            &[(0.0, 100.0), (50.0, 100.0)],
        ),
        feature(
            3,
            Family::Asf3,
            false,
            &[5, 6],
            &[(0.0, 200.0), (50.0, 200.0)],
        ),
        feature(
            4,
            Family::City,
            false,
            &[7, 8],
            &[(0.0, 300.0), (80.0, 300.0)],
        ),
        feature(
            5,
            Family::Asf3,
            false,
            &[9, 10],
            &[(0.0, 400.0), (400.0, 400.0)],
        ),
    ]);
    let order: Vec<i64> = chains(&g)
        .iter()
        .map(|c| {
            let s = &g.stretches[c.links[0].stretch];
            s.id.split(':').next().unwrap().parse().unwrap()
        })
        .collect();
    // Asf1, City, then Asf3 longest first (way 5 before way 3), then Mud
    assert_eq!(order, vec![2, 4, 5, 3, 1]);
}

#[test]
fn a_ring_is_one_chain_that_ends_where_it_starts() {
    let g = build_graph(&[road(
        1,
        &[1, 2, 3, 4, 1],
        &[
            (0.0, 0.0),
            (100.0, 0.0),
            (100.0, 100.0),
            (0.0, 100.0),
            (0.0, 0.0),
        ],
    )]);
    assert_eq!(g.stretches.len(), 1);
    assert_eq!(g.stretches[0].start, g.stretches[0].end);
    let c = chains(&g);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].links.len(), 1);
}

#[test]
fn a_ring_with_a_tail_terminates() {
    let g = build_graph(&[
        road(
            1,
            &[1, 2, 3, 1],
            &[(0.0, 0.0), (100.0, 0.0), (50.0, 80.0), (0.0, 0.0)],
        ),
        road(2, &[1, 9], &[(0.0, 0.0), (-100.0, 0.0)]),
    ]);
    assert_eq!(g.stretches.len(), 2);
    let c = chains(&g);
    assert_ne!(c.len(), 0);
    let total: usize = c.iter().map(|c| c.links.len()).sum();
    assert_eq!(total, 2);
}

/// A small network: a main road with a side road, a ring and a bridge.
fn network() -> Vec<Feature> {
    vec![
        road(
            1,
            &[1, 2, 3, 4],
            &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0), (300.0, 0.0)],
        ),
        road(
            2,
            &[3, 5, 6],
            &[(200.0, 0.0), (200.0, 80.0), (200.0, 160.0)],
        ),
        feature(
            3,
            Family::City,
            false,
            &[6, 7, 8, 6],
            &[
                (200.0, 160.0),
                (260.0, 200.0),
                (200.0, 240.0),
                (200.0, 160.0),
            ],
        ),
        feature(
            4,
            Family::Asf3,
            true,
            &[4, 9],
            &[(300.0, 0.0), (350.0, 0.0)],
        ),
        road(5, &[10, 2], &[(100.0, -100.0), (100.0, 0.0)]),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(0x726e_6574),
        ..ProptestConfig::default()
    })]

    #[test]
    fn ids_do_not_depend_on_input_order(seed in any::<u64>()) {
        let base = network();
        let a = build_graph(&base);
        let mut shuffled = base.clone();
        // a deterministic shuffle from the seed
        let mut state = seed | 1;
        for i in (1..shuffled.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = usize::try_from(state % u64::try_from(i + 1).unwrap()).unwrap();
            shuffled.swap(i, j);
        }
        // reversing a way's stored direction changes nothing either
        if seed % 2 == 0 {
            for f in &mut shuffled {
                if f.way_id == 2 {
                    f.points.reverse();
                    f.nodes.reverse();
                }
            }
        }
        let b = build_graph(&shuffled);
        prop_assert_eq!(&a, &b);
        prop_assert_eq!(chain_ids(&a), chain_ids(&b));
    }
}

// --- bridge spans and widening --------------------------------------------------------------------------------

fn len(s: &Stretch) -> f64 {
    s.points
        .windows(2)
        .map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1))
        .sum()
}

fn by_id<'a>(g: &'a RoadGraph, id: &str) -> &'a Stretch {
    g.stretches.iter().find(|s| s.id == id).unwrap()
}

fn total(g: &RoadGraph) -> f64 {
    g.stretches.iter().map(len).sum()
}

fn line_200() -> RoadGraph {
    build_graph(&[road(1, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)])])
}

#[test]
fn a_span_becomes_a_bridge_stretch_with_a_stable_id() {
    let g = line_200();
    let id = g.stretches[0].id.clone();
    let out = with_bridge_spans(
        &g,
        &[BridgeSpan {
            stretch: 0,
            from_m: 80.0,
            to_m: 110.0,
        }],
    );
    let found: Vec<_> = out
        .stretches
        .iter()
        .map(|s| (s.id.clone(), s.bridge))
        .collect();
    assert!(found.contains(&(id.clone(), false)), "{found:?}");
    assert!(
        found.contains(&(format!("{id}/bridge0"), true)),
        "{found:?}"
    );
    assert!(
        found.contains(&(format!("{id}/after0"), false)),
        "{found:?}"
    );
    assert!((len(by_id(&out, &format!("{id}/bridge0"))) - 30.0).abs() < 1e-6);
    assert!((len(by_id(&out, &id)) - 80.0).abs() < 1e-6);
    assert!((total(&out) - 200.0).abs() < 1e-6);
    // the pieces meet at crossings of two stretches
    assert_eq!(out.crossings.len(), 2);
    assert!(out.crossings.iter().all(|c| c.stretches.len() == 2));
}

#[test]
fn a_second_span_does_not_rename_the_first() {
    let g = line_200();
    let id = g.stretches[0].id.clone();
    let span = |from_m, to_m| BridgeSpan {
        stretch: 0,
        from_m,
        to_m,
    };
    let one = with_bridge_spans(&g, &[span(80.0, 110.0)]);
    let two = with_bridge_spans(&g, &[span(80.0, 110.0), span(150.0, 170.0)]);
    for name in [id.clone(), format!("{id}/bridge0")] {
        assert_eq!(by_id(&one, &name).points, by_id(&two, &name).points);
    }
    let after0 = by_id(&two, &format!("{id}/after0"));
    assert!((len(after0) - 40.0).abs() < 1e-6, "{}", len(after0));
    assert!(by_id(&two, &format!("{id}/bridge1")).bridge);
    assert!((len(by_id(&two, &format!("{id}/after1"))) - 30.0).abs() < 1e-6);
}

#[test]
fn overlapping_spans_are_merged() {
    let g = line_200();
    let id = g.stretches[0].id.clone();
    let span = |from_m, to_m| BridgeSpan {
        stretch: 0,
        from_m,
        to_m,
    };
    let out = with_bridge_spans(&g, &[span(100.0, 130.0), span(80.0, 110.0)]);
    assert!((len(by_id(&out, &format!("{id}/bridge0"))) - 50.0).abs() < 1e-6);
    assert_eq!(out.stretches.len(), 3);
}

#[test]
fn a_span_stops_short_of_a_junction_and_of_a_dead_end() {
    // a T: the main road 1-2-3 and a side road from node 2... here the end node 3 is a 3-way crossing
    let g = build_graph(&[
        road(1, &[1, 3], &[(0.0, 0.0), (100.0, 0.0)]),
        road(2, &[3, 4], &[(100.0, 0.0), (200.0, 0.0)]),
        road(3, &[3, 5], &[(100.0, 0.0), (100.0, 100.0)]),
    ]);
    let first = g
        .stretches
        .iter()
        .position(|s| s.id.starts_with("1:"))
        .unwrap();
    let id = g.stretches[first].id.clone();
    let out = with_bridge_spans(
        &g,
        &[BridgeSpan {
            stretch: first,
            from_m: -5.0,
            to_m: 150.0,
        }],
    );
    let bridge = by_id(&out, &format!("{id}/bridge0"));
    // 1 m in from the dead end at node 1 and 1 m short of the 3-way crossing
    assert!((len(bridge) - 98.0).abs() < 1e-6, "{}", len(bridge));
    assert!((bridge.points[0].0 - 1.0).abs() < 1e-6);
    assert!((bridge.points.last().unwrap().0 - 99.0).abs() < 1e-6);
    assert!((len(by_id(&out, &id)) - 1.0).abs() < 1e-6);
    assert!((len(by_id(&out, &format!("{id}/after0"))) - 1.0).abs() < 1e-6);
}

#[test]
fn a_span_may_reach_a_crossing_of_two_stretches() {
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::Grav,
            false,
            &[2, 3],
            &[(100.0, 0.0), (200.0, 0.0)],
        ),
    ]);
    let out = with_bridge_spans(
        &g,
        &[BridgeSpan {
            stretch: 0,
            from_m: 40.0,
            to_m: 100.0,
        }],
    );
    let bridge = out.stretches.iter().find(|s| s.bridge).unwrap();
    assert!((len(bridge) - 60.0).abs() < 1e-6);
}

#[test]
fn a_span_keeps_a_metre_before_a_bend_at_a_crossing_of_two_stretches() {
    // the road after node 2 turns by 30 degrees at once: no straight road to reach into
    let (s30, c30) = 30.0_f64.to_radians().sin_cos();
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::Grav,
            false,
            &[2, 3],
            &[(100.0, 0.0), (100.0 + 100.0 * c30, 100.0 * s30)],
        ),
    ]);
    let span = BridgeSpan {
        stretch: 0,
        from_m: 40.0,
        to_m: 100.0,
    };
    let out = with_bridge_spans(&g, std::slice::from_ref(&span));
    let bridge = out.stretches.iter().find(|s| s.bridge).unwrap();
    assert!((len(bridge) - 59.0).abs() < 1e-6, "{}", len(bridge));
    // a stretch that is an OpenStreetMap bridge built from its own part is not cut
    let mut own = g.clone();
    own.stretches[0].bridge_kind = Some(naves_core::bridgekind::BridgeKind::Panels {
        count: 2,
        abreast: 1,
        scale: 1.0,
    });
    assert_eq!(with_bridge_spans(&own, &[span]), own);
}

#[test]
fn the_overlay_rank_goes_by_family_then_length_then_id() {
    use std::cmp::Ordering;
    // an Asf3 road of 100 m, a City road of 50 m, two Grav roads of 80 m and 80 m, none sharing a node
    let graph = build_graph(&[
        feature(1, Family::Asf3, false, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::City,
            false,
            &[3, 4],
            &[(0.0, 500.0), (50.0, 500.0)],
        ),
        feature(
            3,
            Family::Grav,
            false,
            &[5, 6],
            &[(0.0, 900.0), (80.0, 900.0)],
        ),
        feature(
            4,
            Family::Grav,
            false,
            &[7, 8],
            &[(0.0, 1300.0), (80.0, 1300.0)],
        ),
        feature(
            5,
            Family::Grav,
            false,
            &[9, 10],
            &[(0.0, 1700.0), (120.0, 1700.0)],
        ),
    ]);
    let all = chains(&graph);
    let of = |way: &str| {
        all.iter()
            .find(|c| graph.stretches[c.links[0].stretch].id.starts_with(way))
            .unwrap()
    };
    let (asf3, city, grav3, grav4, grav5) = (of("1:"), of("2:"), of("3:"), of("4:"), of("5:"));
    // the family decides, not the length
    assert_eq!(overlay_rank(city, asf3, &graph), Ordering::Less);
    assert_eq!(overlay_rank(asf3, city, &graph), Ordering::Greater);
    assert_eq!(overlay_rank(asf3, grav3, &graph), Ordering::Less);
    // the same family: the longer road is higher
    assert_eq!(overlay_rank(grav5, grav3, &graph), Ordering::Less);
    // equal length: the lower stretch id
    assert_eq!(overlay_rank(grav3, grav4, &graph), Ordering::Less);
    assert_eq!(overlay_rank(grav4, grav3, &graph), Ordering::Greater);
    assert_eq!(overlay_rank(grav3, grav3, &graph), Ordering::Equal);
}

// ---- duplicate roads ----

fn way(id: i64, family: Family, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    feature(id, family, false, nodes, points)
}

#[test]
fn the_duplicate_limits_are_the_documented_ones() {
    assert!((DUPLICATE_MIN_M - 25.0).abs() < 1e-9);
    assert!((DUPLICATE_MAX_HEADING_DEG - 15.0).abs() < 1e-9);
}

#[test]
fn two_roads_drawn_on_top_of_each_other_keep_the_higher_ranked() {
    let g = build_graph(&[
        way(1, Family::Grav, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        way(2, Family::Asf3, &[3, 4], &[(0.0, 1.0), (200.0, 1.0)]),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(ids(&out), vec!["2:3-4"]);
    assert_eq!(dropped.len(), 1);
    let d = &dropped[0];
    assert_eq!((d.stretch.as_str(), d.kept.as_str()), ("1:1-2", "2:3-4"));
    assert!(
        d.from_m.abs() < 1e-6 && (d.to_m - 200.0).abs() < 1e-6,
        "{d:?}"
    );
    assert!((d.at.0 - 100.0).abs() < 1.0 && d.at.1.abs() < 1.5, "{d:?}");
}

#[test]
fn a_parallel_road_further_than_half_the_width_is_kept() {
    // two asphalt 3 roads (7 m wide), 5 m apart
    let g = build_graph(&[
        way(1, Family::Asf3, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        way(2, Family::Asf3, &[3, 4], &[(0.0, 5.0), (200.0, 5.0)]),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(dropped.len(), 0);
    assert_eq!(out, g);
}

#[test]
fn an_overlap_shorter_than_25_m_is_kept() {
    let g = build_graph(&[
        way(1, Family::Asf3, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        way(2, Family::Grav, &[3, 4], &[(0.0, 1.0), (20.0, 1.0)]),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(dropped.len(), 0);
    assert_eq!(out, g);
}

#[test]
fn headings_more_than_15_degrees_apart_are_kept() {
    // asphalt 1 and 2 cross through the origin: within 4.5 m of each other for more than 25 m
    let crossing = |deg: f64| {
        let (s, c) = deg.to_radians().sin_cos();
        build_graph(&[
            way(1, Family::Asf1, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)]),
            way(
                2,
                Family::Asf2,
                &[3, 4],
                &[(-100.0 * c, -100.0 * s), (100.0 * c, 100.0 * s)],
            ),
        ])
    };
    let (_, near) = drop_duplicates(&crossing(10.0));
    assert_eq!(near.len(), 1, "10 degrees is one road drawn twice");
    let g = crossing(16.0);
    let (out, far) = drop_duplicates(&g);
    assert_eq!(far.len(), 0);
    assert_eq!(out, g);
}

#[test]
fn the_lower_road_goes_on_after_the_overlap() {
    let g = build_graph(&[
        way(1, Family::Asf1, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        way(
            2,
            Family::Grav,
            &[3, 5, 4],
            &[(0.0, 1.0), (100.0, 1.0), (200.0, 100.0)],
        ),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(dropped.len(), 1);
    let d = &dropped[0];
    assert_eq!(d.stretch, "2:3-4");
    assert!(
        d.from_m.abs() < 1e-6 && d.to_m > 98.0 && d.to_m < 105.0,
        "{d:?}"
    );
    // the kept road is cut where the other leaves; the rest of the lower road ends there
    let rest = out
        .stretches
        .iter()
        .find(|s| s.id.starts_with("2:3-4"))
        .unwrap_or_else(|| panic!("the rest of the lower road: {:?}", ids(&out)));
    assert_eq!(rest.end, 4);
    let node = rest.start;
    let crossing = out.crossings.iter().find(|c| c.node == node).unwrap();
    assert_eq!(crossing.stretches.len(), 3, "{:?}", ids(&out));
    let kept: Vec<_> = out
        .stretches
        .iter()
        .filter(|s| s.id.starts_with("1:1-2"))
        .collect();
    assert_eq!(kept.len(), 2);
    let on_kept = (crossing.point.0 - 100.0).abs() < 5.0 && crossing.point.1.abs() < 1e-6;
    assert!(on_kept, "{:?}", crossing.point);
    assert!(
        rest.points
            .first()
            .is_some_and(|p| (p.0 - crossing.point.0).hypot(p.1 - crossing.point.1) < 1e-6)
    );
}

#[test]
fn equal_family_and_length_drops_the_higher_stretch_id_every_time() {
    for flip in [false, true] {
        let a = way(3, Family::Asf3, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]);
        let b = way(5, Family::Asf3, &[3, 4], &[(0.0, 0.0), (200.0, 0.0)]);
        let features = if flip { vec![b, a] } else { vec![a, b] };
        let (out, dropped) = drop_duplicates(&build_graph(&features));
        assert_eq!(ids(&out), vec!["3:1-2"], "flip {flip}");
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].stretch, "5:3-4");
        assert_eq!(dropped[0].kept, "3:1-2");
    }
}

#[test]
fn duplicated_bridges_are_placed_once() {
    let g = build_graph(&[
        feature(1, Family::Grav, true, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(2, Family::Asf3, true, &[3, 4], &[(0.0, 1.0), (100.0, 1.0)]),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(ids(&out), vec!["2:3-4"]);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].stretch, "1:1-2");
    assert!(dropped[0].from_m.abs() < 1e-6 && (dropped[0].to_m - 100.0).abs() < 1e-6);
}

#[test]
fn a_bridge_is_not_compared_with_a_road() {
    let g = build_graph(&[
        feature(1, Family::Asf3, false, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(2, Family::Grav, true, &[3, 4], &[(0.0, 1.0), (100.0, 1.0)]),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(dropped.len(), 0);
    assert_eq!(out, g);
}

#[test]
fn cut_pieces_and_bridge_cuts_have_unique_ids() {
    let g = build_graph(&[
        way(1, Family::Asf1, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        way(
            2,
            Family::Grav,
            &[3, 5, 4],
            &[(0.0, 1.0), (100.0, 1.0), (200.0, 100.0)],
        ),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(dropped.len(), 1);
    let spans: Vec<BridgeSpan> = (0..out.stretches.len())
        .map(|stretch| BridgeSpan {
            stretch,
            from_m: 20.0,
            to_m: 40.0,
        })
        .collect();
    let cut = with_bridge_spans(&out, &spans);
    let all = ids(&cut);
    let mut unique = all.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), all.len(), "{all:?}");
    assert!(
        ids(&out).iter().any(|i| i.contains("/rest")),
        "{:?}",
        ids(&out)
    );
}

/// A roundabout way: `n` points on a circle of `radius` metres, nodes `first..first + n`, closed when `closed`.
fn circle(way: i64, first: i64, n: i64, radius: f64, closed: bool, roundabout: bool) -> Feature {
    let around = if closed { n + 1 } else { n };
    let points: Vec<(f64, f64)> = (0..around)
        .map(|i| {
            let a = (i % n) as f64 / n as f64 * std::f64::consts::TAU;
            (1000.0 + radius * a.sin(), 1000.0 + radius * a.cos())
        })
        .collect();
    let nodes: Vec<i64> = (0..around).map(|i| first + i % n).collect();
    let mut f = feature(way, Family::City, false, &nodes, &points);
    if let FeatureKind::Road { roundabout: r, .. } = &mut f.kind {
        *r = roundabout;
    }
    f
}

/// A road from the ring node `node` (on the circle at index `index` of `n`) straight outwards.
fn spoke(way: i64, node: i64, index: i64, n: i64, radius: f64) -> Feature {
    let a = index as f64 / n as f64 * std::f64::consts::TAU;
    let at = |r: f64| (1000.0 + r * a.sin(), 1000.0 + r * a.cos());
    road(way, &[node, 9000 + way], &[at(radius), at(radius + 60.0)])
}

#[test]
fn a_closed_roundabout_is_one_ring() {
    let g = build_graph(&[
        circle(1, 100, 16, 25.0, true, true),
        spoke(2, 100, 0, 16, 25.0),
        spoke(3, 104, 4, 16, 25.0),
        spoke(4, 108, 8, 16, 25.0),
    ]);
    let found = rings(&g);
    assert_eq!(found.len(), 1, "{found:?}");
    let ring = &found[0];
    // the ring is cut at the three joining roads
    assert_eq!(ring.stretches.len(), 3);
    for i in &ring.stretches {
        assert!(g.stretches[*i].roundabout);
    }
    assert!((ring.centre.0 - 1000.0).abs() < 0.5 && (ring.centre.1 - 1000.0).abs() < 0.5);
    assert!((ring.radius - 25.0).abs() < 0.5, "{}", ring.radius);
    assert_eq!(ring.family, Family::City);
}

#[test]
fn a_ring_without_joining_roads_is_one_ring_of_one_stretch() {
    let g = build_graph(&[circle(1, 100, 16, 25.0, true, true)]);
    let found = rings(&g);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].stretches.len(), 1);
}

#[test]
fn an_open_or_cut_ring_stays_ordinary_roads() {
    // not closed: three quarters of a circle
    let open = build_graph(&[circle(1, 100, 16, 25.0, false, true)]);
    assert_eq!(rings(&open), []);
    // closed, but one way of it is not tagged as a roundabout
    let mut a = circle(1, 100, 16, 25.0, true, true);
    let b = {
        let (nodes, points) = (a.nodes.split_off(9), a.points.split_off(9));
        let mut b = circle(2, 100, 16, 25.0, true, false);
        b.nodes = [vec![*a.nodes.last().unwrap()], nodes].concat();
        b.points = [vec![*a.points.last().unwrap()], points].concat();
        b
    };
    let cut = build_graph(&[a, b]);
    assert_eq!(rings(&cut), []);
    // a ring that a third roundabout way leaves is not a simple loop
    let branch = build_graph(&[circle(1, 100, 16, 25.0, true, true), {
        let mut f = spoke(2, 100, 0, 16, 25.0);
        if let FeatureKind::Road { roundabout, .. } = &mut f.kind {
            *roundabout = true;
        }
        f
    }]);
    assert_eq!(rings(&branch), []);
    // the roads are still there as ordinary stretches
    assert_ne!(cut.stretches.len(), 0);
}

fn layered(way: i64, bridge: bool, layer: i8, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let mut f = feature(way, Family::Asf3, bridge, nodes, points);
    if let FeatureKind::Road { layer: l, .. } = &mut f.kind {
        *l = layer;
    }
    f
}

#[test]
fn a_bridge_over_a_road_is_found_without_a_shared_node() {
    // the road runs east, the bridge north over it, at (100, 0); the bridge is the second way
    let features = [
        road(1, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)]),
        layered(2, true, 1, &[3, 4], &[(100.0, -60.0), (100.0, 40.0)]),
    ];
    let g = build_graph(&features);
    let found = over_crossings(&g);
    assert_eq!(found.len(), 1);
    let c = &found[0];
    assert!(g.stretches[c.upper].bridge && !g.stretches[c.lower].bridge);
    assert!((c.at.0 - 100.0).abs() < 1e-6 && c.at.1.abs() < 1e-6);
    assert!((c.upper_s - 60.0).abs() < 1e-6, "{}", c.upper_s);
    assert!((c.lower_s - 200.0).abs() < 1e-6, "{}", c.lower_s);
}

#[test]
fn an_over_crossing_has_the_angle_between_the_lines_whichever_way_they_run() {
    // square: a right angle; at 45 degrees: a quarter of a right angle either way round
    for (dir, expected) in [
        ((0.0, 1.0), std::f64::consts::FRAC_PI_2),
        ((0.0, -1.0), std::f64::consts::FRAC_PI_2),
        ((1.0, 1.0), std::f64::consts::FRAC_PI_4),
        ((-1.0, 1.0), std::f64::consts::FRAC_PI_4),
        ((1.0, -1.0), std::f64::consts::FRAC_PI_4),
    ] {
        let features = [
            road(1, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)]),
            layered(
                2,
                true,
                1,
                &[3, 4],
                &[(-50.0 * dir.0, -50.0 * dir.1), (50.0 * dir.0, 50.0 * dir.1)],
            ),
        ];
        let found = over_crossings(&build_graph(&features));
        assert_eq!(found.len(), 1);
        assert!(
            (found[0].angle - expected).abs() < 1e-9,
            "{dir:?}: {}",
            found[0].angle
        );
    }
}

#[test]
fn a_road_that_leaves_the_bridges_node_and_only_forks_from_it_is_no_crossing() {
    // the bridge runs east from node 2 at the origin to node 3 at (40, 0); a road leaves node 3 at 8, 30, 59 and
    // 90 degrees from the bridge's line, back onto the deck or away from it: the two meet at the node and part
    let bridge = layered(1, true, 1, &[2, 3], &[(0.0, 0.0), (40.0, 0.0)]);
    for degrees in [8.0_f64, 30.0, 59.0, 90.0, 172.0] {
        let a = degrees.to_radians();
        let to = (40.0 - 100.0 * a.cos(), -100.0 * a.sin());
        let g = build_graph(&[bridge.clone(), road(2, &[3, 4], &[(40.0, 0.0), to])]);
        assert_eq!(over_crossings(&g).len(), 0, "{degrees}");
    }
}

#[test]
fn a_road_that_leaves_the_bridges_node_loops_and_crosses_its_line_is_found_where_it_crosses() {
    // the bridge runs east from node 2; the road leaves the same node to the north, turns east and south and crosses
    // the bridge's line 8 m along it, square
    let g = build_graph(&[
        layered(1, true, 1, &[2, 3], &[(0.0, 0.0), (40.0, 0.0)]),
        feature(
            2,
            Family::Mud,
            false,
            &[2, 11, 12, 13],
            &[(0.0, 0.0), (0.0, 20.0), (8.0, 20.0), (8.0, -20.0)],
        ),
    ]);
    let found = over_crossings(&g);
    assert_eq!(found.len(), 1, "{found:?}");
    let c = &found[0];
    assert!(g.stretches[c.upper].bridge && !g.stretches[c.lower].bridge);
    assert!((c.upper_s - 8.0).abs() < 1e-6, "{}", c.upper_s);
    assert!((c.at.0 - 8.0).abs() < 1e-6 && c.at.1.abs() < 1e-6);
    assert!((c.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
}

#[test]
fn roads_crossing_at_a_shared_node_are_not_an_over_crossing() {
    let features = [
        road(1, &[1, 2, 3], &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)]),
        layered(
            2,
            true,
            1,
            &[4, 2, 5],
            &[(0.0, -50.0), (0.0, 0.0), (0.0, 50.0)],
        ),
    ];
    assert_eq!(over_crossings(&build_graph(&features)).len(), 0);
}

#[test]
fn an_untagged_crossing_or_a_tunnel_is_not_an_over_crossing() {
    let a = road(1, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)]);
    let b = road(2, &[3, 4], &[(0.0, -50.0), (0.0, 50.0)]);
    assert_eq!(over_crossings(&build_graph(&[a.clone(), b])).len(), 0);
    let mut t = layered(2, false, -1, &[3, 4], &[(0.0, -50.0), (0.0, 50.0)]);
    if let FeatureKind::Road { tunnel, .. } = &mut t.kind {
        *tunnel = true;
    }
    assert_eq!(over_crossings(&build_graph(&[a, t])).len(), 0);
}

#[test]
fn of_two_bridges_the_higher_layer_is_the_upper() {
    let features = [
        layered(1, true, 1, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)]),
        layered(2, true, 2, &[3, 4], &[(0.0, -50.0), (0.0, 50.0)]),
    ];
    let g = build_graph(&features);
    let found = over_crossings(&g);
    assert_eq!(found.len(), 1);
    assert_eq!(g.stretches[found[0].upper].layer, 2);
}

/// One way: 100 m east, a U-turn of radius 4 m to the north, 100 m west. Its nodes are 1 to the number
/// of points.
fn u_turn_way() -> Feature {
    let mut points: Vec<(f64, f64)> = (0..=10)
        .map(|i| (-100.0 + 10.0 * f64::from(i), 0.0))
        .collect();
    points.extend((1..30).map(|i| {
        let t = std::f64::consts::PI * f64::from(i) / 30.0;
        (4.0 * t.sin(), 4.0 - 4.0 * t.cos())
    }));
    points.extend((0..=10).map(|i| (-10.0 * f64::from(i), 8.0)));
    let nodes: Vec<i64> = (1..=i64::try_from(points.len()).unwrap()).collect();
    road(1, &nodes, &points)
}

#[test]
fn a_bridge_span_that_starts_in_a_bend_keeps_the_road_one_chain() {
    let g = build_graph(&[u_turn_way()]);
    assert_eq!(g.stretches.len(), 1);
    // the middle of the bend: the road turns by 57 degrees on each side within 4 m
    let apex = 100.0 + 2.0 * std::f64::consts::PI;
    let out = with_bridge_spans(
        &g,
        &[BridgeSpan {
            stretch: 0,
            from_m: apex,
            to_m: apex + 40.0,
        }],
    );
    assert_eq!(out.stretches.len(), 3, "{:?}", ids(&out));
    let c = chain_ids(&out);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].len(), 3, "{c:?}");
}

#[test]
fn two_dead_ends_drawn_into_one_node_stay_apart() {
    // two arms of one family that leave the node 10 degrees apart: a bend of 170 degrees
    // (the second one is a bridge, so that the way is not simply one stretch)
    let g = build_graph(&[
        feature(
            1,
            Family::Asf3,
            false,
            &[0, 10],
            &[(0.0, 0.0), (0.0, 100.0)],
        ),
        feature(2, Family::Asf3, true, &[0, 20], &[(0.0, 0.0), (17.4, 98.5)]),
    ]);
    let c = chain_ids(&g);
    assert_eq!(c.len(), 2, "{c:?}");
}

// ---- the sidepath tags ----

/// A road feature, with `foot=use_sidepath` when `use_sidepath`.
fn tagged(way: i64, nodes: &[i64], points: &[(f64, f64)], use_sidepath: bool) -> Feature {
    let mut f = road(way, nodes, points);
    if let FeatureKind::Road {
        use_sidepath: u, ..
    } = &mut f.kind
    {
        *u = use_sidepath;
    }
    f
}

#[test]
fn the_use_sidepath_tag_reaches_the_stretch_and_does_not_cut_it() {
    let g = build_graph(&[road(1, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)])]);
    assert!(!g.stretches[0].use_sidepath);
    // two ways, one tagged, joined at a plain joint: one stretch that carries the tag
    let g = build_graph(&[
        tagged(1, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)], true),
        tagged(2, &[2, 3], &[(50.0, 0.0), (100.0, 0.0)], false),
    ]);
    assert_eq!(ids(&g), vec!["1:1-3"]);
    assert!(g.stretches[0].use_sidepath);
}

#[test]
fn a_cut_piece_keeps_the_use_sidepath_tag_of_its_stretch() {
    let g = build_graph(&[
        tagged(1, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)], true),
        way(2, Family::Asf3, &[3, 4], &[(0.0, 1.0), (100.0, 1.0)]),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(dropped.len(), 1, "{out:?}");
    let rest: Vec<_> = out
        .stretches
        .iter()
        .filter(|s| s.id.starts_with("1:"))
        .collect();
    assert_ne!(rest.len(), 0);
    assert!(rest.iter().all(|s| s.use_sidepath), "{rest:?}");
}

// ---- the metres of a stretch whose way is tagged paved or unpaved ----

fn with_paving(mut f: Feature, paving: Paving) -> Feature {
    if let FeatureKind::Road { paving: p, .. } = &mut f.kind {
        *p = Some(paving);
    }
    f
}

/// The graph with the two surface fields cleared, to compare it with one built without the tags.
fn without_metres(g: &RoadGraph) -> RoadGraph {
    let mut g = g.clone();
    for s in &mut g.stretches {
        s.paved_m = 0.0;
        s.unpaved_m = 0.0;
    }
    g
}

#[test]
fn ways_of_one_stretch_count_their_own_metres() {
    let plain = [
        road(1, &[1, 2], &[(0.0, 0.0), (30.0, 0.0)]),
        road(2, &[2, 3], &[(30.0, 0.0), (50.0, 0.0)]),
    ];
    let tagged = [
        with_paving(plain[0].clone(), Paving::Paved),
        with_paving(plain[1].clone(), Paving::Unpaved),
    ];
    let g = build_graph(&tagged);
    assert_eq!(ids(&g), vec!["1:1-3"]);
    assert!(
        (g.stretches[0].paved_m - 30.0).abs() < 1e-6,
        "{:?}",
        g.stretches[0]
    );
    assert!(
        (g.stretches[0].unpaved_m - 20.0).abs() < 1e-6,
        "{:?}",
        g.stretches[0]
    );
    // the tags cut nothing and change nothing else
    assert_eq!(without_metres(&g), build_graph(&plain));
}

#[test]
fn a_way_without_the_tag_counts_for_neither() {
    let g = build_graph(&[
        with_paving(road(1, &[1, 2], &[(0.0, 0.0), (30.0, 0.0)]), Paving::Paved),
        road(2, &[2, 3], &[(30.0, 0.0), (50.0, 0.0)]),
    ]);
    assert_eq!(g.stretches.len(), 1);
    assert!((g.stretches[0].paved_m - 30.0).abs() < 1e-6);
    assert!(g.stretches[0].unpaved_m.abs() < 1e-6);
}

/// Every stretch of an all-asphalt graph has all of its metres paved, whatever was done to its line.
fn all_paved(g: &RoadGraph) {
    assert_ne!(g.stretches.len(), 0);
    for s in &g.stretches {
        let l = len(s);
        assert!(
            (s.paved_m - l).abs() < 1e-6,
            "{}: {} of {l}",
            s.id,
            s.paved_m
        );
        assert!(s.unpaved_m.abs() < 1e-9, "{}: {}", s.id, s.unpaved_m);
    }
}

#[test]
fn a_cut_stretch_shares_its_metres_in_proportion() {
    // 100 m paved, then 100 m unpaved, one stretch of 200 m
    let g = build_graph(&[
        with_paving(road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]), Paving::Paved),
        with_paving(
            road(2, &[2, 3], &[(100.0, 0.0), (200.0, 0.0)]),
            Paving::Unpaved,
        ),
    ]);
    assert_eq!(g.stretches.len(), 1);
    let span = |from_m, to_m| BridgeSpan {
        stretch: 0,
        from_m,
        to_m,
    };
    let out = with_bridge_spans(&g, &[span(50.0, 150.0)]);
    assert_eq!(out.stretches.len(), 3);
    let (p, u): (f64, f64) = out
        .stretches
        .iter()
        .fold((0.0, 0.0), |a, s| (a.0 + s.paved_m, a.1 + s.unpaved_m));
    assert!(
        (p - 100.0).abs() < 1e-9 && (u - 100.0).abs() < 1e-9,
        "{p} {u}"
    );
    for s in &out.stretches {
        let share = len(s) / 200.0;
        assert!((s.paved_m - 100.0 * share).abs() < 1e-9, "{s:?}");
        assert!((s.unpaved_m - 100.0 * share).abs() < 1e-9, "{s:?}");
    }
}

#[test]
fn a_dropped_duplicate_leaves_the_metres_of_what_is_kept() {
    let paved = |f: Feature| with_paving(f, Paving::Paved);
    let g = build_graph(&[
        paved(way(1, Family::Grav, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)])),
        paved(way(2, Family::Asf3, &[3, 4], &[(0.0, 1.0), (100.0, 1.0)])),
    ]);
    let (out, dropped) = drop_duplicates(&g);
    assert_eq!(dropped.len(), 1);
    assert!(out.stretches.len() >= 2);
    all_paved(&out);
}

#[test]
fn an_unpaved_stretch_stays_unpaved_when_cut() {
    let g = build_graph(&[with_paving(
        road(1, &[1, 2], &[(0.0, 0.0), (200.0, 0.0)]),
        Paving::Unpaved,
    )]);
    let out = with_bridge_spans(
        &g,
        &[BridgeSpan {
            stretch: 0,
            from_m: 80.0,
            to_m: 110.0,
        }],
    );
    for s in &out.stretches {
        assert!((s.unpaved_m - len(s)).abs() < 1e-9 && s.paved_m.abs() < 1e-9);
    }
}

#[test]
fn the_untagged_metres_are_what_no_way_tags_and_never_negative() {
    let g = build_graph(&[
        with_paving(road(1, &[1, 2], &[(0.0, 0.0), (30.0, 0.0)]), Paving::Paved),
        road(2, &[2, 3], &[(30.0, 0.0), (50.0, 0.0)]),
    ]);
    assert!((g.stretches[0].untagged_m() - 20.0).abs() < 1e-6);
    // rounding in the sums can leave a fully tagged stretch a hair over its length
    let mut s = g.stretches[0].clone();
    s.paved_m = len(&s) + 1e-13;
    s.unpaved_m = 0.0;
    assert!(s.untagged_m().abs() < 1e-12 && s.untagged_m() >= 0.0);
}

// --- underpasses ----------------------------------------------------------------------------------------------

/// A way of `family` with its tunnel tag set (and its layer).
fn tunnel_way(
    way: i64,
    family: Family,
    layer: i8,
    nodes: &[i64],
    points: &[(f64, f64)],
) -> Feature {
    let mut f = feature(way, family, false, nodes, points);
    if let FeatureKind::Road {
        tunnel, layer: l, ..
    } = &mut f.kind
    {
        *tunnel = true;
        *l = layer;
    }
    f
}

/// A bridge along y = 0 and a tunnel square under it at x = 20: the tunnel is `length` metres long, its two halves
/// are plain roads of the same surface on either side of it, and `crossing_road` adds a plain road across the
/// tunnel at the same place (a short tunnel that no bridge spans).
fn under_a_bridge(length: f64, crossing_road: bool) -> Vec<Feature> {
    let half = length / 2.0;
    let mut features = vec![
        feature(1, Family::Asf2, false, &[1, 2], &[(-50.0, 0.0), (0.0, 0.0)]),
        feature(2, Family::Asf2, true, &[2, 3], &[(0.0, 0.0), (40.0, 0.0)]),
        feature(3, Family::Asf2, false, &[3, 4], &[(40.0, 0.0), (90.0, 0.0)]),
        tunnel_way(4, Family::Grav, -1, &[5, 6], &[(20.0, -half), (20.0, half)]),
        feature(
            5,
            Family::Grav,
            false,
            &[7, 5],
            &[(20.0, -half), (20.0, -half - 50.0)],
        ),
        feature(
            6,
            Family::Grav,
            false,
            &[6, 8],
            &[(20.0, half), (20.0, half + 50.0)],
        ),
    ];
    if crossing_road {
        features.push(feature(
            9,
            Family::Asf3,
            false,
            &[9, 10],
            &[(-30.0, 2.0), (70.0, 2.0)],
        ));
    }
    features
}

/// The index of the bridge stretch of `graph`, by its way id.
fn bridge_at(graph: &RoadGraph, way: i64) -> usize {
    let id = format!("{way}:");
    graph
        .stretches
        .iter()
        .position(|s| s.id.starts_with(&id) && s.bridge)
        .unwrap()
}

#[test]
fn a_short_tunnel_under_a_bridge_is_an_underpass_below_it() {
    let g = build_graph(&under_a_bridge(30.0, false));
    let bridge = bridge_at(&g, 2);
    // the tunnel keeps a bridge off it, so nothing is found under the bridge before it is opened
    let under = crossings_under(&g, bridge);
    assert!(under.is_empty(), "{under:?}");
    assert_eq!(g.stretches.iter().filter(|s| s.tunnel).count(), 1);
    let (opened, changed) = open_underpasses(&g);
    assert_eq!(changed, vec!["4:5-6".to_string()]);
    assert_eq!(opened.stretches.iter().filter(|s| s.tunnel).count(), 0);
    let under = crossings_under(&opened, bridge);
    assert_eq!(under.len(), 1, "{under:?}");
    let lower = &opened.stretches[under[0].lower];
    assert_eq!(lower.id, "4:5-6");
    assert!((len(lower) - 30.0).abs() < 1e-6);
    // the underpass is a road of the graph, so the bridge is found over it both ways round
    assert!(over_crossings(&opened).iter().any(|c| c.upper == bridge));
}

#[test]
fn a_long_tunnel_under_a_bridge_stays_a_tunnel() {
    let g = build_graph(&under_a_bridge(UNDERPASS_MAX_M + 20.0, false));
    let bridge = bridge_at(&g, 2);
    let (opened, changed) = open_underpasses(&g);
    assert!(changed.is_empty(), "{changed:?}");
    assert_eq!(opened, g);
    let under = crossings_under(&opened, bridge);
    assert!(under.is_empty(), "{under:?}");
}

#[test]
fn a_short_tunnel_that_crosses_no_bridge_stays_a_tunnel() {
    // no bridge anywhere: the plain road that crosses the tunnel is no bridge, so the tunnel is no underpass
    let features: Vec<Feature> = under_a_bridge(30.0, true)
        .into_iter()
        .filter(|f| f.way_id != 2)
        .collect();
    let g = build_graph(&features);
    let (opened, changed) = open_underpasses(&g);
    assert!(changed.is_empty(), "{changed:?}");
    assert_eq!(opened, g);
    assert_eq!(opened.stretches.iter().filter(|s| s.tunnel).count(), 1);
}

// --- low crossings --------------------------------------------------------------------------------------------

/// A bridge along x = 0 from y = -40 to y = 40, with 60 m of the same road at each end, and a plain road square
/// across it at each of `crossings` (y values).
fn bridge_over_roads(crossings: &[f64]) -> Vec<Feature> {
    let mut features = vec![
        feature(
            1,
            Family::Asf2,
            false,
            &[1, 2],
            &[(0.0, -100.0), (0.0, -40.0)],
        ),
        feature(2, Family::Asf2, true, &[2, 3], &[(0.0, -40.0), (0.0, 40.0)]),
        feature(
            3,
            Family::Asf2,
            false,
            &[3, 4],
            &[(0.0, 40.0), (0.0, 100.0)],
        ),
    ];
    for (k, &y) in crossings.iter().enumerate() {
        let way = 10 + i64::try_from(k).unwrap_or(0);
        let nodes = [100 + 2 * way, 101 + 2 * way];
        features.push(road(way, &nodes, &[(-50.0, y), (50.0, y)]));
    }
    features
}

#[test]
fn a_bridge_that_stands_below_the_limit_meets_every_road_it_crosses() {
    // flat ground: the bridge's line stands 0 m above each road below it, so the bridge and both roads are cut at the
    // crossings and meet in one node each
    let g = build_graph(&bridge_over_roads(&[-20.0, 20.0]));
    let water = BridgeWater {
        lines: &[],
        in_water: &|_| false,
        upper: &[],
    };
    assert_eq!(over_crossings(&g).len(), 2, "{:?}", ids(&g));
    let (out, levelled) = level_low_crossings(&g, &|_| 0.0, &water);
    assert_eq!(levelled.len(), 2, "{levelled:?}");
    // the list is sorted by the bridge and the road it crossed, and names the height the bridge stood at
    assert!(levelled.iter().all(|l| l.bridge == "2:2-3"), "{levelled:?}");
    assert!(levelled.iter().all(|l| l.height_m == 0.0), "{levelled:?}");
    let mut roads: Vec<&str> = levelled.iter().map(|l| l.road.as_str()).collect();
    roads.sort_unstable();
    roads.dedup();
    assert_eq!(roads.len(), 2, "{levelled:?}");
    // the bridge is in three pieces now, each still a bridge, and each road in two
    let bridges: Vec<&Stretch> = out.stretches.iter().filter(|s| s.bridge).collect();
    assert_eq!(bridges.len(), 3, "{:?}", ids(&out));
    assert!(bridges.iter().all(|s| s.id.starts_with("2:2-3")));
    // both crossings are junctions of four arms now, and no crossing is left over: the roads are joined
    for (y, road_id) in levelled.iter().map(|l| (l.at.1, l.road.clone())) {
        let found = out
            .crossings
            .iter()
            .find(|c| (c.point.0 - 0.0).abs() < 1e-9 && (c.point.1 - y).abs() < 1e-9)
            .unwrap_or_else(|| panic!("no junction at (0, {y}): {:?}", out.crossings));
        assert_eq!(found.stretches.len(), 4, "{found:?}");
        assert_eq!(
            out.stretches
                .iter()
                .filter(|s| s.id.starts_with(&road_id))
                .count(),
            2,
            "{:?}",
            ids(&out)
        );
    }
    assert!(
        over_crossings(&out).is_empty(),
        "{:?}",
        over_crossings(&out)
    );
}

#[test]
fn a_bridge_that_stands_above_the_limit_keeps_its_overpass() {
    // the ground dips 12 m under the crossing, so the bridge's line stands 12 m above the road below it and nothing
    // is levelled
    let g = build_graph(&bridge_over_roads(&[0.0]));
    let ground = |p: (f64, f64)| {
        if p.0.abs() < 6.0 && p.1.abs() < 6.0 {
            -12.0
        } else {
            0.0
        }
    };
    let water = BridgeWater {
        lines: &[],
        in_water: &|_| false,
        upper: &[],
    };
    let (out, levelled) = level_low_crossings(&g, &ground, &water);
    assert!(levelled.is_empty(), "{levelled:?}");
    assert_eq!(out, g);
}

#[test]
fn water_under_the_bridge_keeps_the_crossing_its_overpass() {
    // the same flat ground, but a stream runs under the bridge: water keeps the bridge, whatever its height
    let g = build_graph(&bridge_over_roads(&[0.0]));
    let stream = WaterLine {
        way: 0,
        points: vec![(-10.0, 5.0), (10.0, 5.0)],
        kind: WaterKind::Stream,
        width_m: None,
        intermittent: false,
    };
    let water = BridgeWater {
        lines: std::slice::from_ref(&stream),
        in_water: &|_| false,
        upper: &[],
    };
    let (out, levelled) = level_low_crossings(&g, &|_| 0.0, &water);
    assert!(levelled.is_empty(), "{levelled:?}");
    assert_eq!(out, g);
}

// --- the ramps of a level crossing ------------------------------------------------------------------------------

/// A link: a ramp or slip road of `family` through `nodes`.
fn link(way: i64, family: Family, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let mut feature = feature(way, family, false, nodes, points);
    if let FeatureKind::Road { link, .. } = &mut feature.kind {
        *link = true;
    }
    feature
}

/// A bridge north to south over a road east to west at (0, 0): the two meet level there. A ramp of two link ways runs
/// from a node on the bridge's road at (0, -60), outside the bridge, down to a node on the road below at (20, 0) (the
/// graph joins the two ways into one stretch, `<way>:5-7`); its middle is at (10, -30).
fn crossing_with_a_ramp() -> Vec<Feature> {
    vec![
        // the bridge's road, north to south
        feature(
            1,
            Family::Asf2,
            false,
            &[1, 5],
            &[(0.0, -100.0), (0.0, -60.0)],
        ),
        feature(
            6,
            Family::Asf2,
            false,
            &[5, 2],
            &[(0.0, -60.0), (0.0, -40.0)],
        ),
        feature(2, Family::Asf2, true, &[2, 3], &[(0.0, -40.0), (0.0, 40.0)]),
        feature(
            3,
            Family::Asf2,
            false,
            &[3, 4],
            &[(0.0, 40.0), (0.0, 100.0)],
        ),
        // the road below, east to west, with a node at (20, 0) for the ramp
        road(10, &[20, 7], &[(-50.0, 0.0), (20.0, 0.0)]),
        road(11, &[7, 22], &[(20.0, 0.0), (50.0, 0.0)]),
        // the ramp
        link(20, Family::Asf2, &[5, 30], &[(0.0, -60.0), (10.0, -30.0)]),
        link(21, Family::Asf2, &[30, 7], &[(10.0, -30.0), (20.0, 0.0)]),
    ]
}

#[test]
fn the_ramp_of_a_level_crossing_is_dropped() {
    let water = BridgeWater {
        lines: &[],
        in_water: &|_| false,
        upper: &[],
    };
    let g = build_graph(&crossing_with_a_ramp());
    assert!(
        ids(&g).iter().any(|id| id.starts_with("20:")),
        "{:?}",
        ids(&g)
    );
    let (levelled_graph, levelled) = level_low_crossings(&g, &|_| 0.0, &water);
    assert_eq!(levelled.len(), 1, "{levelled:?}");
    let (out, dropped) = drop_levelled_ramps(&levelled_graph, &levelled);
    // one ramp, named by its lowest stretch id, with the crossing it served and its middle
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    let ramp = &dropped[0];
    assert_eq!(ramp.ramp, "20:5-7", "{ramp:?}");
    assert_eq!(ramp.bridge, "2:2-3", "{ramp:?}");
    assert_eq!(ramp.road, "10:7-20", "{ramp:?}");
    assert!(
        (ramp.at.0 - 10.0).abs() < 1.0 && (ramp.at.1 + 30.0).abs() < 1.0,
        "{ramp:?}"
    );
    // both link stretches are gone and the two roads are left
    assert!(out.stretches.iter().all(|s| !s.link), "{:?}", ids(&out));
    assert!(
        ids(&out).iter().any(|id| id.starts_with("10:")),
        "{:?}",
        ids(&out)
    );
    assert!(
        ids(&out).iter().any(|id| id.starts_with("2:")),
        "{:?}",
        ids(&out)
    );
    // a graph without a levelled crossing drops nothing
    let (plain, none) = drop_levelled_ramps(&g, &[]);
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(plain, g);
    // and a level crossing drops nothing twice
    let (again, twice) = drop_levelled_ramps(&out, &levelled);
    assert!(twice.is_empty(), "{twice:?}");
    assert_eq!(again, out);
}

#[test]
fn a_ramp_that_serves_a_third_road_stays() {
    // a third road ends on the node where the ramp leaves the road below: the ramp serves it too and stays
    let mut features = crossing_with_a_ramp();
    features.push(road(30, &[7, 40], &[(20.0, 0.0), (40.0, -40.0)]));
    let water = BridgeWater {
        lines: &[],
        in_water: &|_| false,
        upper: &[],
    };
    let g = build_graph(&features);
    let (levelled_graph, levelled) = level_low_crossings(&g, &|_| 0.0, &water);
    assert_eq!(levelled.len(), 1, "{levelled:?}");
    let (out, dropped) = drop_levelled_ramps(&levelled_graph, &levelled);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(out, levelled_graph);
    assert!(
        ids(&out).iter().any(|id| id.starts_with("20:")),
        "{:?}",
        ids(&out)
    );
}

#[test]
fn a_ramp_between_two_roads_that_do_not_cross_level_stays() {
    // the bridge stands 12 m above the road below it, so nothing is levelled and its ramp is needed
    let water = BridgeWater {
        lines: &[],
        in_water: &|_| false,
        upper: &[],
    };
    let g = build_graph(&crossing_with_a_ramp());
    let ground = |p: (f64, f64)| {
        if p.0.abs() < 6.0 && p.1.abs() < 6.0 {
            -12.0
        } else {
            0.0
        }
    };
    let (levelled_graph, levelled) = level_low_crossings(&g, &ground, &water);
    assert!(levelled.is_empty(), "{levelled:?}");
    let (out, dropped) = drop_levelled_ramps(&levelled_graph, &levelled);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(out, levelled_graph);
}

// ---- the direction ----

/// A road feature with the given `oneway`.
fn directed(way: i64, nodes: &[i64], points: &[(f64, f64)], value: Oneway) -> Feature {
    let mut f = road(way, nodes, points);
    if let FeatureKind::Road { oneway, .. } = &mut f.kind {
        *oneway = value;
    }
    f
}

#[test]
fn a_stretch_stored_against_its_way_turns_its_direction() {
    let g = build_graph(&[directed(
        1,
        &[9, 5],
        &[(50.0, 0.0), (0.0, 0.0)],
        Oneway::Forward,
    )]);
    assert_eq!(g.stretches.len(), 1);
    let s = &g.stretches[0];
    assert_eq!((s.start, s.end), (5, 9));
    assert_eq!(s.oneway, Oneway::Backward);
}

#[test]
fn the_direction_cuts_a_stretch() {
    let g = build_graph(&[
        directed(1, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)], Oneway::Forward),
        directed(2, &[2, 3], &[(50.0, 0.0), (100.0, 0.0)], Oneway::No),
    ]);
    assert_eq!(g.stretches.len(), 2, "{:?}", ids(&g));
}

#[test]
fn opposed_directions_meeting_head_on_cut_and_agreeing_ones_join() {
    // 1 -> 2 and 3 -> 2 meet head on: two stretches
    let g = build_graph(&[
        directed(1, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)], Oneway::Forward),
        directed(1, &[3, 2], &[(100.0, 0.0), (50.0, 0.0)], Oneway::Forward),
    ]);
    assert_eq!(g.stretches.len(), 2, "{:?}", ids(&g));
    // 1 -> 2 -> 3 runs through: one stretch, forward
    let g = build_graph(&[
        directed(1, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)], Oneway::Forward),
        directed(1, &[2, 3], &[(50.0, 0.0), (100.0, 0.0)], Oneway::Forward),
    ]);
    assert_eq!(g.stretches.len(), 1);
    assert_eq!(g.stretches[0].oneway, Oneway::Forward);
}

/// A line from (0, 0) at `deg` from the +x axis, `len` m long.
fn ray(deg: f64, len: f64) -> Vec<(f64, f64)> {
    let (s, c) = deg.to_radians().sin_cos();
    vec![(0.0, 0.0), (len * c, len * s)]
}

fn angles(before: f64, after: f64, arms: &[f64]) -> JunctionAngles {
    let lines: Vec<Vec<(f64, f64)>> = arms.iter().map(|a| ray(*a, 100.0)).collect();
    let refs: Vec<&[(f64, f64)]> = lines.iter().map(Vec::as_slice).collect();
    junction_angles(&ray(before, 100.0), &ray(after, 100.0), &refs).unwrap()
}

#[test]
fn a_square_t_reads_zero_and_ninety() {
    let a = angles(180.0, 0.0, &[90.0]);
    assert!(
        a.bend_deg.abs() < 1e-9 && (a.arm_deg[0] - 90.0).abs() < 1e-9,
        "{a:?}"
    );
    assert!(a.fits());
}

#[test]
fn the_window_is_seventy_to_a_hundred_and_ten_inclusive() {
    for (arm, fits) in [
        (70.0, true),
        (110.0, true),
        (69.5, false),
        (110.5, false),
        (270.0, true),
        (30.0, false),
    ] {
        assert_eq!(angles(180.0, 0.0, &[arm]).fits(), fits, "{arm}");
    }
    // an X: both arms have to fit
    assert!(angles(180.0, 0.0, &[72.0, 252.0]).fits());
    assert!(!angles(180.0, 0.0, &[72.0, 225.0]).fits());
}

#[test]
fn a_bend_of_ten_degrees_does_not_fit() {
    assert!((angles(180.0, 9.0, &[94.5]).bend_deg - 9.0).abs() < 1e-9);
    assert!(angles(180.0, 9.0, &[94.5]).fits());
    assert!(!angles(180.0, 10.0, &[95.0]).fits());
    assert!(!angles(180.0, -25.0, &[77.5]).fits());
}

#[test]
fn the_arm_is_measured_against_the_axis_of_the_piece() {
    // through road kinked by 8 degrees: the axis is 4 degrees, an arm at 94 leaves square to it
    assert!((angles(180.0, 8.0, &[94.0]).arm_deg[0] - 90.0).abs() < 1e-6);
}

#[test]
fn a_kink_at_the_node_does_not_decide_the_arm() {
    // 2 m at 40 degrees, then square: the point 12.5 m out is what counts
    let arm = vec![(0.0, 0.0), (1.53, 1.29), (1.53, 60.0)];
    let a = junction_angles(&ray(180.0, 50.0), &ray(0.0, 50.0), &[&arm]).unwrap();
    assert!((70.0..=110.0).contains(&a.arm_deg[0]), "{a:?}");
}

#[test]
fn a_curve_of_forty_metres_reads_about_nine_degrees() {
    // points every degree on a circle of radius 40 through the origin, tangent to the x axis
    let arc = |sign: f64| -> Vec<(f64, f64)> {
        (0..=30)
            .map(|i| {
                let t = f64::from(i).to_radians();
                (sign * 40.0 * t.sin(), 40.0 * (1.0 - t.cos()))
            })
            .collect()
    };
    let a = junction_angles(&arc(-1.0), &arc(1.0), &[&ray(270.0, 50.0)]).unwrap();
    assert!((a.bend_deg - 8.95).abs() < 0.3, "{a:?}");
}

#[test]
fn a_short_line_is_measured_to_its_end() {
    let a = junction_angles(&ray(180.0, 3.0), &ray(10.0, 100.0), &[&ray(90.0, 4.0)]).unwrap();
    assert!(
        (a.bend_deg - 10.0).abs() < 1e-9 && a.arm_deg[0].is_finite(),
        "{a:?}"
    );
}

#[test]
fn lines_without_a_direction_give_none() {
    let dot = vec![(0.0, 0.0)];
    let twice = vec![(0.0, 0.0), (0.0, 0.0)];
    let nan = vec![(0.0, 0.0), (f64::NAN, 1.0)];
    for bad in [&dot, &twice, &nan, &Vec::new()] {
        assert!(junction_angles(bad, &ray(0.0, 50.0), &[&ray(90.0, 50.0)]).is_none());
        assert!(junction_angles(&ray(180.0, 50.0), &ray(0.0, 50.0), &[bad]).is_none());
    }
}

/// A road tagged `highway=unclassified` (held as the tertiary family, like the tertiary road before it).
fn unclassified_road(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let mut f = road(way, nodes, points);
    if let FeatureKind::Road { unclassified, .. } = &mut f.kind {
        *unclassified = true;
    }
    f
}

#[test]
fn a_tertiary_road_going_on_as_an_unclassified_one_is_one_stretch() {
    // the tag decides only the barriers at a level crossing: it must not cut the road into two stretches
    let g = build_graph(&[
        road(1, &[1, 2, 3], &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)]),
        unclassified_road(2, &[3, 4, 5], &[(100.0, 0.0), (150.0, 0.0), (200.0, 0.0)]),
    ]);
    assert_eq!(ids(&g), vec!["1:1-5"]);
    assert!(g.crossings.is_empty(), "{:?}", g.crossings);
    // partly tertiary: the stretch counts as tertiary, so a level crossing on it keeps its barriers
    assert!(!g.stretches[0].unclassified);
    assert!(naves_core::rail::has_barriers(
        g.stretches[0].family,
        g.stretches[0].unclassified,
        g.stretches[0].small_street
    ));
}

/// A road tagged `highway=service` (held as the same family as the residential road before it).
fn service_road(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    let mut f = road(way, nodes, points);
    if let FeatureKind::Road { service, .. } = &mut f.kind {
        *service = true;
    }
    f
}

#[test]
fn a_residential_road_going_on_as_a_service_one_is_one_stretch() {
    // the tag decides only whether the corridor step may cut the road out of a railway's bed: it must not cut the road
    // into two stretches (a new degree-2 node and new pieces for every map that has such a join)
    let g = build_graph(&[
        road(1, &[1, 2, 3], &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)]),
        service_road(2, &[3, 4, 5], &[(100.0, 0.0), (150.0, 0.0), (200.0, 0.0)]),
    ]);
    assert_eq!(ids(&g), vec!["1:1-5"]);
    assert!(g.crossings.is_empty(), "{:?}", g.crossings);
    // partly a service road: the stretch is no service road all along, so it is no minor road to cut out
    assert!(!g.stretches[0].service);
}

#[test]
fn a_stretch_that_is_a_service_road_all_along_is_one() {
    let g = build_graph(&[
        service_road(1, &[1, 2, 3], &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)]),
        service_road(2, &[3, 4, 5], &[(100.0, 0.0), (150.0, 0.0), (200.0, 0.0)]),
    ]);
    assert_eq!(ids(&g), vec!["1:1-5"]);
    assert!(g.stretches[0].service);
}

#[test]
fn a_stretch_that_is_unclassified_all_along_has_no_barriers() {
    let g = build_graph(&[
        unclassified_road(1, &[1, 2, 3], &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)]),
        unclassified_road(2, &[3, 4, 5], &[(100.0, 0.0), (150.0, 0.0), (200.0, 0.0)]),
    ]);
    assert_eq!(ids(&g), vec!["1:1-5"]);
    assert!(g.stretches[0].unclassified);
    assert!(!naves_core::rail::has_barriers(
        g.stretches[0].family,
        g.stretches[0].unclassified,
        g.stretches[0].small_street
    ));
}

#[test]
fn a_stretch_remembers_every_way_it_was_made_of() {
    let g = build_graph(&[
        road(7, &[1, 2], &[(0.0, 0.0), (50.0, 0.0)]),
        road(5, &[2, 3], &[(50.0, 0.0), (100.0, 0.0)]),
    ]);
    assert_eq!(g.stretches.len(), 1);
    assert_eq!(g.stretches[0].ways, vec![5, 7]);
    assert!(g.stretches[0].id.starts_with("5:"));
}
