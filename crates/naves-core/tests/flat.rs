// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rectangles in the plane: hull, smallest rectangle and pushing apart.

use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2, TAU};

use naves_core::flat::{Point, Rect, hull, overlap_area, push, smallest_rect};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngSeed};

fn rect(centre: Point, degrees: f64, half: (f64, f64)) -> Rect {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Rect {
        centre,
        along: (cos, sin),
        half,
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn near_point(a: Point, b: Point) -> bool {
    near(a.0, b.0) && near(a.1, b.1)
}

fn moved(r: &Rect, by: f64, dir: Point) -> Rect {
    Rect {
        centre: (r.centre.0 + by * dir.0, r.centre.1 + by * dir.1),
        ..*r
    }
}

/// The space between `a` and `b` seen along `dir`, `a` lying towards `dir`.
fn space_along(a: &Rect, b: &Rect, dir: Point) -> f64 {
    let along = |p: Point| p.0 * dir.0 + p.1 * dir.1;
    let low = a.corners().into_iter().map(along).fold(f64::MAX, f64::min);
    let high = b.corners().into_iter().map(along).fold(f64::MIN, f64::max);
    low - high
}

/// The real distance of two rectangles that do not cross: the nearest point is at a corner of one of them.
fn distance_apart(a: &Rect, b: &Rect) -> f64 {
    let from_a = a.corners().into_iter().map(|c| b.distance(c));
    let from_b = b.corners().into_iter().map(|c| a.distance(c));
    from_a.chain(from_b).fold(f64::MAX, f64::min)
}

/// Whether some side of either rectangle has space between the two.
fn apart(a: &Rect, b: &Rect) -> bool {
    [a.along, b.along]
        .into_iter()
        .flat_map(|(e, n)| [(e, n), (-e, -n), (-n, e), (n, -e)])
        .any(|side| space_along(a, b, side) > 1e-6)
}

#[test]
fn corners_go_counter_clockwise_around_the_centre() {
    let c = rect((10.0, 20.0), 90.0, (5.0, 2.0)).corners();
    let wanted = [(12.0, 15.0), (12.0, 25.0), (8.0, 25.0), (8.0, 15.0)];
    for (got, want) in c.into_iter().zip(wanted) {
        assert!(near_point(got, want), "{c:?}");
    }
}

#[test]
fn contains_distance_and_grown_follow_the_turn() {
    let r = rect((0.0, 0.0), 90.0, (5.0, 2.0));
    assert!(r.contains((0.0, 4.9)));
    assert!(!r.contains((4.9, 0.0)));
    assert!(near(r.distance((0.0, 4.0)), 0.0));
    assert!(near(r.distance((5.0, 0.0)), 3.0));
    assert!(near(r.distance((5.0, 9.0)), 5.0));
    let big = r.grown(3.0);
    assert!(near_point(big.half, (8.0, 5.0)));
    assert!(big.contains((4.9, 0.0)));
    assert!(near_point(r.grown(-10.0).half, (0.0, 0.0)));
}

#[test]
fn a_rect_without_size_does_not_panic() {
    let r = Rect {
        centre: (1.0, 1.0),
        along: (0.0, 0.0),
        half: (0.0, 0.0),
    };
    assert!(r.corners().into_iter().all(|c| near_point(c, (1.0, 1.0))));
    assert!(r.contains((1.0, 1.0)));
    assert!(near(r.distance((4.0, 5.0)), 5.0));
    assert!(near_point(r.grown(1.0).half, (1.0, 1.0)));
    let (by, dir) = push(&r, &r, 2.0).expect("on top of each other");
    assert!(near(by, 2.0));
    assert!(near(dir.0.hypot(dir.1), 1.0));
}

#[test]
fn two_rects_10_apart_need_no_push() {
    let a = rect((0.0, 0.0), 0.0, (5.0, 2.0));
    let b = rect((20.0, 0.0), 0.0, (5.0, 2.0));
    assert_eq!(push(&a, &b, 3.0), None);
    assert_eq!(push(&a, &b, 10.0), None);
}

#[test]
fn too_close_is_pushed_by_the_missing_part() {
    let a = rect((0.0, 0.0), 0.0, (5.0, 2.0));
    let b = rect((11.0, 0.0), 0.0, (5.0, 2.0));
    let (by, dir) = push(&a, &b, 3.0).expect("1 apart, 3 wanted");
    assert!(near(by, 2.0));
    assert!(near_point(dir, (-1.0, 0.0)));
}

#[test]
fn squares_far_enough_apart_corner_to_corner_need_no_push() {
    // 3 m apart seen from either side, 4.24 m apart in fact.
    let a = rect((0.0, 0.0), 0.0, (5.0, 5.0));
    let b = rect((13.0, 13.0), 0.0, (5.0, 5.0));
    assert_eq!(push(&a, &b, 4.0), None);
}

#[test]
fn a_corner_too_near_is_pushed_along_the_shortest_way() {
    let a = rect((0.0, 0.0), 0.0, (5.0, 5.0));
    let b = rect((12.0, 12.0), 0.0, (5.0, 5.0));
    let (by, dir) = push(&a, &b, 4.0).expect("2.83 apart, 4 wanted");
    assert!(near(by, 4.0 - 2.0 * SQRT_2), "{by}");
    assert!(near_point(dir, (-FRAC_1_SQRT_2, -FRAC_1_SQRT_2)), "{dir:?}");
}

#[test]
fn an_overlap_is_pushed_along_the_shorter_way() {
    // Two 10 x 4 rectangles, 3 m into each other from north; along east they overlap 9 m.
    let a = rect((1.0, 1.0), 0.0, (5.0, 2.0));
    let b = rect((0.0, 0.0), 0.0, (5.0, 2.0));
    let (by, dir) = push(&a, &b, 1.5).expect("overlap");
    assert!(near(by, 3.0 + 1.5), "{by}");
    assert!(near_point(dir, (0.0, 1.0)), "{dir:?}");
}

#[test]
fn a_turned_rect_is_pushed_square_to_its_side() {
    let b = rect((0.0, 0.0), 30.0, (10.0, 2.0));
    let normal = (-b.along.1, b.along.0);
    // `a` lies 3 m from the centre line of `b` and overlaps it by 2 + 2 - 3 = 1 m.
    let a = rect((3.0 * normal.0, 3.0 * normal.1), 30.0, (2.0, 2.0));
    let (by, dir) = push(&a, &b, 0.0).expect("overlap");
    assert!(near(by, 1.0), "{by}");
    assert!(near_point(dir, normal), "{dir:?}");
}

#[test]
fn equal_centres_are_pushed_the_same_way_every_time() {
    let a = rect((7.0, 7.0), 17.0, (5.0, 2.0));
    let first = push(&a, &a, 1.0).expect("on top of each other");
    assert!(near(first.0, 5.0));
    assert!(near(first.1.0.hypot(first.1.1), 1.0));
    assert_eq!(push(&a, &a, 1.0), Some(first));
}

#[test]
fn the_smallest_rect_of_a_turned_house() {
    let house = rect((100.0, 50.0), 120.0, (6.0, 4.0));
    let mut points = house.corners().to_vec();
    points.extend([(100.0, 50.0), (101.0, 51.0), points[0]]);
    let r = smallest_rect(&points).expect("has an area");
    assert!(near_point(r.centre, house.centre), "{r:?}");
    assert!(near_point(r.half, (6.0, 4.0)), "{r:?}");
    // 120 degrees and -60 degrees are the same long side; `along` points east.
    assert!(near_point(r.along, (0.5, -(3.0_f64.sqrt()) / 2.0)), "{r:?}");
}

#[test]
fn a_square_has_the_side_nearest_to_east_as_along() {
    for (degrees, wanted) in [
        (0.0, 0.0),
        (90.0, 0.0),
        (30.0, 30.0),
        (120.0, 30.0),
        (60.0, -30.0),
        (45.0, 45.0),
        (135.0, 45.0),
    ] {
        let corners = rect((3.0, -2.0), degrees, (4.0, 4.0)).corners();
        let r = smallest_rect(&corners).expect("has an area");
        let (sin, cos) = f64::to_radians(wanted).sin_cos();
        assert!(near_point(r.along, (cos, sin)), "{degrees}: {r:?}");
    }
}

#[test]
fn the_hull_is_counter_clockwise_and_has_no_point_twice() {
    let points = [
        (0.0, 0.0),
        (4.0, 0.0),
        (2.0, 0.0),
        (4.0, 4.0),
        (-0.0, 4.0),
        (0.0, 4.0),
        (1.0, 1.0),
        (4.0, 0.0),
    ];
    assert_eq!(
        hull(&points),
        vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)]
    );
}

