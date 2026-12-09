// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A side road that meets a through road at a flat angle is bent to meet it square.

#![expect(
    clippy::expect_used,
    reason = "test helper code; failing loudly is the point"
)]

mod common;

use common::{deck_road, ring_road, road_of, road_with};
use naves_core::catalog::Family;
use naves_core::features::{Feature, Oneway};
use naves_core::netclean::components;
use naves_core::netclean::square::{
    SQUARE_SHIFT_MAX_M, SQUARE_THROUGH_MAX_DEG, fillet, fillet_with_lead, square_joins,
};
use naves_core::roadnet::{RoadGraph, T_THROUGH_BEND_MAX_DEG, build_graph, junction_angles};

/// The radius of the tightest arc, 10 m for every family.
const TEN: &dyn Fn(Family) -> Option<f64> = &|_| Some(10.0);

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn at_deg(deg: f64, length: f64) -> (f64, f64) {
    let a = deg.to_radians();
    (length * a.cos(), length * a.sin())
}

/// An Asf1 road along x with a node at the origin and a City road from there at `deg` degrees, `length` long.
fn tee(deg: f64, length: f64) -> Vec<Feature> {
    vec![
        road_of(
            Family::Asf1,
            1,
            &[1, 2, 3],
            &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)],
        ),
        road_of(Family::City, 2, &[2, 4], &[(0.0, 0.0), at_deg(deg, length)]),
    ]
}

fn stretch<'a>(g: &'a RoadGraph, way: &str) -> &'a naves_core::roadnet::Stretch {
    g.stretches
        .iter()
        .find(|s| s.id.starts_with(way))
        .expect("stretch")
}

#[test]
fn the_fillet_without_a_lead_at_30_degrees() {
    // lead 0: centre at R / sin 30 = 20 on the through road, node 20 - 10 = 10 from x, the arc leaves the arm
    // R / tan 30 = 17.32 out, at (15.0, 8.660)
    let (c, s) = (30.0_f64.to_radians().cos(), 30.0_f64.to_radians().sin());
    let f = fillet_with_lead((0.0, 0.0), (1.0, 0.0), (c, s), 10.0, 0.0).expect("fillet");
    assert!(
        close(f.node.0, 10.0, 1e-6) && close(f.node.1, 0.0, 1e-6),
        "{f:?}"
    );
    assert!(close(f.leaves_at.0, 15.0, 1e-3) && close(f.leaves_at.1, 8.660, 1e-3));
    assert!(close(f.shift_m, 10.0, 1e-6));
    assert_eq!(f.arc.first(), Some(&f.leaves_at));
    assert_eq!(f.arc.last(), Some(&f.node));
    for p in &f.arc {
        assert!(close((p.0 - 20.0).hypot(p.1), 10.0, 1e-6), "{p:?}");
    }
    for w in f.arc.windows(2) {
        assert!((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) <= 1.0 + 1e-9);
    }
}

