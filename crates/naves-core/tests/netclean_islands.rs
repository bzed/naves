// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A traffic island at a junction is collapsed onto the through road.

mod common;

use common::{lens, ring_road, road, road_of, road_with, square, triangle_t};
use naves_core::catalog::Family;
use naves_core::features::Oneway;
use naves_core::netclean::components;
use naves_core::netclean::island::collapse_islands;
use naves_core::roadnet::build_graph;

fn widths(f: Family) -> f64 {
    f.width_m()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn point_of(g: &naves_core::roadnet::RoadGraph, node: i64) -> (f64, f64) {
    g.crossings
        .iter()
        .find(|c| c.node == node)
        .map_or((f64::NAN, f64::NAN), |c| c.point)
}

#[test]
fn a_triangle_at_a_t_becomes_one_junction() {
    let g = build_graph(&triangle_t());
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    let c = &done[0];
    assert_eq!(c.dropped.len(), 2);
    assert!(
        c.dropped
            .iter()
            .all(|id| id.starts_with("3:") || id.starts_with("4:"))
    );
    assert!(!c.midline);
    assert!(near(c.area_m2, 60.0), "{}", c.area_m2);
    assert_eq!(c.moved.len(), 1);
    assert_eq!((c.moved[0].node, c.moved[0].onto), (6, 6));
    assert_eq!(
        c.spine,
        vec![
            g.stretches
                .iter()
                .find(|s| s.id.starts_with("1:2-"))
                .expect("spine")
                .id
                .clone()
        ]
    );
    assert!(near(c.moved[0].by_m, 12.0), "{}", c.moved[0].by_m);
    assert_eq!(c.arms, 3);
    assert!(
        out.stretches
            .iter()
            .all(|s| !s.id.starts_with("3:") && !s.id.starts_with("4:"))
    );
    let at = point_of(&out, 6);
    assert!(near(at.0, 0.0) && near(at.1, 0.0), "{at:?}");
    let crossing = out.crossings.iter().find(|c| c.node == 6).expect("node 6");
    assert_eq!(crossing.stretches.len(), 3);
    assert_eq!(components(&out), 1);
    for s in out
        .stretches
        .iter()
        .filter(|s| s.id.starts_with("1:") || s.id.contains("/island"))
    {
        assert!(s.points.iter().all(|p| p.0.abs() < 1e-9), "{s:?}");
    }
    let two = out
        .stretches
        .iter()
        .find(|s| s.id.starts_with("2:"))
        .expect("way 2");
    assert_eq!(
        two.id,
        g.stretches
            .iter()
            .find(|s| s.id.starts_with("2:"))
            .expect("way 2")
            .id
    );
    let end = if two.end == 6 {
        two.points.last()
    } else {
        two.points.first()
    };
    let end = end.copied().expect("a point");
    assert!(near(end.0, 0.0) && near(end.1, 0.0), "{end:?}");
}

#[test]
fn the_side_road_arrives_along_its_own_line() {
    let mut features = triangle_t();
    features[1] = road_of(Family::Asf2, 2, &[5, 6], &[(-60.0, -12.0), (-12.0, 0.0)]);
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    let at = point_of(&out, 6);
    assert!(near(at.0, 0.0) && near(at.1, 3.0), "{at:?}");
    assert_eq!(components(&out), 1);
}

#[test]
fn a_block_with_free_ground_is_left_alone() {
    let g = build_graph(&square());
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert!(done.is_empty() && kept.is_empty());
}

#[test]
fn an_island_larger_than_the_limit_is_not_tested() {
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (125.0, 1.5), (250.0, 0.0)]),
        road(2, &[1, 2], &[(0.0, 0.0), (125.0, -1.5), (250.0, 0.0)]),
    ]);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert!(done.is_empty() && kept.is_empty());
}

#[test]
fn a_gate_next_to_a_junction_becomes_that_junction() {
    let mut features = triangle_t();
    features.push(road_of(
        Family::Asf2,
        5,
        &[2, 7],
        &[(0.0, -5.0), (40.0, -5.0)],
    ));
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    assert_eq!((done[0].moved[0].node, done[0].moved[0].onto), (6, 2));
    assert_eq!(done[0].arms, 4);
    assert!(out.stretches.iter().all(|s| !s.id.contains("/island")));
    assert_eq!(components(&out), 1);
}