#[test]
fn a_line_has_no_rect() {
    let line: Vec<Point> = (0..1000)
        .map(|i| {
            let t = f64::from(i) * 0.37;
            (1000.1 + 0.6 * t, -300.7 + 0.8 * t)
        })
        .collect();
    for points in [&line[..], &line[..2], &[(1.0, 1.0); 500], &[]] {
        assert!(hull(points).is_empty(), "{:?}", hull(points));
        assert_eq!(smallest_rect(points), None);
    }
}

#[test]
fn not_a_number_gives_none() {
    let good = rect((0.0, 0.0), 0.0, (5.0, 2.0));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX] {
        let points = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (bad, 1.0)];
        assert!(hull(&points).is_empty(), "{bad}");
        assert_eq!(smallest_rect(&points), None, "{bad}");
        let broken = rect((bad, 0.0), 0.0, (5.0, 2.0));
        assert_eq!(push(&broken, &good, 1.0), None, "{bad}");
        assert_eq!(push(&good, &broken, 1.0), None, "{bad}");
        assert!(!good.contains((bad, 0.0)), "{bad}");
        assert!(good.distance((bad, 0.0)) > 1e300, "{bad}");
    }
    assert_eq!(push(&good, &good, f64::NAN), None);
}

#[test]
fn thousands_of_points_on_a_circle() {
    let points: Vec<Point> = (0..5000)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / 5000.0).sin_cos();
            (10.0 * cos, 10.0 * sin)
        })
        .collect();
    assert_eq!(hull(&points).len(), 5000);
    let r = smallest_rect(&points).expect("has an area");
    assert!((r.half.0 - 10.0).abs() < 1e-4 && (r.half.1 - 10.0).abs() < 1e-4);
}