#[test]
fn the_fillet_at_30_degrees_with_a_lead_in_of_5_m() {
    // along the through road / square to it: the centre is at (s + R, L), the arc ends at (s, L), the node at (s, 0),
    // the centre is R from the arm's line: s = (R + L cos 30) / sin 30 - R = 2 * (10 + 4.3301) - 10 = 18.6603;
    // the arc leaves the arm (s + R) cos 30 + L sin 30 = 24.8205 + 2.5 = 27.3205 out, at (23.6603, 13.6603)
    let (c, s) = (30.0_f64.to_radians().cos(), 30.0_f64.to_radians().sin());
    let f = fillet_with_lead((0.0, 0.0), (1.0, 0.0), (c, s), 10.0, 5.0).expect("fillet");
    assert!(close(f.shift_m, 18.6603, 1e-3), "{f:?}");
    assert!(close(f.node.0, 18.6603, 1e-3) && close(f.node.1, 0.0, 1e-6));
    assert!(close(f.leaves_at.0, 23.6603, 1e-3) && close(f.leaves_at.1, 13.6603, 1e-3));
    assert_eq!(f.arc.first(), Some(&f.leaves_at));
    assert_eq!(f.arc.last(), Some(&f.node));
    let n = f.arc.len();
    // the lead-in is the last segment: square to the through road, 5 m long
    assert!(close(f.arc[n - 2].0, 18.6603, 1e-3) && close(f.arc[n - 2].1, 5.0, 1e-3));
    for p in &f.arc[..n - 1] {
        assert!(close((p.0 - 28.6603).hypot(p.1 - 5.0), 10.0, 1e-3), "{p:?}");
    }
    // the chosen lead-in is the smallest in half metres that reads at least 75 degrees 12.5 m out
    let chosen = fillet((0.0, 0.0), (1.0, 0.0), (c, s), 10.0).expect("fillet");
    assert!(
        chosen.lead_m > 0.0 && chosen.lead_m < 12.5,
        "{}",
        chosen.lead_m
    );
}

#[test]
fn no_fillet_for_parallel_lines_or_bad_input() {
    let arm = (30.0_f64.to_radians().cos(), 30.0_f64.to_radians().sin());
    assert!(fillet((0.0, 0.0), (1.0, 0.0), (1.0, 0.0), 10.0).is_none());
    assert!(fillet((0.0, 0.0), (1.0, 0.0), arm, 0.0).is_none());
    assert!(fillet((0.0, 0.0), (1.0, 0.0), arm, f64::NAN).is_none());
    assert!(fillet((0.0, 0.0), (1.0, 0.0), (f64::NAN, 1.0), 10.0).is_none());
    assert!(fillet((f64::NAN, 0.0), (1.0, 0.0), arm, 10.0).is_none());
    // leaning away from the through direction
    assert!(fillet((0.0, 0.0), (1.0, 0.0), (-arm.0, arm.1), 10.0).is_none());
}

#[test]
fn a_side_road_at_30_degrees_meets_square() {
    let g = build_graph(&tee(30.0, 100.0));
    let (out, done, kept) = square_joins(&g, TEN);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1, "{done:?}");
    assert!(close(done[0].angle_deg, 30.0, 0.5), "{done:?}");
    // the lead-in adds to the 10 m of the bare arc, and the node is at most the limit from the crossing
    assert!(
        done[0].shift_m > 10.0 && done[0].shift_m <= SQUARE_SHIFT_MAX_M,
        "{done:?}"
    );
    let side = stretch(&out, "2:");
    assert_eq!(side.id, stretch(&g, "2:").id);
    let end = side.points.first().copied().expect("point");
    assert!(
        close(end.0, done[0].shift_m, 1e-6) && close(end.1, 0.0, 1e-6),
        "{end:?}"
    );
    let (a, b) = (side.points[0], side.points[1]);
    let off_axis = (b.0 - a.0).atan2(b.1 - a.1).to_degrees().abs();
    assert!(
        off_axis < 1.0,
        "the last segment is {off_axis} degrees off the y axis"
    );
    for s in out.stretches.iter().filter(|s| s.family == Family::Asf1) {
        assert!(s.points.iter().all(|p| p.1 == 0.0), "{:?}", s.points);
    }
    assert_eq!(components(&out), 1);
    assert_eq!(components(&out), components(&g));
    // the node is a junction of three stretches, and the T rule's own test accepts it
    let node = out
        .crossings
        .iter()
        .find(|c| c.stretches.len() == 3)
        .expect("junction");
    assert!(close(node.point.0, done[0].shift_m, 1e-6));
    let line = |s: &naves_core::roadnet::Stretch| {
        let mut p = s.points.clone();
        if s.start != node.node {
            p.reverse();
        }
        p
    };
    let mut parts: Vec<Vec<(f64, f64)>> = node
        .stretches
        .iter()
        .map(|&i| line(&out.stretches[i]))
        .collect();
    // the side road is the one that does not run along the x axis
    parts.sort_by(|a, b| a[1].1.abs().total_cmp(&b[1].1.abs()));
    let angles = junction_angles(&parts[0], &parts[1], &[parts[2].as_slice()]).expect("angles");
    assert!(angles.fits(), "{angles:?}");
}

