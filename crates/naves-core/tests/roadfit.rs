// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fitting road pieces to a line.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::f64::consts::PI;
use std::fmt::Write as _;

use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, PieceKind, RoadPiece};
use naves_core::roadfit::{
    EndGoal, FIT_EPOCH, FIT_HISTORY, FitError, FitKey, FitMemo, FitPiece, FitRules, FitStore,
    GAP_CLOSED_M, KINK_TOLERATED_DEG, MAX_STORED_PIECES, Pose, StretchFit, check_fit, fit_key,
    fit_line, fit_line_with, rail_pieces,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

fn pieces() -> Vec<RoadPiece> {
    synthetic_catalog().pieces(Family::Asf3).to_vec()
}

fn at(x: f64, y: f64, heading: f64) -> Pose {
    Pose { x, y, heading }
}

fn wrap(a: f64) -> f64 {
    let r = a.rem_euclid(2.0 * PI);
    if r > PI { r - 2.0 * PI } else { r }
}

/// Each piece starts where the previous one ends, or, for an overlapping straight, on its axis before
/// its end with the same heading.
fn assert_joined(fit: &StretchFit, start: Pose) {
    let mut prev_end = start;
    for (i, p) in fit.pieces.iter().enumerate() {
        let gap = (p.start.x - prev_end.x).hypot(p.start.y - prev_end.y);
        if gap > 1e-3 {
            // an overlap: behind the previous end, on its line, same direction
            let back = (prev_end.x - p.start.x) * prev_end.heading.sin()
                + (prev_end.y - p.start.y) * prev_end.heading.cos();
            let side = (p.start.x - prev_end.x) * prev_end.heading.cos()
                - (p.start.y - prev_end.y) * prev_end.heading.sin();
            assert!(
                back > 0.0 && back <= 6.25 + 1e-6 && side.abs() < 1e-3,
                "piece {i} starts {gap:.4} m from the previous end (back {back:.3}, side {side:.4})"
            );
            assert!(
                wrap(p.start.heading - prev_end.heading).abs() < 1e-6,
                "piece {i}"
            );
        } else {
            assert!(
                wrap(p.start.heading - prev_end.heading).abs() < 1e-5,
                "piece {i}"
            );
        }
        prev_end = p.end;
    }
}

fn straight_line(length: f64) -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (0.0, length)]
}

fn fit_straight(length: f64) -> StretchFit {
    let fit = fit_line(
        &straight_line(length),
        at(0.0, 0.0, 0.0),
        EndGoal::Fixed(at(0.0, length, 0.0)),
        &pieces(),
    )
    .unwrap();
    assert_joined(&fit, at(0.0, 0.0, 0.0));
    fit
}

fn is_arc(p: &FitPiece) -> bool {
    p.model.contains(' ')
}

#[test]
fn a_straight_line_uses_straights() {
    let fit = fit_straight(1000.0);
    assert!(fit.pieces.iter().all(|p| !is_arc(p)));
    assert!(fit.gap_m < 1e-6, "{}", fit.gap_m);
    assert!(fit.pieces.len() <= 45, "{} pieces", fit.pieces.len());
    assert!(fit.max_deviation_m < 1e-6);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 16,
        rng_seed: RngSeed::Fixed(0x726f_6164),
        ..ProptestConfig::default()
    })]
    #[test]
    fn any_length_closes_with_straights(length in 6.25_f64..1500.0) {
        let fit = fit_straight(length);
        prop_assert!(fit.gap_m < 1e-3, "length {length}: gap {}", fit.gap_m);
        prop_assert!(fit.heading_error_deg < 1e-6);
    }
}

#[test]
fn a_length_that_ends_turned_stays_within_what_a_road_tolerates() {
    // about one length in 400 closes only with arcs that leave the end turned by half a degree
    let fit = fit_straight(166.706_151_969_808_64);
    assert!(fit.gap_m < 1e-3, "gap {}", fit.gap_m);
    assert!(
        fit.heading_error_deg <= KINK_TOLERATED_DEG,
        "turned by {}",
        fit.heading_error_deg
    );
}

fn radius(p: &FitPiece) -> f64 {
    let chord = (p.end.x - p.start.x).hypot(p.end.y - p.start.y);
    let turn = wrap(p.end.heading - p.start.heading).abs();
    chord / (2.0 * (turn / 2.0).sin())
}

#[test]
fn a_circle_uses_the_matching_radius() {
    // a quarter circle of 100 m radius, turning right, centre at (100, 0)
    let path: Vec<(f64, f64)> = (0..=90)
        .map(|d| {
            let a = f64::from(d).to_radians();
            (100.0 - 100.0 * a.cos(), 100.0 * a.sin())
        })
        .collect();
    let fit = fit_line(&path, at(0.0, 0.0, 0.0), EndGoal::Free, &pieces()).unwrap();
    assert_joined(&fit, at(0.0, 0.0, 0.0));
    let arcs: Vec<&FitPiece> = fit.pieces.iter().filter(|p| is_arc(p)).collect();
    assert_ne!(arcs.len(), 0);
    for arc in arcs {
        assert!(radius(arc) >= 49.9, "an arc of radius {:.1}", radius(arc));
    }
    assert!(fit.median_deviation_m < 1.0, "{}", fit.median_deviation_m);
    assert!(fit.gap_m.abs() < 1e-9, "a free end has no gap");
}

#[test]
fn an_s_curve_closes() {
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let path: Vec<(f64, f64)> = (0..=150)
        .map(|y| (60.0 * smooth(f64::from(y) / 150.0), f64::from(y)))
        .collect();
    let goal = at(60.0, 150.0, 0.0);
    let fit = fit_line(&path, at(0.0, 0.0, 0.0), EndGoal::Fixed(goal), &pieces()).unwrap();
    assert_joined(&fit, at(0.0, 0.0, 0.0));
    assert!(fit.gap_m < GAP_CLOSED_M, "gap {}", fit.gap_m);
    assert!(
        fit.heading_error_deg < 1.0,
        "heading {}",
        fit.heading_error_deg
    );
    let end = fit.pieces.last().unwrap().end;
    assert!((end.x - 60.0).hypot(end.y - 150.0) < GAP_CLOSED_M + 1e-6);
}

#[test]
fn the_free_end_has_no_gap() {
    let path = vec![(0.0, 0.0), (20.0, 90.0), (60.0, 180.0)];
    let fit = fit_line(&path, at(0.0, 0.0, 0.2), EndGoal::Free, &pieces()).unwrap();
    assert!(fit.gap_m.abs() < 1e-12);
    assert!(fit.heading_error_deg.abs() < 1e-12);
    assert_joined(&fit, at(0.0, 0.0, 0.2));
}

#[test]
fn a_hairpin_tighter_than_the_tightest_arc_does_not_loop() {
    // 90 m up, a 180 degree turn of radius 5 m, 90 m back down: 200 m of road
    let mut path: Vec<(f64, f64)> = vec![(0.0, 0.0), (0.0, 90.0)];
    for d in 1..180 {
        let a = f64::from(d).to_radians();
        path.push((5.0 - 5.0 * a.cos(), 90.0 + 5.0 * a.sin()));
    }
    path.push((10.0, 90.0));
    path.push((10.0, 0.0));
    let fit = fit_line(&path, at(0.0, 0.0, 0.0), EndGoal::Free, &pieces()).unwrap();
    assert!(fit.pieces.len() <= 40, "{} pieces", fit.pieces.len());
    assert!(fit.max_deviation_m > 0.0);
    assert_joined(&fit, at(0.0, 0.0, 0.0));
}

