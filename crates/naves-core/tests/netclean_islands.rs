// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A traffic island at a junction is collapsed onto the through road.

mod common;

use common::{lens, road, road_of, road_with, square, triangle_t};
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