#[test]
fn a_gate_too_far_from_the_through_road_keeps_the_island() {
    let f = Family::Asf1;
    let g = build_graph(&[
        road_of(
            f,
            1,
            &[1, 2, 3, 4],
            &[(0.0, -50.0), (0.0, -5.0), (0.0, 5.0), (0.0, 50.0)],
        ),
        road_of(f, 2, &[5, 6], &[(-60.0, 0.0), (-22.0, 0.0)]),
        road_of(f, 3, &[6, 2], &[(-22.0, 0.0), (0.0, -5.0)]),
        road_of(f, 4, &[6, 3], &[(-22.0, 0.0), (0.0, 5.0)]),
    ]);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].reason, "too_far");
    assert_eq!(kept[0].stretches.len(), 3);
}

#[test]
fn a_held_road_around_the_island_keeps_it() {
    let mut features = triangle_t();
    features[2] = road_with(
        3,
        Family::Asf2,
        Oneway::No,
        false,
        true,
        &[6, 2],
        &[(-12.0, 0.0), (0.0, -5.0)],
    );
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].reason, "fixed_roads");
}

#[test]
fn a_bridge_at_the_gate_keeps_the_island() {
    let mut features = triangle_t();
    features[1] = road_with(
        2,
        Family::Asf2,
        Oneway::No,
        true,
        false,
        &[5, 6],
        &[(-60.0, 0.0), (-12.0, 0.0)],
    );
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert_eq!(done.len(), 0);
    assert_eq!(kept[0].reason, "deck_end");
}

#[test]
fn a_road_drawn_around_an_island_is_one_road() {
    let g = build_graph(&lens());
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    let c = &done[0];
    assert!(c.midline);
    assert_eq!(c.dropped.len(), 2);
    assert_eq!(c.spine, vec!["2/island1".to_string()]);
    assert_eq!(c.moved.len(), 0);
    let mid = out
        .stretches
        .iter()
        .find(|s| s.id == "2/island1")
        .expect("the middle line");
    assert_eq!((mid.start, mid.end), (1, 2));
    assert_eq!(mid.oneway, Oneway::No);
    assert!(
        mid.points.iter().all(|p| p.1.abs() < 1e-2),
        "{:?}",
        mid.points
    );
    assert!(out.stretches.iter().all(|s| !s.id.starts_with("3:")));
    assert_eq!(components(&out), 1);
}

#[test]
fn two_roads_of_different_rank_are_no_twins() {
    let mut features = lens();
    features[2] = road_with(
        3,
        Family::Grav,
        Oneway::Forward,
        false,
        false,
        &[2, 11, 1],
        &[(100.0, 0.0), (50.0, -1.5), (0.0, 0.0)],
    );
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    assert!(!done[0].midline);
    let asf = out
        .stretches
        .iter()
        .find(|s| s.id.starts_with("2:"))
        .expect("the Asf2 side stays");
    assert_eq!(asf.points, vec![(0.0, 0.0), (50.0, 1.5), (100.0, 0.0)]);
    assert!(out.stretches.iter().all(|s| !s.id.starts_with("3:")));
}

#[test]
fn a_degenerate_island_is_kept() {
    let f = Family::Asf2;
    let side = [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)];
    let g = build_graph(&[
        road_of(f, 1, &[0, 1], &[(-50.0, 0.0), (0.0, 0.0)]),
        road_of(f, 2, &[1, 2], &side),
        road_of(f, 3, &[1, 2], &side),
        road_of(f, 4, &[2, 3], &[(100.0, 0.0), (150.0, 0.0)]),
    ]);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(done.len() + kept.len() <= 1);
    if done.is_empty() {
        assert_eq!(out, g);
    }
}

#[test]
fn a_road_that_ends_inside_is_reported() {
    let f = Family::Asf2;
    let mut features = lens();
    for (way, sign) in [(2, 1.0), (3, -1.0)] {
        let k = usize::try_from(way - 2).unwrap_or(0);
        let nodes = if way == 2 {
            vec![1, 10, 2]
        } else {
            vec![2, 11, 1]
        };
        let pts = if way == 2 {
            vec![(0.0, 0.0), (50.0, 4.5 * sign), (100.0, 0.0)]
        } else {
            vec![(100.0, 0.0), (50.0, 4.5 * sign), (0.0, 0.0)]
        };
        features[1 + k] = road_with(way, f, Oneway::Forward, false, false, &nodes, &pts);
    }
    features.push(road_of(f, 5, &[10, 20], &[(50.0, 4.5), (50.0, 1.5)]));
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].reason, "spur_inside");
}