#[test]
fn progress_does_not_jump_across_a_hairpin() {
    // two parallel legs 15 m apart
    let path = vec![(0.0, 0.0), (0.0, 100.0), (15.0, 100.0), (15.0, 0.0)];
    let fit = fit_line(&path, at(0.0, 0.0, 0.0), EndGoal::Free, &pieces()).unwrap();
    // the fit follows the first leg for 75 m before it turns (the U-turn is tighter than any piece, so it
    // cuts the corner), and does not jump across to the other leg on the way
    let turn = fit
        .pieces
        .iter()
        .position(|p| p.end.y >= 75.0)
        .expect("never got along the first leg");
    for p in &fit.pieces[..turn] {
        assert!(p.end.x.abs() < 4.0, "left the first leg early: {:?}", p.end);
    }
}

/// A line from legs of `(straight before, turn in degrees, radius of the turn)`, starting at the origin towards
/// north, and the heading it ends with. A turn to the right is positive.
fn bent_line(legs: &[(f64, f64, f64)]) -> (Vec<(f64, f64)>, f64) {
    let mut path = vec![(0.0, 0.0)];
    let (mut x, mut y, mut heading) = (0.0_f64, 0.0_f64, 0.0_f64);
    for &(length, turn, radius) in legs {
        x += length * heading.sin();
        y += length * heading.cos();
        path.push((x, y));
        let steps = (turn.abs() / 5.0).ceil();
        let mut left = steps;
        while left > 0.5 {
            let step = turn.to_radians() / steps;
            let chord = 2.0 * radius * (step.abs() / 2.0).sin();
            heading += step / 2.0;
            x += chord * heading.sin();
            y += chord * heading.cos();
            heading += step / 2.0;
            path.push((x, y));
            left -= 1.0;
        }
    }
    (path, heading)
}

/// The fit of a bent line from north at the origin to its end, the end's heading turned by `off_deg`.
fn fit_bent(legs: &[(f64, f64, f64)], off_deg: f64) -> StretchFit {
    let (path, heading) = bent_line(legs);
    let end = *path.last().unwrap();
    let goal = EndGoal::Fixed(at(end.0, end.1, heading + off_deg.to_radians()));
    let start = at(0.0, 0.0, 0.0);
    let fit = fit_line(&path, start, goal, &pieces()).unwrap();
    assert_joined(&fit, start);
    fit
}

/// 180 degrees at a radius of 8 m, tighter than the tightest arc. A row that swung 31 m wide ended with a degree
/// less heading error than the one that stays with the line.
#[test]
fn a_hairpin_tighter_than_any_arc_stays_near_its_line() {
    let fit = fit_bent(&[(30.0, 180.0, 8.0), (60.0, 0.0, 1.0)], 0.0);
    assert!(fit.gap_m <= GAP_CLOSED_M, "gap {}", fit.gap_m);
    assert!(fit.max_deviation_m < 5.0, "{} m off", fit.max_deviation_m);
}

/// The score counts the metres off the line: without them a row 17 m beside its line beats one that stays with it
/// for a degree and a half of heading.
#[test]
fn a_row_near_its_line_beats_a_far_one_with_less_heading_error() {
    let fit = fit_bent(
        &[(50.0, 90.0, 8.0), (60.0, -60.0, 20.0), (30.0, 0.0, 1.0)],
        8.0,
    );
    assert!(fit.gap_m <= GAP_CLOSED_M, "gap {}", fit.gap_m);
    assert!(fit.max_deviation_m < 4.0, "{} m off", fit.max_deviation_m);
    assert!(
        fit.heading_error_deg < 3.0,
        "heading {}",
        fit.heading_error_deg
    );
}

/// The heading is pulled to the end's only near the end: pulled over a longer way, the row leaves the bend before
/// it (5 m off its line here).
#[test]
fn the_heading_of_the_end_pulls_over_the_last_metres_only() {
    let fit = fit_bent(
        &[(40.0, 90.0, 30.0), (80.0, 45.0, 12.0), (35.0, 0.0, 1.0)],
        8.0,
    );
    assert!(fit.gap_m <= GAP_CLOSED_M, "gap {}", fit.gap_m);
    assert!(fit.max_deviation_m < 2.0, "{} m off", fit.max_deviation_m);
}

/// A fixed end that points 22 degrees off its road, as a junction port's can: the last metres alone cannot turn the
/// row that far, so it is searched again with a longer pull. (An approach to a bridge deck asks for the longer pull at
/// once.)
#[test]
fn a_port_far_off_its_road_is_still_met() {
    let path = vec![(100.0, 500.0), (300.0, 500.0), (400.0, 540.0)];
    let fit = fit_line(
        &path,
        at(100.0, 500.0, PI / 2.0),
        EndGoal::Fixed(at(400.0, 540.0, PI / 2.0)),
        &pieces(),
    )
    .unwrap();
    assert!(fit.gap_m <= GAP_CLOSED_M, "gap {}", fit.gap_m);
    // with the short pull alone it arrives turned by 8 degrees
    assert!(
        fit.heading_error_deg < 2.5,
        "turned by {}",
        fit.heading_error_deg
    );
}

/// The names of the models of a fit, without folder and ending.
fn models(fit: &StretchFit) -> Vec<&str> {
    fit.pieces
        .iter()
        .map(|p| {
            let name = p.model.rsplit('\\').next().unwrap();
            name.strip_suffix(".p3d").unwrap()
        })
        .collect()
}

/// A straight line and a plain curve have the rows they always had.
#[test]
fn a_straight_and_a_plain_curve_keep_their_rows() {
    let straight = fit_straight(300.0);
    assert_eq!(models(&straight), vec!["asf3_25"; 12]);

    let curve = fit_bent(&[(0.0, 90.0, 100.0)], 0.0);
    let (seven, ten) = ("asf3_7 100", "asf3_10 100");
    assert_eq!(
        models(&curve),
        [seven, ten, ten, ten, ten, ten, seven, seven, ten, seven]
    );
}

#[test]
fn tight_bends_are_the_same_on_one_and_on_eight_threads() {
    let on = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                [
                    fit_bent(&[(30.0, 180.0, 8.0), (60.0, 0.0, 1.0)], 0.0),
                    fit_bent(
                        &[(50.0, 90.0, 8.0), (60.0, -60.0, 20.0), (30.0, 0.0, 1.0)],
                        8.0,
                    ),
                ]
            })
    };
    assert_eq!(on(1), on(8));
}

#[test]
fn the_same_input_gives_the_same_pieces() {
    let path = vec![(0.0, 0.0), (30.0, 100.0), (80.0, 160.0), (150.0, 180.0)];
    let a = fit_line(&path, at(0.0, 0.0, 0.3), EndGoal::Free, &pieces()).unwrap();
    let b = fit_line(&path, at(0.0, 0.0, 0.3), EndGoal::Free, &pieces()).unwrap();
    assert_eq!(a, b);
}