/// How far the furthest of `points` is outside the counter-clockwise polygon `h`.
fn furthest_outside(h: &[Point], points: &[Point]) -> f64 {
    let edges = || h.iter().zip(h.iter().cycle().skip(1));
    points
        .iter()
        .flat_map(|p| {
            edges().map(move |(a, b)| {
                let (e, n) = (b.0 - a.0, b.1 - a.1);
                ((p.0 - a.0) * n - (p.1 - a.1) * e) / e.hypot(n)
            })
        })
        .fold(0.0, f64::max)
}

#[test]
fn the_hull_keeps_the_corner_beyond_a_noisy_wall() {
    // The east wall: rounding puts its points out of order when they are sorted by x.
    let points = [
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0 + 4e-15, 1.0),
        (10.0 + 2e-15, 5.0),
        (0.0, 3.0),
    ];
    let h = hull(&points);
    assert!(furthest_outside(&h, &points) < 1e-6, "{h:?}");
    let r = smallest_rect(&points).expect("has an area");
    assert!(points.iter().all(|&p| r.distance(p) < 1e-6), "{r:?}");
}

#[test]
fn a_noisy_wall_alone_is_a_line() {
    let points: Vec<Point> = (0..200)
        .map(|i| {
            let noise = f64::from((i * 7) % 11) * 2e-15;
            (10.0 + noise, f64::from((i * 37) % 200) * 0.1)
        })
        .collect();
    assert!(hull(&points).is_empty(), "{:?}", hull(&points));
}