#[test]
fn a_move_that_would_cross_another_road_is_refused() {
    let mut features = triangle_t();
    features.push(road_of(
        Family::Asf2,
        5,
        &[50, 51],
        &[(-6.0, -40.0), (-6.0, 40.0)],
    ));
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].reason, "would_cross");
}

#[test]
fn the_splitter_island_of_a_roundabout_goes_onto_the_ring() {
    let f = Family::Asf1;
    let r = 15.0_f64;
    let at = |deg: f64| (r * deg.to_radians().cos(), r * deg.to_radians().sin());
    // counter-clockwise ring through nodes 21 (45), 22 (135), 23 (225), 24 (315)
    let ring = |way: i64, a: i64, b: i64, from: f64| {
        ring_road(
            f,
            way,
            &[a, 100 + way, b],
            &[at(from), at(from + 45.0), at(from + 90.0)],
        )
    };
    let g = build_graph(&[
        ring(1, 21, 22, 45.0),
        ring(2, 22, 23, 135.0),
        ring(3, 23, 24, 225.0),
        ring(4, 24, 21, 315.0),
        // roads leave at the other two ring nodes, so that the ring has four stretches
        road_of(f, 8, &[21, 40], &[at(45.0), (40.0, 40.0)]),
        road_of(f, 9, &[24, 41], &[at(315.0), (40.0, -40.0)]),
        road_of(f, 5, &[30, 31], &[(-60.0, 0.0), (-20.0, 0.0)]),
        road_with(
            6,
            f,
            Oneway::Forward,
            false,
            false,
            &[22, 31],
            &[at(135.0), (-20.0, 0.0)],
        ),
        road_with(
            7,
            f,
            Oneway::Forward,
            false,
            false,
            &[31, 23],
            &[(-20.0, 0.0), at(225.0)],
        ),
    ]);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    for s in g.stretches.iter().filter(|s| s.roundabout) {
        let o = out
            .stretches
            .iter()
            .find(|o| o.id == s.id)
            .unwrap_or_else(|| {
                panic!(
                    "ring stretch {} in {:?}",
                    s.id,
                    out.stretches
                        .iter()
                        .map(|s| (&s.id, s.start, s.end))
                        .collect::<Vec<_>>()
                )
            });
        assert_eq!(o.points, s.points);
    }
    let approach = out
        .stretches
        .iter()
        .find(|s| s.id.starts_with("5:"))
        .expect("approach");
    assert!(
        [21, 22, 23, 24].contains(&approach.start) || [21, 22, 23, 24].contains(&approach.end),
        "{approach:?}"
    );
    assert!(
        out.stretches
            .iter()
            .all(|s| !s.id.starts_with("6:") && !s.id.starts_with("7:"))
    );
    assert_eq!(components(&out), 1);
}

#[test]
fn an_island_at_the_map_edge_keeps_the_cut_ends() {
    let mut features = triangle_t();
    features[1] = road_of(Family::Asf2, 2, &[-5, 6], &[(-60.0, 0.0), (-12.0, 0.0)]);
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    let side = out
        .stretches
        .iter()
        .find(|s| s.id.starts_with("2:"))
        .expect("side road");
    let cut = if side.start == -5 {
        side.points.first()
    } else {
        side.points.last()
    };
    let at = cut.copied().expect("a point");
    assert_eq!(side.start.min(side.end), -5);
    assert!(near(at.0, -60.0) && near(at.1, 0.0), "{at:?}");
}

#[test]
fn a_gate_at_the_map_edge_is_never_moved() {
    let mut features = triangle_t();
    features[1] = road_of(Family::Asf2, 2, &[5, -6], &[(-60.0, 0.0), (-12.0, 0.0)]);
    features[2] = road_of(Family::Asf2, 3, &[-6, 2], &[(-12.0, 0.0), (0.0, -5.0)]);
    features[3] = road_of(Family::Asf2, 4, &[-6, 3], &[(-12.0, 0.0), (0.0, 5.0)]);
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert_eq!(done.len(), 0);
    assert_eq!(kept[0].reason, "fixed_roads");
}