#[test]
fn input_that_cannot_be_fitted_is_an_error() {
    let p = pieces();
    assert!(matches!(
        fit_line(&[(0.0, 0.0)], at(0.0, 0.0, 0.0), EndGoal::Free, &p),
        Err(FitError::TooFewPoints)
    ));
    assert!(matches!(
        fit_line(
            &[(0.0, 0.0), (f64::NAN, 1.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Free,
            &p
        ),
        Err(FitError::NotFinite)
    ));
    assert!(matches!(
        fit_line(
            &[(0.0, 0.0), (0.0, 10.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Free,
            &[]
        ),
        Err(FitError::NoPieces)
    ));
}

/// The stretches of the village fixture, at both map scales, fitted with the pieces of their family.
#[test]
fn closure_rate_on_the_stretches_of_the_fixture() {
    use naves_core::features::road_features;
    use naves_core::heightmap::MapGeo;
    use naves_core::osm::ways_from;
    use naves_core::osmdata::read_copy;
    use naves_core::project::Project;
    use naves_core::roadnet::build_graph;

    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/osm/schoenau.osm.pbf");
    let catalog = synthetic_catalog();
    let data = read_copy(&fixture).unwrap().0;
    for scale in [1.0, 0.5] {
        let mut project = Project::new("Fit", 47.601, 12.985, 900.0 / scale);
        project.scale.horizontal = scale;
        let frame = MapGeo::new(&project).unwrap();
        let ways = ways_from(&data, frame.window(100.0).unwrap());
        let size = project.map_size_m();
        let graph = build_graph(&road_features(&ways, &frame, size));
        let mut gaps = Vec::new();
        let mut deviations = Vec::new();
        for stretch in &graph.stretches {
            let (Some(p0), Some(p1)) = (stretch.points.first(), stretch.points.get(1)) else {
                continue;
            };
            let count = stretch.points.len();
            let (Some(q0), Some(q1)) = (stretch.points.get(count - 2), stretch.points.last())
            else {
                continue;
            };
            let length: f64 = stretch
                .points
                .windows(2)
                .map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1))
                .sum();
            if length < 40.0 {
                continue;
            }
            let start = at(p0.0, p0.1, (p1.0 - p0.0).atan2(p1.1 - p0.1));
            let goal = at(q1.0, q1.1, (q1.0 - q0.0).atan2(q1.1 - q0.1));
            let fit = fit_line(
                &stretch.points,
                start,
                EndGoal::Fixed(goal),
                catalog.pieces(stretch.family),
            )
            .unwrap();
            gaps.push(fit.gap_m);
            deviations.push(fit.median_deviation_m);
        }
        assert!(
            gaps.len() >= 10,
            "scale {scale}: only {} stretches",
            gaps.len()
        );
        let closed = gaps
            .iter()
            .filter(|g| **g < naves_core::roadfit::GAP_TOLERATED_M)
            .count();
        deviations.sort_by(f64::total_cmp);
        let median = deviations[deviations.len() / 2];
        #[expect(clippy::cast_precision_loss, reason = "small counts")]
        let rate = closed as f64 / gaps.len() as f64;
        assert!(
            rate >= 0.9,
            "scale {scale}: only {:.0} % closed",
            rate * 100.0
        );
        assert!(median < 6.0, "scale {scale}: median deviation {median}");
    }
}

#[test]
fn a_memo_fit_is_the_fit() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<FitMemo>();

    let catalog = synthetic_catalog();
    let road_pieces = catalog.pieces(Family::Asf3).to_vec();
    let road_rules = FitRules::road();
    let rail_p = rail_pieces(&catalog, Family::Rail);
    let rail_rules = FitRules::for_family(&catalog, Family::Rail);

    let straight = vec![(0.0, 0.0), (0.0, 300.0)];
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let s_curve: Vec<(f64, f64)> = (0..=150)
        .map(|y| (60.0 * smooth(f64::from(y) / 150.0), f64::from(y)))
        .collect();
    let circle: Vec<(f64, f64)> = (0..=60)
        .map(|d| {
            let a = f64::from(d).to_radians();
            (150.0 - 150.0 * a.cos(), 150.0 * a.sin())
        })
        .collect();

    for (path, start, goal, pcs, rules) in [
        (
            straight.as_slice(),
            at(0.0, 0.0, 0.0),
            EndGoal::Free,
            road_pieces.as_slice(),
            &road_rules,
        ),
        (
            straight.as_slice(),
            at(0.0, 0.0, 0.0),
            EndGoal::Fixed(at(0.0, 300.0, 0.0)),
            road_pieces.as_slice(),
            &road_rules,
        ),
        (
            straight.as_slice(),
            at(0.0, 0.0, 0.0),
            EndGoal::Point((0.0, 300.0)),
            road_pieces.as_slice(),
            &road_rules,
        ),
        (
            s_curve.as_slice(),
            at(0.0, 0.0, 0.0),
            EndGoal::Fixed(at(60.0, 150.0, 0.0)),
            road_pieces.as_slice(),
            &road_rules,
        ),
        (
            circle.as_slice(),
            at(0.0, 0.0, 0.0),
            EndGoal::Point(*circle.last().unwrap()),
            rail_p.as_slice(),
            &rail_rules,
        ),
        (
            straight.as_slice(),
            at(0.0, 0.0, 0.0),
            EndGoal::Free,
            rail_p.as_slice(),
            &rail_rules,
        ),
    ] {
        let memo = FitMemo::new();
        let expected = fit_line_with(path, start, goal, pcs, rules);
        let first = memo.fit(path, start, goal, pcs, rules);
        let second = memo.fit(path, start, goal, pcs, rules);
        assert_eq!(first, expected);
        assert_eq!(second, expected);
        assert_eq!(memo.counts(), (2, 1, 0));
    }
}

#[test]
fn the_key_changes_with_every_input() {
    let catalog = synthetic_catalog();
    let pcs = catalog.pieces(Family::Asf3).to_vec();
    let rules = FitRules::for_family(&catalog, Family::Rail);
    let path = vec![(1.0, 2.0), (3.0, 4.0)];
    let start = at(0.0, 0.0, 0.5);
    let goal = EndGoal::Point((3.0, 4.0));

    let base = fit_key(&path, start, goal, &pcs, &rules);
    assert_eq!(base, fit_key(&path, start, goal, &pcs, &rules));

    // point moved by 1 ulp
    let ulp = vec![(f64::from_bits(1.0_f64.to_bits() + 1), 2.0), (3.0, 4.0)];
    assert_ne!(base, fit_key(&ulp, start, goal, &pcs, &rules));

    // start heading
    assert_ne!(
        base,
        fit_key(&path, at(0.0, 0.0, 0.5 + 1e-12), goal, &pcs, &rules)
    );

    // Free vs Point at the same place
    assert_ne!(base, fit_key(&path, start, EndGoal::Free, &pcs, &rules));
    assert_ne!(
        fit_key(
            &path,
            start,
            EndGoal::Fixed(at(3.0, 4.0, 0.0)),
            &pcs,
            &rules
        ),
        goal_point_key(&path, start, &pcs, &rules)
    );

    // piece model name
    let mut renamed = pcs.clone();
    renamed[0].model.push('x');
    assert_ne!(base, fit_key(&path, start, goal, &renamed, &rules));

    // rules.slack_m
    let mut slacked = rules.clone();
    slacked.slack_m += 0.1;
    assert_ne!(base, fit_key(&path, start, goal, &pcs, &slacked));

    // every other field of a piece and of the rules
    let piece_changes: [fn(&mut RoadPiece); 9] = [
        |p| p.family = Family::Asf2,
        |p| p.kind = PieceKind::EndCap,
        |p| p.width += 0.01,
        |p| p.start.x += 0.01,
        |p| p.start.z += 0.01,
        |p| p.start.heading += 0.01,
        |p| p.end.x += 0.01,
        |p| p.end.z += 0.01,
        |p| p.end.heading += 0.01,
    ];
    for (k, change) in piece_changes.iter().enumerate() {
        let mut changed = pcs.clone();
        change(&mut changed[0]);
        assert_ne!(
            base,
            fit_key(&path, start, goal, &changed, &rules),
            "piece change {k}"
        );
    }
    let rule_changes: [fn(&mut FitRules); 5] = [
        |r| r.straights.push(1.0),
        |r| r.max_overlap_m += 0.1,
        |r| r.lateral_tolerance_m += 0.1,
        |r| r.end_closure_m += 0.1,
        |r| r.goal_pull_m += 0.1,
    ];
    for (k, change) in rule_changes.iter().enumerate() {
        let mut changed = rules.clone();
        change(&mut changed);
        assert_ne!(
            base,
            fit_key(&path, start, goal, &pcs, &changed),
            "rule change {k}"
        );
    }
    // one piece more or less
    assert_ne!(base, fit_key(&path, start, goal, &pcs[1..], &rules));

    // two points [(1,2)] + [(3,4)] against one list split the other way
    let one_point_to_point = fit_key(
        &[(1.0, 2.0)],
        start,
        EndGoal::Point((3.0, 4.0)),
        &pcs,
        &rules,
    );
    let two_points_free = fit_key(
        &[(1.0, 2.0), (3.0, 4.0)],
        start,
        EndGoal::Free,
        &pcs,
        &rules,
    );
    assert_ne!(one_point_to_point, two_points_free);

    // and two piece model strings split differently across adjacent entries
    let mut split_a = pcs[..2].to_vec();
    split_a[0].model = "ab".to_string();
    split_a[1].model = "cd".to_string();
    let mut split_b = pcs[..2].to_vec();
    split_b[0].model = "a".to_string();
    split_b[1].model = "bcd".to_string();
    let ka: FitKey = fit_key(&path, start, goal, &split_a, &rules);
    let kb: FitKey = fit_key(&path, start, goal, &split_b, &rules);
    assert_ne!(ka, kb);
}

fn goal_point_key(path: &[(f64, f64)], start: Pose, pcs: &[RoadPiece], rules: &FitRules) -> FitKey {
    fit_key(path, start, EndGoal::Point((3.0, 4.0)), pcs, rules)
}

#[test]
fn errors_are_remembered() {
    let p = pieces();
    let rules = FitRules::road();

    let memo_few = FitMemo::new();
    let e1 = memo_few.fit(&[(0.0, 0.0)], at(0.0, 0.0, 0.0), EndGoal::Free, &p, &rules);
    let e2 = memo_few.fit(&[(0.0, 0.0)], at(0.0, 0.0, 0.0), EndGoal::Free, &p, &rules);
    assert_eq!(e1, Err(FitError::TooFewPoints));
    assert_eq!(e2, Err(FitError::TooFewPoints));
    assert_eq!(memo_few.counts(), (2, 1, 0));

    let memo_nan = FitMemo::new();
    let nan_path = &[(0.0, 0.0), (f64::NAN, 1.0)];
    let n1 = memo_nan.fit(nan_path, at(0.0, 0.0, 0.0), EndGoal::Free, &p, &rules);
    let n2 = memo_nan.fit(nan_path, at(0.0, 0.0, 0.0), EndGoal::Free, &p, &rules);
    assert_eq!(n1, Err(FitError::NotFinite));
    assert_eq!(n2, Err(FitError::NotFinite));
    assert_eq!(memo_nan.counts(), (2, 1, 0));
}

struct TestLcg(u64);

impl TestLcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    fn unit(&mut self) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "53 bits of a generator")]
        let v = self.next() as f64 / (1u64 << 53) as f64;
        v
    }
}