#[test]
fn eighty_degrees_is_left_alone() {
    let g = build_graph(&tee(80.0, 100.0));
    let (out, done, kept) = square_joins(&g, TEN);
    assert!(done.is_empty() && kept.is_empty());
    assert_eq!(out, g);
}

#[test]
fn a_side_road_of_higher_rank_than_the_through_road_is_left_alone() {
    let mut f = tee(30.0, 100.0);
    f[0] = road_of(
        Family::Asf3,
        1,
        &[1, 2, 3],
        &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)],
    );
    f[1] = road_of(Family::Asf1, 2, &[2, 4], &[(0.0, 0.0), at_deg(30.0, 100.0)]);
    let g = build_graph(&f);
    let (out, done, kept) = square_joins(&g, TEN);
    assert!(done.is_empty() && kept.is_empty());
    assert_eq!(out, g);
}

#[test]
fn ten_degrees_is_too_far() {
    let g = build_graph(&tee(10.0, 200.0));
    let (out, done, kept) = square_joins(&g, TEN);
    assert!(done.is_empty(), "{done:?}");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].reason, "too_far");
    assert!(close(kept[0].angle_deg, 10.0, 0.5));
    assert_eq!(out, g);
    assert!(10.0_f64 / 10.0_f64.to_radians().sin() - 10.0 > SQUARE_SHIFT_MAX_M);
}

#[test]
fn a_side_road_shorter_than_the_bend_stays() {
    let g = build_graph(&tee(30.0, 12.0));
    let (out, done, kept) = square_joins(&g, TEN);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].reason, "too_short");
    assert_eq!(out, g);
}

#[test]
fn a_join_next_to_another_junction_stays() {
    let mut f = tee(30.0, 100.0);
    f.push(road_of(
        Family::City,
        3,
        &[5, 6],
        &[(15.0, 0.0), (15.0, -60.0)],
    ));
    f[0] = road_of(
        Family::Asf1,
        1,
        &[1, 2, 5, 3],
        &[(-100.0, 0.0), (0.0, 0.0), (15.0, 0.0), (100.0, 0.0)],
    );
    let g = build_graph(&f);
    let (out, done, kept) = square_joins(&g, TEN);
    assert!(done.is_empty(), "{done:?}");
    assert!(kept.iter().any(|k| k.reason == "junction_near"), "{kept:?}");
    assert_eq!(out, g);
}

#[test]
fn a_bent_through_road_stays() {
    let f = vec![
        road_of(
            Family::Asf1,
            1,
            &[1, 2, 3],
            &[(-100.0, 0.0), (0.0, 0.0), at_deg(20.0, 100.0)],
        ),
        road_of(
            Family::City,
            2,
            &[2, 4],
            &[(0.0, 0.0), at_deg(-40.0, 100.0)],
        ),
    ];
    let g = build_graph(&f);
    let (out, done, kept) = square_joins(&g, TEN);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].reason, "through_not_straight");
    assert_eq!(out, g);
    assert!((T_THROUGH_BEND_MAX_DEG - SQUARE_THROUGH_MAX_DEG).abs() < f64::EPSILON);
}