#[test]
fn many_small_corners_do_not_add_up() {
    // Each point is closer to the line of its neighbours than the tolerance, the circle is not.
    let points: Vec<Point> = (0..5000)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / 5000.0).sin_cos();
            (1e-3 * cos, 1e-3 * sin)
        })
        .collect();
    let h = hull(&points);
    assert!(h.len() >= 3);
    let off = furthest_outside(&h, &points);
    assert!(off < 2e-9, "{off} with {} corners", h.len());
}

#[test]
fn a_broken_rect_is_far_from_everything() {
    let good = rect((0.0, 0.0), 0.0, (5.0, 2.0));
    for broken in [
        rect((f64::NAN, 0.0), 0.0, (5.0, 2.0)),
        rect((0.0, 0.0), 0.0, (f64::NAN, 2.0)),
        rect((0.0, 0.0), 0.0, (5.0, f64::NAN)),
        rect((0.0, 0.0), 0.0, (f64::INFINITY, 2.0)),
    ] {
        assert!(!broken.contains((0.0, 0.0)), "{broken:?}");
        assert!(broken.distance((0.0, 0.0)) > 1e300, "{broken:?}");
        assert_eq!(push(&broken, &good, 1.0), None, "{broken:?}");
    }
}

#[test]
fn a_half_side_below_zero_counts_as_zero() {
    let negative = rect((0.0, 0.0), 0.0, (-5.0, 2.0));
    let zero = rect((0.0, 0.0), 0.0, (0.0, 2.0));
    let other = rect((1.0, 0.0), 0.0, (3.0, 3.0));
    assert_eq!(negative.corners(), zero.corners());
    assert!(negative.contains((0.0, 1.0)));
    assert!(near(negative.distance((4.0, 0.0)), 4.0));
    assert_eq!(negative.grown(1.0).half, zero.grown(1.0).half);
    assert_eq!(push(&negative, &other, 1.0), push(&zero, &other, 1.0));
    let far = rect((9.0, 0.0), 0.0, (3.0, 3.0));
    assert_eq!(push(&negative, &far, 7.0), push(&zero, &far, 7.0));
}