/// A line of the golden's own generator: a walk whose curvature changes every few pieces, as OpenStreetMap draws a road
/// or a track.
fn curved_line(seed: u64, target_len: f64, is_rail: bool) -> (Vec<(f64, f64)>, Pose) {
    let mut rng = TestLcg(seed);
    let mut heading = rng.unit() * 2.0 * PI - PI;
    let start_heading = heading + (rng.unit() - 0.5) * 0.05;
    let start = at(0.0, 0.0, start_heading);
    let max_kappa = if is_rail { 0.007 } else { 0.018 };
    let mut kappa = (rng.unit() - 0.5) * max_kappa;
    let mut path = vec![(0.0_f64, 0.0_f64)];
    let mut acc = 0.0_f64;
    let mut cur = (0.0_f64, 0.0_f64);
    while acc < target_len {
        let step = (20.0 + rng.unit() * 20.0).min(target_len - acc).max(5.0);
        if rng.unit() < 0.2 {
            kappa = (rng.unit() - 0.5) * 2.0 * max_kappa;
        }
        heading += kappa * step;
        cur = (cur.0 + step * heading.sin(), cur.1 + step * heading.cos());
        path.push(cur);
        acc += step;
    }
    (path, start)
}

/// One case of the golden: the line to fit, where it starts and where it has to end, and the pieces to fit it with.
struct Golden<'a> {
    case: u32,
    is_rail: bool,
    target_len: f64,
    path: &'a [(f64, f64)],
    start: Pose,
    goal: EndGoal,
    pcs: &'a [RoadPiece],
    rules: &'a FitRules,
}

/// One case of the golden: the row of its fit and a row for each of its pieces.
fn golden_row(out: &mut String, c: &Golden<'_>) -> StretchFit {
    let Golden {
        case,
        is_rail,
        target_len,
        path,
        start,
        goal,
        pcs,
        rules,
    } = c;
    let fit = fit_line_with(path, *start, *goal, pcs, rules).unwrap();
    writeln!(
        out,
        "case {case} {} len={:.3} pieces={} gap={:016x} hdg={:016x} med={:016x} max={:016x}",
        if *is_rail { "rail" } else { "road" },
        *target_len,
        fit.pieces.len(),
        fit.gap_m.to_bits(),
        fit.heading_error_deg.to_bits(),
        fit.median_deviation_m.to_bits(),
        fit.max_deviation_m.to_bits(),
    )
    .unwrap();
    for p in &fit.pieces {
        writeln!(
            out,
            "  {} {:016x} {:016x} {:016x} {:016x} {:016x} {:016x} {:016x} {:016x} {:016x}",
            p.model,
            p.origin.x.to_bits(),
            p.origin.y.to_bits(),
            p.origin.heading.to_bits(),
            p.start.x.to_bits(),
            p.start.y.to_bits(),
            p.start.heading.to_bits(),
            p.end.x.to_bits(),
            p.end.y.to_bits(),
            p.end.heading.to_bits(),
        )
        .unwrap();
    }
    fit
}