#[test]
fn held_bridge_and_roundabout_stretches_stay() {
    let side = (0.0, 0.0);
    let far = at_deg(30.0, 100.0);
    let through = |held: bool, bridge: bool| {
        road_with(
            1,
            Family::Asf1,
            Oneway::No,
            bridge,
            held,
            &[1, 2, 3],
            &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)],
        )
    };
    let cases: Vec<(&str, Vec<Feature>)> = vec![
        (
            "held through road",
            vec![
                through(true, false),
                road_of(Family::City, 2, &[2, 4], &[side, far]),
            ],
        ),
        (
            "held side road",
            vec![
                through(false, false),
                road_with(
                    2,
                    Family::City,
                    Oneway::No,
                    false,
                    true,
                    &[2, 4],
                    &[side, far],
                ),
            ],
        ),
        (
            "bridge side road",
            vec![
                through(false, false),
                deck_road(2, Family::City, Oneway::No, false, 1, &[2, 4], &[side, far]),
            ],
        ),
        (
            "roundabout side",
            vec![
                through(false, false),
                ring_road(Family::City, 2, &[2, 4], &[side, far]),
            ],
        ),
    ];
    for (what, features) in cases {
        let g = build_graph(&features);
        let (out, done, kept) = square_joins(&g, TEN);
        assert!(done.is_empty(), "{what}: {done:?}");
        assert_eq!(kept.len(), 1, "{what}: {kept:?}");
        assert_eq!(kept[0].reason, "fixed_roads", "{what}");
        assert_eq!(out, g, "{what}");
    }
}

#[test]
fn a_family_without_an_arc_stays() {
    let g = build_graph(&tee(30.0, 100.0));
    let (out, done, kept) = square_joins(&g, &|_| None);
    assert_eq!(done.len(), 0);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].reason, "no_arc");
    assert_eq!(out, g);
}

#[test]
fn an_arc_that_would_cross_a_third_road_stays() {
    let mut f = tee(30.0, 100.0);
    // a road across the wedge between the two roads, not touching either
    f.push(road_of(
        Family::Grav,
        3,
        &[8, 9],
        &[(14.0, 2.0), (24.0, 2.0)],
    ));
    let g = build_graph(&f);
    let (out, done, kept) = square_joins(&g, TEN);
    assert!(done.is_empty(), "{done:?}");
    assert!(kept.iter().any(|k| k.reason == "would_cross"), "{kept:?}");
    assert_eq!(out, g);
}

#[test]
fn the_other_side_leans_the_same_way() {
    // an arm leaning towards the start of the through road: 150 degrees from the axis
    let g = build_graph(&tee(150.0, 100.0));
    let (out, done, kept) = square_joins(&g, TEN);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(done.len(), 1);
    assert!(close(done[0].angle_deg, 30.0, 0.5));
    let side = stretch(&out, "2:");
    let node = if side.start == 2 {
        side.points[0]
    } else {
        side.points[side.points.len() - 1]
    };
    assert!(node.0 < -10.0 && close(node.1, 0.0, 1e-6), "{node:?}");
    assert_eq!(components(&out), 1);
}

#[test]
fn running_it_twice_changes_nothing_more() {
    let g = build_graph(&tee(30.0, 100.0));
    let (once, _, _) = square_joins(&g, TEN);
    let (twice, done, kept) = square_joins(&once, TEN);
    assert!(done.is_empty() && kept.is_empty(), "{done:?} {kept:?}");
    assert_eq!(twice, once);
}

// ---- the review's findings ----

/// The lines out of the only junction of `g` (three stretches): the two that carry the way `side_way`'s
/// stretch is not, and the side road's.
type Line = Vec<(f64, f64)>;

fn junction_lines(g: &RoadGraph, side_prefix: &str) -> (Line, Line, Line) {
    let node = g
        .crossings
        .iter()
        .find(|c| c.stretches.len() == 3)
        .expect("junction");
    let mut through = Vec::new();
    let mut side = Vec::new();
    for &i in &node.stretches {
        let s = g.stretches.get(i).expect("stretch");
        let mut p = s.points.clone();
        if s.start != node.node {
            p.reverse();
        }
        if s.id.starts_with(side_prefix) {
            side = p;
        } else {
            through.push(p);
        }
    }
    let b = through.pop().expect("arm");
    let a = through.pop().expect("arm");
    (a, b, side)
}