/// A side road that splits at (-12, 0) into legs which meet the through road at the given heights.
fn fan(heights: &[f64]) -> Vec<naves_core::features::Feature> {
    let ids = 10_i64..;
    let mut nodes = vec![1];
    let mut points = vec![(0.0, -50.0)];
    for (node, y) in ids.clone().zip(heights) {
        nodes.push(node);
        points.push((0.0, *y));
    }
    nodes.push(2);
    points.push((0.0, 50.0));
    let mut out = vec![
        road_of(Family::Asf1, 1, &nodes, &points),
        road_of(Family::Asf2, 2, &[5, 6], &[(-60.0, 0.0), (-12.0, 0.0)]),
    ];
    for ((way, node), y) in (3_i64..).zip(ids).zip(heights) {
        out.push(road_of(
            Family::Asf2,
            way,
            &[6, node],
            &[(-12.0, 0.0), (0.0, *y)],
        ));
    }
    out
}

/// Two slip triangles on both sides of a through road that share the through road's node 12 at (0, -20).
fn two_triangles_sharing_a_node() -> Vec<naves_core::features::Feature> {
    vec![
        road_of(
            Family::Asf1,
            1,
            &[1, 10, 12, 13, 2],
            &[
                (0.0, -80.0),
                (0.0, -30.0),
                (0.0, -20.0),
                (0.0, -10.0),
                (0.0, 50.0),
            ],
        ),
        road_of(Family::Asf2, 2, &[5, 6], &[(-60.0, -25.0), (-12.0, -25.0)]),
        road_of(Family::Asf2, 3, &[6, 10], &[(-12.0, -25.0), (0.0, -30.0)]),
        road_of(Family::Asf2, 4, &[6, 12], &[(-12.0, -25.0), (0.0, -20.0)]),
        road_of(Family::Asf2, 5, &[7, 8], &[(60.0, -15.0), (12.0, -15.0)]),
        road_of(Family::Asf2, 6, &[8, 12], &[(12.0, -15.0), (0.0, -20.0)]),
        road_of(Family::Asf2, 7, &[8, 13], &[(12.0, -15.0), (0.0, -10.0)]),
    ]
}

#[test]
fn two_triangles_sharing_the_middle_leg_leave_no_road_on_the_through_road() {
    let g = build_graph(&fan(&[-5.0, 0.0, 5.0]));
    let legs: Vec<String> = g
        .stretches
        .iter()
        .filter(|s| ["3:", "4:", "5:"].iter().any(|p| s.id.starts_with(p)))
        .map(|s| s.id.clone())
        .collect();
    assert_eq!(legs.len(), 3);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(kept.is_empty(), "{kept:?}");
    assert!(!done.is_empty() && done.len() <= 2, "{done:?}");
    assert_eq!(components(&out), 1);
    for leg in &legs {
        assert!(
            done.iter().any(|d| d.dropped.contains(leg)),
            "{leg} {done:?}"
        );
        assert!(out.stretches.iter().all(|s| &s.id != leg), "{leg}");
    }
    let junctions: Vec<_> = out
        .crossings
        .iter()
        .filter(|c| c.stretches.len() >= 3)
        .collect();
    assert_eq!(junctions.len(), 1, "{junctions:?}");
    for s in out
        .stretches
        .iter()
        .filter(|s| s.points.iter().all(|p| p.0.abs() < 1e-9))
    {
        assert!(
            s.id.starts_with("1:") || s.id.contains("/island"),
            "{}",
            s.id
        );
    }
}

#[test]
fn two_islands_side_by_side_go_in_two_rounds() {
    let g = build_graph(&two_triangles_sharing_a_node());
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(done.len(), 2, "{done:?} {kept:?}");
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(components(&out), 1);
    assert!(out.stretches.len() < g.stretches.len());
}

#[test]
fn what_is_left_after_the_last_round_is_reported() {
    let g = build_graph(&fan(&[-20.0, -10.0, 0.0, 10.0, 20.0, 30.0]));
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(done.len() + kept.len() >= 1, "{done:?} {kept:?}");
    assert_eq!(components(&out), 1);
    for k in &kept {
        assert!(!k.stretches.is_empty() && !k.reason.is_empty(), "{k:?}");
    }
}

/// A through road whose slip triangle has legs of the same class and together hardly longer than its base.
fn flat_triangle(side: Family) -> Vec<naves_core::features::Feature> {
    vec![
        road_of(
            Family::Asf1,
            1,
            &[1, 2, 3, 4],
            &[(0.0, -60.0), (0.0, -20.0), (0.0, 20.0), (0.0, 60.0)],
        ),
        road_of(side, 2, &[5, 6], &[(-60.0, 0.0), (-6.0, 0.0)]),
        road_of(Family::Asf1, 3, &[6, 2], &[(-6.0, 0.0), (0.0, -20.0)]),
        road_of(Family::Asf1, 4, &[6, 3], &[(-6.0, 0.0), (0.0, 20.0)]),
    ]
}