fn golden_fits_text() -> String {
    let catalog = synthetic_catalog();
    let road_p = catalog.pieces(Family::Asf3).to_vec();
    let road_r = FitRules::road();
    let rail_p = rail_pieces(&catalog, Family::Rail);
    let rail_r = FitRules::for_family(&catalog, Family::Rail);

    let mut rng = TestLcg(20_261_214);
    let mut out = String::new();

    for case in 0..200_u32 {
        let is_rail = case % 2 == 1;
        let target_len = if case == 199 {
            3000.0
        } else if case == 0 {
            50.0
        } else {
            50.0 * 60.0_f64.powf(rng.unit().powi(7))
        };
        let mut heading = rng.unit() * 2.0 * PI - PI;
        let start_heading = heading + (rng.unit() - 0.5) * 0.05;
        let start = at(0.0, 0.0, start_heading);

        let max_kappa = if is_rail { 0.007 } else { 0.018 };
        let mut kappa = (rng.unit() - 0.5) * max_kappa;
        let mut path = vec![(0.0_f64, 0.0_f64)];
        let mut acc = 0.0_f64;
        let mut cur = (0.0_f64, 0.0_f64);
        let mut last_heading = heading;
        while acc < target_len {
            let step = (20.0 + rng.unit() * 20.0).min(target_len - acc).max(5.0);
            if rng.unit() < 0.2 {
                kappa = (rng.unit() - 0.5) * 2.0 * max_kappa;
            }
            heading += kappa * step;
            cur = (cur.0 + step * heading.sin(), cur.1 + step * heading.cos());
            path.push(cur);
            acc += step;
            last_heading = heading;
        }

        let goal = match case % 3 {
            0 => EndGoal::Free,
            1 => EndGoal::Point(cur),
            _ => EndGoal::Fixed(at(cur.0, cur.1, last_heading + (rng.unit() - 0.5) * 0.05)),
        };

        let (pcs, rules) = if is_rail {
            (rail_p.as_slice(), &rail_r)
        } else {
            (road_p.as_slice(), &road_r)
        };
        golden_row(
            &mut out,
            &Golden {
                case,
                is_rail,
                target_len,
                path: &path,
                start,
                goal,
                pcs,
                rules,
            },
        );
    }
    // the one long case: the beam is step-synchronous, so the state a fit ends up best with falls behind the leader by
    // about half the line and only a line of kilometres shows what a bound on that lag costs the fit. Its own
    // generator, so that the 200 cases above keep their stream and their fits
    let (path, start) = curved_line(1, 6_000.0, true);
    if let Some(&end) = path.last() {
        golden_row(
            &mut out,
            &Golden {
                case: 200,
                is_rail: true,
                target_len: 6_000.0,
                path: &path,
                start,
                goal: EndGoal::Point(end),
                pcs: &rail_p,
                rules: &rail_r,
            },
        );
    }
    // road hairpins to a port, where the wide window, the price for passed line and both score terms decide: their
    // own lines, so that the cases above keep theirs
    for (case, legs) in [
        (201, [(25.0, 0.0), (50.0, 165.0), (45.0, 15.0)]),
        (202, [(35.0, 0.0), (40.0, -175.0), (35.0, 45.0)]),
    ] {
        let path = legs_line(&legs);
        golden_row(
            &mut out,
            &Golden {
                case,
                is_rail: false,
                target_len: legs.iter().map(|leg| leg.0).sum(),
                path: &path,
                start: at(0.0, 0.0, PI / 2.0),
                goal: port_at_end(&path, 0.0),
                pcs: &road_p,
                rules: &road_r,
            },
        );
    }
    out
}

const FIT_GOLDEN: &str = include_str!("data/fit_golden.txt");

/// How far a number of a fit may be from the golden's, in its own unit (metres, radians or degrees): the maths
/// libraries of two machines differ in the last bits of `sin`, `cos`, `atan2` and `hypot`. Measured 2026-12-22, the
/// amd64 against the amd64v3 build of glibc 2.43 (the CI runner's) over the whole golden: at most 5.1e-14. A
/// micrometre, or a millionth of a radian or degree, is far above that and far below anything that shows in a world,
/// where the fit rules work in centimetres and tenths of a degree.
const FIT_TOLERANCE: f64 = 1e-6;

/// The number a golden token holds: the 16 hex digits of the bits of an `f64`, alone or after `name=`.
fn golden_number(token: &str) -> Option<(&str, f64)> {
    let (name, value) = token.split_once('=').unwrap_or(("", token));
    if value.len() != 16 {
        return None;
    }
    let bits = u64::from_str_radix(value, 16).ok()?;
    Some((name, f64::from_bits(bits)))
}

fn same_number(got: f64, want: f64) -> bool {
    (got - want).abs() <= FIT_TOLERANCE
}

/// Whether two rows of the golden say the same: every word (the case, the length, the piece model, the counts) equal
/// and in the same order, and every number within [`FIT_TOLERANCE`]. The one exception is [`same_twin_row`].
fn same_row(got: &str, want: &str) -> bool {
    let got: Vec<&str> = got.split(' ').collect();
    let want: Vec<&str> = want.split(' ').collect();
    got.len() == want.len()
        && (got
            .iter()
            .zip(&want)
            .all(|(g, w)| match (golden_number(g), golden_number(w)) {
                (Some((gn, g)), Some((wn, w))) => gn == wn && same_number(g, w),
                _ => g == w,
            })
            || same_twin_row(&got, &want))
}

/// The one choice the last bit decides: a rail curve to the left, turned by half a circle about its origin (the middle
/// of the piece), is the curve of the same radius and angle to the right. Both cost the fit exactly the same, so the
/// maths library picks (cases 93 and 155, amd64v3 glibc). The rows are the same track when the models differ in the
/// side only, the origin headings by pi, and the origin, start and end poses not at all.
fn same_twin_row(got: &[&str], want: &[&str]) -> bool {
    // two spaces of indent, the model, then the origin, start and end poses
    let (["", "", g_model, g @ ..], ["", "", w_model, w @ ..]) = (got, want) else {
        return false;
    };
    let mirrored = g_model.replacen("\\rail_tracke_l", "\\rail_tracke_r", 1)
        == w_model.replacen("\\rail_tracke_l", "\\rail_tracke_r", 1)
        && g_model != w_model;
    mirrored
        && g.len() == 9
        && w.len() == 9
        && g.iter().zip(w).enumerate().all(|(i, (g, w))| {
            let (Some((_, g)), Some((_, w))) = (golden_number(g), golden_number(w)) else {
                return false;
            };
            if i == 2 {
                same_number((g - w).rem_euclid(2.0 * PI), PI)
            } else {
                same_number(g, w)
            }
        })
}

/// The comparison of the golden lets the last bits and the mirrored twin differ, and nothing that matters.
#[test]
fn a_golden_row_tolerates_the_last_bits_only() {
    let row = |model: &str, numbers: [f64; 9]| {
        numbers.iter().fold(
            format!("  dz\\structures\\rail\\tracks\\{model}"),
            |row, n| format!("{row} {:016x}", n.to_bits()),
        )
    };
    let numbers = [1.0, 2.0, 0.5, 3.0, 4.0, 0.25, 5.0, 6.0, 0.75];
    let with = |i: usize, value: f64| {
        let mut n = numbers;
        n[i] = value;
        n
    };
    let want = row("rail_tracke_l30_20.p3d", numbers);
    let same = |model: &str, numbers| same_row(&row(model, numbers), &want);

    assert!(same("rail_tracke_l30_20.p3d", with(0, 1.0_f64.next_up())));
    assert!(!same("rail_tracke_l30_20.p3d", with(0, 1.0 + 1e-5)));
    assert!(!same("rail_tracke_l30_20.p3d", with(0, -1.0)));
    assert!(!same("rail_tracke_l30_20.p3d", with(0, f64::NAN)));
    assert!(!same("rail_tracke_l25_10.p3d", numbers));
    assert!(!same_row(&format!("{want} 1"), &want));
    // the twin: turned by half a circle, everything else where it was
    assert!(same("rail_tracke_r30_20.p3d", with(2, 0.5 - PI)));
    assert!(same("rail_tracke_r30_20.p3d", with(2, 0.5 + PI)));
    assert!(!same("rail_tracke_r30_20.p3d", numbers));
    assert!(!same("rail_tracke_l30_20.p3d", with(2, 0.5 + PI)));
    assert!(!same("rail_tracke_r25_10.p3d", with(2, 0.5 + PI)));
    let mut moved = with(2, 0.5 + PI);
    moved[6] += 1e-5;
    assert!(!same("rail_tracke_r30_20.p3d", moved));
}