/// The largest turn between two consecutive segments of `line`, in degrees.
fn max_turn_deg(line: &[(f64, f64)]) -> f64 {
    line.windows(3)
        .map(|w| {
            let &[p0, p1, p2] = w else { return 0.0 };
            let h1 = (p1.1 - p0.1).atan2(p1.0 - p0.0);
            let h2 = (p2.1 - p1.1).atan2(p2.0 - p1.0);
            let mut d = (h2 - h1).to_degrees();
            while d > 180.0 {
                d -= 360.0;
            }
            while d < -180.0 {
                d += 360.0;
            }
            d.abs()
        })
        .fold(0.0, f64::max)
}

fn on_polyline(p: (f64, f64), line: &[(f64, f64)]) -> bool {
    line.windows(2).any(|w| {
        let &[w0, w1] = w else { return false };
        let (dx, dy) = (w1.0 - w0.0, w1.1 - w0.1);
        let len2 = dx * dx + dy * dy;
        let t = (((p.0 - w0.0) * dx + (p.1 - w0.1) * dy) / len2).clamp(0.0, 1.0);
        (p.0 - (w0.0 + t * dx)).hypot(p.1 - (w0.1 + t * dy)) < 1e-9
    })
}

#[test]
fn every_squared_join_fits_the_t_rule_on_both_sides_and_both_directions() {
    let mut squared = 0;
    for deg in (15..=65).step_by(5) {
        for (lean_deg, reversed) in [
            (f64::from(deg), false),
            (-f64::from(deg), false),
            (180.0 - f64::from(deg), false),
            (f64::from(deg) - 180.0, false),
            (f64::from(deg), true),
            (-f64::from(deg), true),
        ] {
            let mut pts = vec![(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)];
            if reversed {
                pts.reverse();
            }
            let features = vec![
                road_of(Family::Asf1, 1, &[1, 2, 3], &pts),
                road_of(
                    Family::City,
                    2,
                    &[2, 4],
                    &[(0.0, 0.0), at_deg(lean_deg, 100.0)],
                ),
            ];
            let g = build_graph(&features);
            let (out, done, kept) = square_joins(&g, TEN);
            let what = format!("{deg} degrees, arm {lean_deg}, reversed {reversed}");
            if done.is_empty() {
                assert!(
                    kept.iter().all(|k| k.reason == "too_far"),
                    "{what}: {kept:?}"
                );
                assert!(deg < 25, "{what} should be squared");
                continue;
            }
            squared += 1;
            let (a, b, side) = junction_lines(&out, "2:");
            let angles = junction_angles(&a, &b, &[side.as_slice()]).expect("angles");
            assert!(angles.fits(), "{what}: {angles:?}");
        }
    }
    assert!(squared >= 9 * 6, "{squared}");
}

#[test]
fn a_shallow_merge_of_the_sidepath_step_is_squared() {
    use naves_core::netclean::drop_sidepaths;
    let road = road_of(
        Family::Asf3,
        1,
        &[1, 2, 3, 4],
        &[(-50.0, 0.0), (0.0, 0.0), (100.0, 0.0), (150.0, 0.0)],
    );
    let track = road_of(
        Family::Grav,
        2,
        &[5, 7, 6],
        &[(0.0, 30.0), (40.0, 5.0), (150.0, 5.0)],
    );
    let g = build_graph(&[road, track]);
    let (merged, dropped, _) = drop_sidepaths(&g, &|f: Family| f.width_m(), 4.0);
    assert_eq!(dropped.len(), 1);
    let (out, done, kept) = square_joins(&merged, TEN);
    assert_eq!((done.len(), kept.len()), (1, 0), "{done:?} {kept:?}");
    assert_ne!(out, merged);
}