fn any_rect() -> impl Strategy<Value = Rect> {
    (
        (-20.0..20.0_f64, -20.0..20.0_f64),
        0.0..360.0_f64,
        (0.1..10.0_f64, 0.1..10.0_f64),
    )
        .prop_map(|(c, degrees, half)| rect(c, degrees, half))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        rng_seed: RngSeed::Fixed(20_261_224),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/flat.txt",
        ))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn after_the_push_they_are_the_gap_apart(a in any_rect(), b in any_rect(), gap in 0.0..8.0_f64) {
        let Some((by, dir)) = push(&a, &b, gap) else {
            return Ok(());
        };
        prop_assert!(by > 0.0);
        prop_assert!(near(dir.0.hypot(dir.1), 1.0));
        let after = moved(&a, by, dir);
        prop_assert!(near(space_along(&after, &b, dir), gap));
        prop_assert!(distance_apart(&after, &b) >= gap - 1e-6);
        if apart(&a, &b) {
            prop_assert!(near(by, gap - distance_apart(&a, &b)));
            prop_assert!(near(distance_apart(&after, &b), gap));
        }
        prop_assert!(push(&after, &b, gap - 1e-6).is_none());
        // A shorter way would not do.
        if by > 1e-3 {
            prop_assert!(push(&moved(&a, by - 1e-3, dir), &b, gap).is_some());
        }
    }

    #[test]
    fn the_order_of_the_points_does_not_matter(
        mut points in prop::collection::vec((-50.0..50.0_f64, -50.0..50.0_f64), 0..40),
        turn in 0..40_usize,
    ) {
        let (h, r) = (hull(&points), smallest_rect(&points));
        points.reverse();
        let turn = turn.min(points.len());
        points.rotate_left(turn);
        prop_assert_eq!(hull(&points), h);
        prop_assert_eq!(smallest_rect(&points), r);
    }

    #[test]
    fn the_smallest_rect_holds_all_points_and_is_no_bigger_than_their_box(
        points in prop::collection::vec((-50.0..50.0_f64, -50.0..50.0_f64), 3..40),
    ) {
        let Some(r) = smallest_rect(&points) else {
            return Ok(());
        };
        prop_assert!(points.iter().all(|&p| r.distance(p) < 1e-6));
        prop_assert!(r.half.0 >= r.half.1 - 1e-9);
        prop_assert!(near(r.along.0.hypot(r.along.1), 1.0));
        prop_assert!(r.along.0 >= -1e-12);
        let span = |f: fn(&Point) -> f64| {
            points.iter().map(f).fold(f64::MIN, f64::max) - points.iter().map(f).fold(f64::MAX, f64::min)
        };
        prop_assert!(4.0 * r.half.0 * r.half.1 <= span(|p| p.0) * span(|p| p.1) + 1e-6);
    }

    /// Outlines with a slanted side and more points on their walls, turned and turned back, so that the
    /// walls are noisy.
    #[test]
    fn a_turned_outline_is_inside_its_hull_and_its_rect(
        (width, left, right) in (1.0..30.0_f64, 1.0..30.0_f64, 1.0..30.0_f64),
        walls in prop::collection::vec((0..4_usize, 0.0..1.0_f64), 0..20),
        degrees in 0.0..360.0_f64,
        far in prop::bool::ANY,
    ) {
        let corners = [(0.0, 0.0), (width, 0.0), (width, right), (0.0, left)];
        let mut points = corners.to_vec();
        for (wall, t) in walls {
            let (a, b) = (corners[wall], corners[(wall + 1) % 4]);
            points.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
        }
        let (sin, cos) = degrees.to_radians().sin_cos();
        let shift = if far { 15_000.0 } else { 0.0 };
        for p in &mut points {
            let turned = (p.0 * cos - p.1 * sin, p.0 * sin + p.1 * cos);
            *p = (
                turned.0 * cos + turned.1 * sin + shift,
                turned.1 * cos - turned.0 * sin + shift,
            );
        }
        let h = hull(&points);
        prop_assert!(h.len() >= 3, "{h:?}");
        prop_assert!(furthest_outside(&h, &points) < 1e-6, "{h:?}");
        for i in 0..h.len() {
            let (a, b, c) = (h[i], h[(i + 1) % h.len()], h[(i + 2) % h.len()]);
            prop_assert!((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0) > 0.0, "{h:?}");
        }
        let r = smallest_rect(&points).expect("has an area");
        prop_assert!(points.iter().all(|&p| r.distance(p) < 1e-6), "{r:?}");
    }
}

#[test]
fn the_area_two_rectangles_share() {
    let square = |x: f64, y: f64, along: (f64, f64)| Rect {
        centre: (x, y),
        along,
        half: (1.0, 1.0),
    };
    let a = square(0.0, 0.0, (1.0, 0.0));
    assert!((overlap_area(&a, &a) - 4.0).abs() < 1e-9);
    assert!((overlap_area(&a, &square(1.0, 1.0, (0.0, 1.0))) - 1.0).abs() < 1e-9);
    assert!(overlap_area(&a, &square(3.0, 0.0, (1.0, 0.0))).abs() < 1e-9);
    // turned by 45 degrees on the same centre: the octagon
    let octagon = 8.0 * (std::f64::consts::SQRT_2 - 1.0);
    assert!((overlap_area(&a, &square(0.0, 0.0, (1.0, 1.0))) - octagon).abs() < 1e-9);
    assert!(overlap_area(&a, &square(f64::NAN, 0.0, (1.0, 0.0))).abs() < 1e-9);
}