/// The pieces of 200 random road and rail fits, of one rail line of 6 km and of two road hairpins stay unchanged: the same pieces in the
/// same order (see [`same_row`]), with their numbers within [`FIT_TOLERANCE`] (`NAVES_BLESS_GOLDEN=<path>` rewrites the golden).
///
/// Only on Linux `x86_64`: the golden was written there and the tolerance is measured there.
#[test]
#[cfg_attr(
    not(all(target_os = "linux", target_arch = "x86_64")),
    ignore = "the golden's numbers are verified against Linux x86_64 maths libraries only"
)]
fn fits_are_unchanged() {
    if let Ok(path) = std::env::var("NAVES_BLESS_GOLDEN") {
        std::fs::write(path, golden_fits_text()).unwrap();
        return;
    }
    let text = golden_fits_text();
    let first_difference = text
        .lines()
        .zip(FIT_GOLDEN.lines())
        .enumerate()
        .find(|(_, (got, want))| !same_row(got, want));
    if let Some((line, (got, want))) = first_difference {
        panic!("golden line {}: got {got:?}, want {want:?}", line + 1);
    }
    assert_eq!(
        text.lines().count(),
        FIT_GOLDEN.lines().count(),
        "golden line count"
    );
}

/// The fits of the golden file are the fits of this code (`fits_are_unchanged`): a change to one rewrites the golden,
/// and a new golden appends a row to [`FIT_HISTORY`] with a new [`FIT_EPOCH`] and the hash of the file, so a store
/// written by the old code is not read by the new one. The hash is of the file and not of computed text, which differs
/// in the last bits between maths libraries.
#[test]
fn the_fit_epoch_is_bumped_when_fits_change() {
    use sha2::{Digest, Sha256};

    let hash = hex(&Sha256::digest(FIT_GOLDEN.as_bytes()));
    let (epoch, sha) = FIT_HISTORY.last().copied().unwrap_or_else(|| {
        panic!("the fits changed: bump FIT_EPOCH and append a row to FIT_HISTORY")
    });
    assert_eq!(
        epoch, FIT_EPOCH,
        "the fits changed: bump FIT_EPOCH and append a row to FIT_HISTORY"
    );
    assert_eq!(
        sha, hash,
        "the fits changed: bump FIT_EPOCH and append a row to FIT_HISTORY"
    );
    // a row per epoch and per fit, so the history is the history and not a list of repeats
    let epochs: std::collections::BTreeSet<u32> = FIT_HISTORY.iter().map(|row| row.0).collect();
    assert_eq!(
        epochs.len(),
        FIT_HISTORY.len(),
        "an epoch appears twice in FIT_HISTORY"
    );
    let shas: std::collections::BTreeSet<&str> = FIT_HISTORY.iter().map(|row| row.1).collect();
    assert_eq!(
        shas.len(),
        FIT_HISTORY.len(),
        "a hash appears twice in FIT_HISTORY"
    );
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    bytes.iter().fold(String::new(), |mut out, b| {
        write!(out, "{b:02x}").unwrap();
        out
    })
}

/// Each pool fits its own lines: short ones of the beam, and two of 3.7 km, over
/// `LINEAR_FROM_M`, one with a point goal and one with a free end, so that the sweep's expansion on the threads and the
/// closure of its candidates in batches are both run on the pool.
#[test]
fn a_fit_is_the_same_on_one_and_on_four_threads() {
    let (pcs, rules) = rail_set();
    let mut lines = Vec::new();
    for (seed, len, point) in [(1, 300.0, true), (2, 3_700.0, true), (3, 3_700.0, false)] {
        let (path, start) = curved_line(seed, len, true);
        lines.push((path, start, point));
    }
    let run = |threads: usize| -> Vec<StretchFit> {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                lines
                    .iter()
                    .map(|(path, start, point)| {
                        let goal = match (point, path.last()) {
                            (true, Some(last)) => EndGoal::Point(*last),
                            _ => EndGoal::Free,
                        };
                        fit_line_with(path, *start, goal, &pcs, &rules).unwrap()
                    })
                    .collect()
            })
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn a_fit_is_counted_once_when_asked_from_four_threads_at_once() {
    use std::sync::Barrier;

    let memo = FitMemo::new();
    let pcs = pieces();
    let rules = FitRules::road();
    let path: Vec<(f64, f64)> = (0..=150)
        .map(|y| {
            let t = f64::from(y) / 150.0;
            let smooth = t * t * (3.0 - 2.0 * t);
            (60.0 * smooth, f64::from(y))
        })
        .collect();
    let start = at(0.0, 0.0, 0.0);
    let goal = EndGoal::Fixed(at(60.0, 150.0, 0.0));
    let expected = fit_line_with(&path, start, goal, &pcs, &rules);

    let barrier = Barrier::new(4);
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    memo.fit(&path, start, goal, &pcs, &rules)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(memo.counts(), (4, 1, 0));
    for res in results {
        assert_eq!(res, expected);
    }
}