#[test]
fn a_through_stretch_that_ends_just_behind_the_new_node_stays() {
    for (len, squared) in [(21.0, false), (23.0, false), (30.0, true)] {
        let features = vec![
            road_of(
                Family::Asf1,
                1,
                &[1, 2, 3],
                &[(-100.0, 0.0), (0.0, 0.0), (len, 0.0)],
            ),
            road_of(Family::City, 2, &[2, 4], &[(0.0, 0.0), at_deg(30.0, 100.0)]),
        ];
        let g = build_graph(&features);
        let (out, done, kept) = square_joins(&g, TEN);
        if squared {
            assert_eq!(done.len(), 1, "{len}: {kept:?}");
        } else {
            assert!(done.is_empty(), "{len}: {done:?}");
            assert_eq!(kept.len(), 1, "{len}: {kept:?}");
            assert_eq!(kept[0].reason, "too_short", "{len}");
            assert_eq!(out, g);
        }
    }
}

#[test]
fn the_through_road_keeps_every_point_and_gains_only_the_split() {
    let through = [
        (-100.0, 0.0),
        (-3.0, 0.4),
        (0.0, 0.0),
        (1.0, 0.5),
        (4.0, 0.3),
        (11.0, -0.4),
        (20.0, 0.2),
        (100.0, 0.0),
    ];
    let features = vec![
        road_of(Family::Asf1, 1, &[1, 5, 2, 6, 7, 8, 9, 3], &through),
        road_of(Family::City, 2, &[2, 4], &[(0.0, 0.0), at_deg(45.0, 100.0)]),
    ];
    let g = build_graph(&features);
    let (out, done, kept) = square_joins(&g, TEN);
    assert_eq!((done.len(), kept.len()), (1, 0), "{done:?} {kept:?}");
    let mut before: Vec<(f64, f64)> = Vec::new();
    for s in g.stretches.iter().filter(|s| s.family == Family::Asf1) {
        before.extend(s.points.iter().copied());
    }
    let mut after: Vec<(f64, f64)> = Vec::new();
    for s in out.stretches.iter().filter(|s| s.family == Family::Asf1) {
        after.extend(s.points.iter().copied());
    }
    let distinct = |v: &[(f64, f64)]| {
        let mut v = v.to_vec();
        v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        v.dedup();
        v
    };
    let (before, after) = (distinct(&before), distinct(&after));
    for p in &before {
        assert!(after.contains(p), "{p:?} moved or lost: {after:?}");
    }
    assert_eq!(after.len(), before.len() + 1, "{after:?}");
    let split: Vec<_> = after.iter().filter(|p| !before.contains(p)).collect();
    assert!(on_polyline(*split[0], &through), "{split:?}");
}

#[test]
fn the_side_road_has_no_kink_where_it_joins_the_arc() {
    // the side road turns by 3 degrees 15 m out, so that at the bend's start it lies 0.6 m off its first line
    let a = 30.0_f64;
    let mid = at_deg(a, 15.0);
    let along = |d: f64| {
        (
            mid.0 + d * (a + 3.0).to_radians().cos(),
            mid.1 + d * (a + 3.0).to_radians().sin(),
        )
    };
    // a vertex a metre or two behind where the bend starts, and the far end
    let (near, far) = (along(13.0), along(100.0));
    let features = vec![
        road_of(
            Family::Asf1,
            1,
            &[1, 2, 3],
            &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)],
        ),
        road_of(
            Family::City,
            2,
            &[2, 5, 6, 4],
            &[(0.0, 0.0), mid, near, far],
        ),
    ];
    let g = build_graph(&features);
    let (out, done, kept) = square_joins(&g, TEN);
    assert_eq!((done.len(), kept.len()), (1, 0), "{done:?} {kept:?}");
    let (_, _, side) = junction_lines(&out, "2:");
    let turn = max_turn_deg(&side);
    assert!(turn < 10.0, "a kink of {turn} degrees in {side:?}");
}