#[test]
fn a_flat_slip_triangle_is_no_lens_and_the_through_road_stays() {
    for side in [Family::Asf1, Family::Asf3] {
        let g = build_graph(&flat_triangle(side));
        let (out, done, _kept) = collapse_islands(&g, &widths);
        assert!(done.iter().all(|c| !c.midline), "{done:?}");
        let through = out
            .stretches
            .iter()
            .find(|s| s.id.starts_with("1:2-"))
            .expect("the through road between the two gates stays");
        assert!(
            through.points.iter().all(|p| p.0.abs() < 1e-9),
            "{through:?}"
        );
    }
}

#[test]
fn two_lenses_of_one_way_get_two_ids() {
    let f = Family::Asf2;
    // way 2 is one side of the lens 1-2 and of the lens 3-4 and runs between them
    let features = vec![
        road_of(f, 1, &[0, 1], &[(-50.0, 0.0), (0.0, 0.0)]),
        road_of(
            f,
            2,
            &[1, 10, 2, 20, 3, 30, 4],
            &[
                (0.0, 0.0),
                (50.0, 1.5),
                (100.0, 0.0),
                (150.0, 0.0),
                (200.0, 0.0),
                (250.0, 1.5),
                (300.0, 0.0),
            ],
        ),
        road_of(f, 3, &[2, 11, 1], &[(100.0, 0.0), (50.0, -1.5), (0.0, 0.0)]),
        road_of(
            f,
            5,
            &[4, 31, 3],
            &[(300.0, 0.0), (250.0, -1.5), (200.0, 0.0)],
        ),
        road_of(f, 4, &[4, 9], &[(300.0, 0.0), (350.0, 0.0)]),
    ];
    let g = build_graph(&features);
    let (out, done, _kept) = collapse_islands(&g, &widths);
    assert_eq!(done.len(), 2, "{done:?}");
    let mut ids: Vec<&String> = out.stretches.iter().map(|s| &s.id).collect();
    let all = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), all, "{ids:?}");
}

#[test]
fn a_gate_never_snaps_onto_the_end_of_a_bridge() {
    let mut features = triangle_t();
    // the through road's node 2 at (0, -5) is the end of a bridge to the south and has one more road
    features[0] = road_of(
        Family::Asf1,
        1,
        &[2, 3, 4],
        &[(0.0, -5.0), (0.0, 5.0), (0.0, 50.0)],
    );
    features.push(road_with(
        7,
        Family::Asf1,
        Oneway::No,
        true,
        false,
        &[1, 2],
        &[(0.0, -50.0), (0.0, -5.0)],
    ));
    features.push(road_of(
        Family::Asf3,
        8,
        &[2, 9],
        &[(0.0, -5.0), (20.0, -5.0)],
    ));
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert!(
        done.iter().all(|c| c.moved.iter().all(|m| m.onto != 2)),
        "{done:?} {kept:?}"
    );
    let side = out.stretches.iter().find(|s| s.id.starts_with("2:"));
    if let Some(side) = side {
        assert!(side.start != 2 && side.end != 2, "{side:?}");
    }
}

#[test]
fn a_boundary_that_is_one_road_is_kept_with_a_reason() {
    // a 3 m block of one road, every second side held so that the four sides stay four stretches
    let corners = [(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)];
    let mut features = Vec::new();
    for (i, (&from, &to)) in corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .enumerate()
    {
        let a = i64::try_from(i + 1).expect("small");
        features.push(road_with(
            a,
            Family::Asf3,
            Oneway::No,
            false,
            i % 2 == 1,
            &[a, a % 4 + 1],
            &[from, to],
        ));
    }
    let g = build_graph(&features);
    let (out, done, kept) = collapse_islands(&g, &widths);
    assert_eq!(out, g);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].reason, "no_spine");
}

#[test]
fn the_middle_line_is_made_of_the_ways_of_both_twins() {
    let g = build_graph(&lens());
    let (out, _, _) = collapse_islands(&g, &widths);
    let mid = out
        .stretches
        .iter()
        .find(|s| s.id == "2/island1")
        .expect("the middle line");
    assert_eq!(mid.ways, vec![2, 3]);
}