#[test]
fn prefetch_fits_missing_keys_in_parallel_without_changing_asked() {
    let memo = FitMemo::new();
    let pcs = pieces();
    let rules = FitRules::road();
    let asks = vec![
        (
            vec![(0.0, 0.0), (0.0, 100.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Free,
        ),
        (
            vec![(0.0, 0.0), (0.0, 150.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Fixed(at(0.0, 150.0, 0.0)),
        ),
        (
            vec![(0.0, 0.0), (0.0, 100.0)],
            at(0.0, 0.0, 0.0),
            EndGoal::Free,
        ),
    ];
    let never_asked = [(
        vec![(0.0, 0.0), (0.0, 120.0)],
        at(0.0, 0.0, 0.0),
        EndGoal::Free,
    )];

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| memo.prefetch(&asks, &pcs, &rules));
    assert_eq!(memo.counts(), (0, 0, 0));

    // A second prefetch and a prefetch of a key never asked leave both counters at zero.
    pool.install(|| memo.prefetch(&asks, &pcs, &rules));
    pool.install(|| memo.prefetch(&never_asked, &pcs, &rules));
    assert_eq!(memo.counts(), (0, 0, 0));

    for (path, start, goal) in &asks {
        assert_eq!(
            memo.fit(path, *start, *goal, &pcs, &rules),
            fit_line_with(path, *start, *goal, &pcs, &rules)
        );
    }
    assert_eq!(memo.counts(), (3, 2, 0));
}

/// A store in memory: what [`FitStore`] keeps between two builds, without a folder.
#[derive(Default)]
struct MemoryStore(std::sync::Mutex<std::collections::BTreeMap<FitKey, StretchFit>>);

impl FitStore for MemoryStore {
    fn get(&self, key: &FitKey) -> Option<StretchFit> {
        self.0.lock().unwrap().get(key).cloned()
    }

    fn put(&self, key: &FitKey, fit: &StretchFit) {
        self.0.lock().unwrap().insert(*key, fit.clone());
    }
}

/// The line, the start and the goal of the store test.
fn a_line() -> (Vec<(f64, f64)>, Pose) {
    let path: Vec<(f64, f64)> = (0..=40)
        .map(|y| {
            let t = f64::from(y) / 40.0;
            let smooth = t * t * (3.0 - 2.0 * t);
            (30.0 * smooth, f64::from(y) * 10.0)
        })
        .collect();
    (path, at(0.0, 0.0, 0.0))
}

#[test]
fn a_fit_that_the_store_holds_is_not_made_again() {
    use std::sync::Arc;

    let store = Arc::new(MemoryStore::default());
    let pcs = pieces();
    let rules = FitRules::road();
    let (path, start) = a_line();

    // the first build makes the fit and keeps it
    let first = FitMemo::with_store(Arc::clone(&store) as Arc<dyn FitStore>);
    let made = first
        .fit(&path, start, EndGoal::Free, &pcs, &rules)
        .unwrap();
    assert_eq!(first.counts(), (1, 1, 0));
    assert_eq!(
        store.get(&fit_key(&path, start, EndGoal::Free, &pcs, &rules)),
        Some(made.clone())
    );

    // a memo of the next build reads it: the fit is not made and it counts as stored
    let second = FitMemo::with_store(Arc::clone(&store) as Arc<dyn FitStore>);
    assert_eq!(
        second.fit(&path, start, EndGoal::Free, &pcs, &rules),
        Ok(made)
    );
    assert_eq!(second.counts(), (1, 0, 1));

    // a fresh memo keeps the store of the one it comes from
    let third = first.fresh();
    assert_eq!(third.counts(), (0, 0, 0));
    third
        .fit(&path, start, EndGoal::Free, &pcs, &rules)
        .unwrap();
    assert_eq!(third.counts(), (1, 0, 1));

    // what the store holds is checked: a fit of another model is no fit of this line, so it is made again
    let mut foreign = made_of(&pcs, &rules, &path, start);
    if let Some(piece) = foreign.pieces.first_mut() {
        piece.model = "dz\\\\structures\\\\roads\\\\parts\\\\nope.p3d".to_string();
    }
    assert!(!check_fit(&foreign, &pcs), "a foreign model is a fit");
    store.put(
        &fit_key(&path, start, EndGoal::Free, &pcs, &rules),
        &foreign,
    );
    let fourth = FitMemo::with_store(Arc::clone(&store) as Arc<dyn FitStore>);
    fourth
        .fit(&path, start, EndGoal::Free, &pcs, &rules)
        .unwrap();
    assert_eq!(fourth.counts(), (1, 1, 0), "the foreign fit was used");

    // a fit with more pieces than a road of a map has is no fit either
    let mut many = made_of(&pcs, &rules, &path, start);
    if let Some(piece) = many.pieces.first().cloned() {
        many.pieces = vec![piece; MAX_STORED_PIECES + 1];
        assert!(!check_fit(&many, &pcs), "a fit of 100 001 pieces is a fit");
        many.pieces.truncate(MAX_STORED_PIECES);
        assert!(check_fit(&many, &pcs), "a fit of 100 000 pieces is no fit");
    }

    // a prefetch reads the store too
    let fifth = FitMemo::with_store(Arc::clone(&store) as Arc<dyn FitStore>);
    fifth.prefetch(&[(path.clone(), start, EndGoal::Free)], &pcs, &rules);
    assert_eq!(fifth.counts(), (0, 0, 0), "a prefetch counts nothing");
    fifth
        .fit(&path, start, EndGoal::Free, &pcs, &rules)
        .unwrap();
    assert_eq!(fifth.counts(), (1, 0, 1));
}

/// [`fit_line_with`] of the store test's line.
fn made_of(pieces: &[RoadPiece], rules: &FitRules, path: &[(f64, f64)], start: Pose) -> StretchFit {
    fit_line_with(path, start, EndGoal::Free, pieces, rules).unwrap()
}

/// The pieces and the rules of the standard rail set.
fn rail_set() -> (Vec<RoadPiece>, FitRules) {
    let catalog = synthetic_catalog();
    (
        rail_pieces(&catalog, Family::Rail),
        FitRules::for_family(&catalog, Family::Rail),
    )
}

/// How a fit of a line of the golden's generator turns out, per family and length.
struct Quality {
    /// Lines fitted.
    lines: usize,
    /// How many of them stay within the lateral tolerance the placement uses.
    within: usize,
    /// The mean of their largest deviation from the line.
    mean_max_m: f64,
    /// How many end more than 5 m from their line's end.
    failures: usize,
}

/// The quality of this code on the golden's own generator: `seeds` lines of each length, per family.
fn quality(length: f64, seeds: u64, is_rail: bool) -> Quality {
    let (pieces, rules) = if is_rail {
        rail_set()
    } else {
        let catalog = synthetic_catalog();
        (catalog.pieces(Family::Asf3).to_vec(), FitRules::road())
    };
    let mut out = Quality {
        lines: 0,
        within: 0,
        mean_max_m: 0.0,
        failures: 0,
    };
    for seed in 1..=seeds {
        let (path, start) = curved_line(seed, length, is_rail);
        let last = *path.last().unwrap();
        let fit = fit_line_with(&path, start, EndGoal::Point(last), &pieces, &rules).unwrap();
        out.lines += 1;
        if fit.max_deviation_m <= rules.lateral_tolerance_m {
            out.within += 1;
        }
        if fit.gap_m > 5.0 {
            out.failures += 1;
        }
        out.mean_max_m += fit.max_deviation_m;
    }
    if out.lines > 0 {
        out.mean_max_m /= f64::from(u32::try_from(out.lines).unwrap_or(1));
    }
    out
}

/// A change of the search is judged by these, not by one line: on the golden's generator the largest deviation of a
/// single line is mostly noise (the step-ordered beam is within the rail tolerance on 3 of 20 lines of 3 km and 4 of 20
/// of 6 km), so the count within the tolerance and the mean over many seeds are what tells a line from its sister.
///
/// Lines up to `LINEAR_FROM_M` (3.5 km) are fitted by the step-ordered beam, so the 3 km lines are the beam's own
/// numbers; the longer ones by the progress-ordered search. The reference of each length is the step-ordered beam on the
/// same lines, measured 2026-12-20 (report, fix round 4; the 20 km reference is of 4 lines only, a beam search of 20 km
/// costs 5 minutes): the limits leave the noise of 20 lines, 10 to 15 % of the mean. The rail's mean is 8 % worse than
/// the beam's at 12 km, the road's 10 % better.
///
/// Ignored by default: twenty lines of 3 km of the beam cost 112 s in release, and the lengths together about five
/// minutes. Run it with
/// `cargo test -p naves-core --release --test roadfit -- --ignored the_fit_of_a_long_line`.
#[test]
#[ignore = "twenty lines of 3 km cost 112 s in release; the reference run is in the report"]
fn the_fit_of_a_long_line_is_as_good_as_the_whole_beam() {
    // (length, lines, family is rail, lines within the tolerance at least, mean largest deviation at most, beam's mean)
    let cases = [
        (3_000.0, 20, true, 3, 1.5, 1.326),
        (3_000.0, 20, false, 0, 2.6, 2.454),
        (6_000.0, 20, true, 2, 1.6, 1.391),
        (6_000.0, 20, false, 0, 2.5, 2.365),
        (12_000.0, 20, true, 0, 1.7, 1.406),
        (12_000.0, 20, false, 0, 2.8, 2.702),
        (20_000.0, 20, true, 0, 1.9, 1.498),
        (20_000.0, 20, false, 0, 2.7, 2.597),
    ];
    for (length, seeds, rail, within, mean_max, beam) in cases {
        let q = quality(length, seeds, rail);
        let what = format!(
            "{} km {}",
            length / 1_000.0,
            if rail { "rail" } else { "road" }
        );
        assert_eq!(
            q.failures, 0,
            "{what}: {} lines do not reach their end",
            q.failures
        );
        assert!(
            q.within >= within,
            "{what}: {} of {} lines within the tolerance, at least {within} wanted",
            q.within,
            q.lines
        );
        assert!(
            q.mean_max_m <= mean_max,
            "{what}: mean largest deviation {:.3} m, at most {mean_max} wanted, the beam had {beam} m",
            q.mean_max_m
        );
    }
}

/// A line from (0, 0): each leg of `(length, turn before it in degrees)`, the first starting east.
fn legs_line(legs: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let (mut x, mut y, mut heading) = (0.0_f64, 0.0_f64, PI / 2.0);
    let mut path = vec![(x, y)];
    for &(length, turn) in legs {
        heading += turn.to_radians();
        x += length * heading.sin();
        y += length * heading.cos();
        path.push((x, y));
    }
    path
}

/// A line east from (0, 0): 50 m, then `legs` (see [`legs_line`]).
fn switchback(legs: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let all: Vec<(f64, f64)> = [(50.0, 0.0)]
        .into_iter()
        .chain(legs.iter().copied())
        .collect();
    legs_line(&all)
}

/// The end of `path` as a port, its heading that of the last leg turned by `off_deg`.
fn port_at_end(path: &[(f64, f64)], off_deg: f64) -> EndGoal {
    let b = path.last().unwrap();
    let a = path.iter().rev().nth(1).unwrap();
    let heading = (b.0 - a.0).atan2(b.1 - a.1) + off_deg.to_radians();
    EndGoal::Fixed(at(b.0, b.1, heading))
}

/// The road fit of a line of legs, to a port at its end or to a free end.
fn fit_legs(legs: &[(f64, f64)], to_port: bool) -> (Vec<(f64, f64)>, StretchFit) {
    let path = legs_line(legs);
    let goal = if to_port {
        port_at_end(&path, 0.0)
    } else {
        EndGoal::Free
    };
    let start = at(0.0, 0.0, PI / 2.0);
    let fit = fit_line(&path, start, goal, &pieces()).unwrap();
    assert_joined(&fit, start);
    (path, fit)
}

/// How far the line lies from the nearest piece of `fit`, at its farthest point.
fn left_out_m(path: &[(f64, f64)], fit: &StretchFit) -> f64 {
    let mut worst = 0.0_f64;
    for (start, end) in path.iter().zip(path.iter().skip(1)) {
        for i in 0..=20 {
            let t = f64::from(i) / 20.0;
            let p = (
                start.0 + t * (end.0 - start.0),
                start.1 + t * (end.1 - start.1),
            );
            let near = fit
                .pieces
                .iter()
                .map(|q| {
                    let (dx, dy) = (q.end.x - q.start.x, q.end.y - q.start.y);
                    let along = (((p.0 - q.start.x) * dx + (p.1 - q.start.y) * dy)
                        / (dx * dx + dy * dy))
                        .clamp(0.0, 1.0);
                    (p.0 - q.start.x - along * dx).hypot(p.1 - q.start.y - along * dy)
                })
                .fold(f64::INFINITY, f64::min);
            worst = worst.max(near);
        }
    }
    worst
}

/// 170 degrees in two bends 6 m apart, with 60 m of road after them, to a port. The narrow window lost the way back
/// at the bend: the row ended 14 m from the port and left 48 m of the line without a road near it.
#[test]
fn a_row_to_a_port_goes_round_a_hairpin_and_does_not_leave_its_way_back_out() {
    let path = switchback(&[(20.0, 0.0), (6.0, 85.0), (60.0, 85.0)]);
    let goal = port_at_end(&path, 0.0);
    let fit = fit_line(&path, at(0.0, 0.0, PI / 2.0), goal, &pieces()).unwrap();
    assert!(fit.gap_m <= GAP_CLOSED_M, "gap {}", fit.gap_m);
    let left = left_out_m(&path, &fit);
    assert!(left < 15.0, "{left} m of the line are left out");
}

/// A road that turns back 170 degrees 17 m before its free end: the end lies beside the line that leads to the
/// turn, and a row must not stop there.
#[test]
fn a_dead_end_that_turns_back_is_not_cut_short() {
    let path = switchback(&[(15.0, 0.0), (17.0, 170.0)]);
    let fit = fit_line(&path, at(0.0, 0.0, PI / 2.0), EndGoal::Free, &pieces()).unwrap();
    let left = left_out_m(&path, &fit);
    assert!(left < 12.0, "{left} m of the line are left out");
}

/// A road turns by 110 degrees 20 m on. Without the price a piece pays in the search for the line it passes over,
/// the row left 10.5 m of the line out.
#[test]
fn a_row_pays_in_the_search_for_the_line_it_passes_over() {
    let (path, fit) = fit_legs(&[(20.0, 0.0), (55.0, 110.0)], true);
    assert!(fit.gap_m <= GAP_CLOSED_M, "gap {}", fit.gap_m);
    let left = left_out_m(&path, &fit);
    assert!(left < 8.0, "{left} m of the line are left out");
}

/// Back by 175 degrees and on at 45: a piece passes over line when it gets further than 1.3 of its chord and 2 m.
/// With a gate of 1.6 chords the row missed its port and left 11.6 m out.
#[test]
fn a_piece_that_gets_a_third_further_than_its_length_pays() {
    let (path, fit) = fit_legs(&[(35.0, 0.0), (40.0, -175.0), (35.0, 45.0)], true);
    assert!(fit.gap_m <= GAP_CLOSED_M, "gap {}", fit.gap_m);
    let left = left_out_m(&path, &fit);
    assert!(left < 8.0, "{left} m of the line are left out");
}

/// The score's term for line that is left out: without it the row for this hairpin, which is not one the pieces can
/// follow, left 18 m out.
#[test]
fn the_score_counts_line_that_is_left_out() {
    let path = legs_line(&[(35.0, 0.0), (30.0, -170.0), (55.0, -10.0)]);
    let fit = fit_line(
        &path,
        at(0.0, 0.0, PI / 2.0),
        port_at_end(&path, 8.0),
        &pieces(),
    )
    .unwrap();
    let left = left_out_m(&path, &fit);
    assert!(left < 10.0, "{left} m of the line are left out");
}

/// The score's term for pieces beside the line: a road that turns back 5 m before its free end. Without it the row
/// went 16 m beside the line, which leaves no line out.
#[test]
fn the_score_counts_pieces_beside_the_line() {
    let (_, fit) = fit_legs(&[(20.0, 0.0), (5.0, -105.0)], false);
    assert!(fit.max_deviation_m < 8.0, "{} m off", fit.max_deviation_m);
}
