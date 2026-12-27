// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sparse quadratic program solver behind `qp::solve` and its solve part by part.

use naves_core::qp::{Problem, QpError, Row, solve, solve_parts_until, solve_reported};
use naves_core::stop::Stop;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn row(terms: &[(usize, f64)], lo: f64, hi: f64) -> Row {
    Row {
        terms: terms.to_vec(),
        lo,
        hi,
    }
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() < tol
}

#[test]
fn a_least_squares_problem_without_rows() {
    let mut p = Problem::new(2);
    p.add_square(1.0, &[(0, 1.0)], -3.0);
    p.add_square(2.0, &[(1, 1.0)], 4.0);
    let x = solve(&p).unwrap();
    assert_eq!(x.len(), 2);
    assert!(close(x[0], 3.0, 1e-6), "{x:?}");
    assert!(close(x[1], -4.0, 1e-6), "{x:?}");
    assert!(p.cost(&x).abs() < 1e-9, "{}", p.cost(&x));
}

#[test]
fn a_bound_cuts_the_minimum() {
    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0)], -3.0);
    p.rows.push(row(&[(0, 1.0)], f64::NEG_INFINITY, 1.0));
    let x = solve(&p).unwrap();
    assert!(close(x[0], 1.0, 1e-6), "{x:?}");
    assert!(close(p.cost(&x), 4.0, 1e-5), "{}", p.cost(&x));
}

/// `(x − 3)²` plus an exact-penalty slack `s` on `x − s ≤ hi`, cost `1e4·s + 1e4·s²`.
fn slack_problem(hi: f64) -> Problem {
    let mut p = Problem::new(2);
    p.add_square(1.0, &[(0, 1.0)], -3.0);
    p.add_linear(1e4, 1);
    p.add_square(1e4, &[(1, 1.0)], 0.0);
    p.rows
        .push(row(&[(0, 1.0), (1, -1.0)], f64::NEG_INFINITY, hi));
    p.rows.push(row(&[(1, 1.0)], 0.0, f64::INFINITY));
    p
}

#[test]
fn an_exact_penalty_slack_is_zero_when_the_row_can_be_kept() {
    let x = solve(&slack_problem(5.0)).unwrap();
    assert!(x[1] < 1e-6, "{x:?}");
    assert!(close(x[0], 3.0, 1e-6), "{x:?}");

    let mut p = slack_problem(1.0);
    p.rows.push(row(&[(0, 1.0)], 2.0, f64::INFINITY));
    let x = solve(&p).unwrap();
    assert!(close(x[1], 1.0, 1e-5), "{x:?}");
    assert!(close(x[0], 2.0, 1e-5), "{x:?}");
}

#[test]
fn an_equality_row_is_kept() {
    let mut p = Problem::new(2);
    p.add_square(1.0, &[(0, 1.0)], 0.0);
    p.add_square(1.0, &[(1, 1.0)], 0.0);
    p.rows.push(row(&[(0, 1.0), (1, 1.0)], 2.0, 2.0));
    let x = solve(&p).unwrap();
    assert!(close(x[0], 1.0, 1e-6), "{x:?}");
    assert!(close(x[1], 1.0, 1e-6), "{x:?}");
}

#[test]
fn contradicting_rows_without_slack_are_not_solved() {
    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0)], 0.0);
    p.rows.push(row(&[(0, 1.0)], f64::NEG_INFINITY, 0.0));
    p.rows.push(row(&[(0, 1.0)], 1.0, f64::INFINITY));
    let err = solve(&p).unwrap_err();
    assert!(matches!(err, QpError::NotSolved { .. }), "{err:?}");
}

#[test]
fn invalid_input_is_an_error() {
    let invalid = |p: &Problem| matches!(solve(p), Err(QpError::Invalid { .. }));

    let mut p = Problem::new(1);
    p.add_square(1.0, &[(1, 1.0)], 0.0);
    assert!(invalid(&p), "square term out of range");

    let mut p = Problem::new(1);
    p.add_linear(1.0, 3);
    assert!(invalid(&p), "linear term out of range");

    let mut p = Problem::new(1);
    p.rows.push(row(&[(2, 1.0)], 0.0, 1.0));
    assert!(invalid(&p), "row term out of range");

    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, f64::NAN)], 0.0);
    assert!(invalid(&p), "NaN coefficient");

    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0)], f64::INFINITY);
    assert!(invalid(&p), "infinite constant");

    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, f64::NAN)], 0.0, 1.0));
    assert!(invalid(&p), "NaN row coefficient");

    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], 2.0, 1.0));
    assert!(invalid(&p), "lo > hi");

    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], f64::NAN, 1.0));
    assert!(invalid(&p), "NaN bound");

    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], f64::INFINITY, f64::INFINITY));
    assert!(invalid(&p), "lo = +inf");

    let mut p = Problem::new(1);
    p.add_square(-1.0, &[(0, 1.0)], 0.0);
    assert!(invalid(&p), "negative weight");

    let mut p = Problem::new(1);
    p.add_linear(f64::NAN, 0);
    assert!(invalid(&p), "NaN linear weight");

    let mut p = Problem::new(1);
    p.add_square(1e300, &[(0, 1e300)], 0.0);
    assert!(invalid(&p), "the cost overflows");
}

/// A chain of `n` heights pulled to a wavy ground, with a second-difference cost and grade rows
/// `|x_{i+1} − x_i| ≤ grade`.
fn chain(n: usize, grade: f64) -> Problem {
    let mut p = Problem::new(n);
    for i in 0..n {
        #[expect(clippy::cast_precision_loss, reason = "small test index")]
        let t = i as f64;
        let ground = 5.0 * (t / 37.0).sin() + 0.3 * (t / 3.0).cos();
        p.add_square(1.0, &[(i, 1.0)], -ground);
    }
    for i in 1..n - 1 {
        p.add_square(30.0, &[(i - 1, 1.0), (i, -2.0), (i + 1, 1.0)], 0.0);
    }
    for i in 0..n - 1 {
        p.rows.push(row(&[(i + 1, 1.0), (i, -1.0)], -grade, grade));
    }
    p
}

#[test]
fn two_solves_are_bit_identical() {
    let p = chain(2000, 0.05);
    let a = solve(&p).unwrap();
    let b = solve(&p).unwrap();
    assert_eq!(a.len(), 2000);
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&a), bits(&b));
    for w in a.windows(2) {
        assert!((w[1] - w[0]).abs() <= 0.05 + 1e-6, "{w:?}");
    }
}

#[test]
fn no_unknowns() {
    assert_eq!(solve(&Problem::new(0)).unwrap(), Vec::<f64>::new());
}

#[test]
fn an_unbounded_problem_is_not_solved() {
    let mut p = Problem::new(1);
    p.add_linear(1.0, 0);
    let err = solve(&p).unwrap_err();
    assert!(matches!(err, QpError::NotSolved { .. }), "{err:?}");
    assert!(err.to_string().contains("not solved"), "{err}");
}

#[test]
fn the_cost_adds_squares_and_linear_terms() {
    let mut p = Problem::new(2);
    p.add_square(2.0, &[(0, 1.0), (1, -1.0)], 1.0);
    p.add_linear(3.0, 1);
    // 2·(1 − 2 + 1)² + 3·2 = 6; 2·(0 − 0 + 1)² + 0 = 2
    assert!(close(p.cost(&[1.0, 2.0]), 6.0, 1e-12));
    assert!(close(p.cost(&[0.0, 0.0]), 2.0, 1e-12));
}

#[test]
fn a_bound_the_solver_would_drop_is_invalid() {
    let invalid = |p: &Problem| matches!(solve(p), Err(QpError::Invalid { .. }));
    for bound in [1e15, -1e15, 1e20, -3e19] {
        let mut p = Problem::new(1);
        p.add_square(1.0, &[(0, 1.0)], 0.0);
        let (lo, hi) = if bound > 0.0 {
            (f64::NEG_INFINITY, bound)
        } else {
            (bound, f64::INFINITY)
        };
        p.rows.push(row(&[(0, 1.0)], lo, hi));
        assert!(invalid(&p), "bound {bound}");
    }
    // a large bound below the limit is kept
    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0)], 0.0);
    p.rows.push(row(&[(0, 1.0)], -1e14, 1e14));
    assert!(solve(&p).is_ok());
}

#[test]
fn an_unknown_listed_twice_adds_up() {
    // (x + x − 4)² is (2x − 4)²: the minimum at 2, cut by the row x + x ≤ 3
    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0), (0, 1.0)], -4.0);
    let x = solve(&p).unwrap();
    assert!(close(x[0], 2.0, 1e-6), "{x:?}");
    p.rows
        .push(row(&[(0, 1.0), (0, 1.0)], f64::NEG_INFINITY, 3.0));
    let x = solve(&p).unwrap();
    assert!(close(x[0], 1.5, 1e-6), "{x:?}");
}

#[test]
fn a_solve_reports_its_status_and_iterations() {
    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0)], -3.0);
    p.rows.push(row(&[(0, 1.0)], f64::NEG_INFINITY, 1.0));
    let (x, report) = solve_reported(&p).unwrap();
    assert_eq!(x, solve(&p).unwrap());
    assert_eq!(report.status, "Solved");
    assert!(
        report.iterations > 0 && report.iterations < 200,
        "{report:?}"
    );
    // nothing to solve is solved in no iteration
    let (x, report) = solve_reported(&Problem::new(0)).unwrap();
    assert_eq!(x, Vec::<f64>::new());
    assert_eq!((report.status.as_str(), report.iterations), ("Solved", 0));
}

/// The bits of a solution, for a comparison that no tolerance hides a difference in.
fn bits_of(x: &[f64]) -> Vec<u64> {
    x.iter().map(|v| v.to_bits()).collect()
}

/// Two parts that share no unknown, and two unknowns that a row pins to one value: `4` to `4` by a
/// coefficient `-2`, `5` to `-2` by a coefficient `3`, with a square that is a constant once `5` is put in.
fn two_parts_and_two_fixed() -> Problem {
    let mut p = Problem::new(6);
    // 0 and 1: two targets, and a row that keeps their sum under the targets
    p.add_square(1.0, &[(0, 1.0)], -3.0);
    p.add_square(2.0, &[(1, 1.0)], -5.0);
    p.rows
        .push(row(&[(0, 1.0), (1, 1.0)], f64::NEG_INFINITY, 6.0));
    // 2 and 3: a square that ties them, and one bound each
    p.add_square(1.0, &[(2, 1.0), (3, -1.0)], -2.0);
    p.rows.push(row(&[(2, 1.0)], 0.0, f64::INFINITY));
    p.rows.push(row(&[(3, 1.0)], f64::NEG_INFINITY, 1.0));
    p
}

/// `parts` little programs of two unknowns each, every other one with its first unknown pinned, all of them
/// strictly convex, so that each has exactly one minimum to find.
fn many_parts(parts: usize) -> Problem {
    let mut p = Problem::new(parts * 3);
    for i in 0..parts {
        let a = i * 3;
        p.add_square(1.0, &[(a, 1.0)], -1.0);
        p.add_square(1.0, &[(a + 1, 1.0)], -4.0);
        p.add_square(3.0, &[(a + 2, 1.0)], 0.5);
        p.rows
            .push(row(&[(a, 1.0), (a + 1, 1.0)], f64::NEG_INFINITY, 0.5));
        p.rows.push(row(&[(a + 2, 1.0)], 0.0, f64::INFINITY));
        if i % 2 == 1 {
            p.rows.push(row(&[(a, 1.0)], -1.0, -1.0));
        }
    }
    p
}

#[test]
fn independent_parts_with_fixed_unknowns_agree_with_solve() {
    let mut p = two_parts_and_two_fixed();
    p.rows.push(row(&[(4, -2.0)], -8.0, -8.0));
    p.add_square(4.0, &[(5, 1.0)], 1.0);
    p.rows.push(row(&[(5, 3.0)], -6.0, -6.0));
    let mine = solve_parts_until(&p, &Stop::NEVER).unwrap();
    assert_eq!(mine.len(), 6);
    // the fixed unknowns are exactly the values their rows pin them to
    assert!((mine[4] - 4.0).abs() < 1e-12, "{}", mine[4]);
    assert!((mine[5] + 2.0).abs() < 1e-12, "{}", mine[5]);
    let theirs = solve(&p).unwrap();
    for (k, (a, b)) in theirs.iter().zip(&mine).enumerate() {
        assert!((a - b).abs() < 1e-5, "unknown {k}: solve {a}, parts {b}");
    }
    let (a, b) = (p.cost(&theirs), p.cost(&mine));
    assert!((a - b).abs() < 1e-5, "cost: solve {a}, parts {b}");
    // every row is kept
    assert!(mine[0] + mine[1] <= 6.0 + 1e-6, "{:?}", &mine[..2]);
    assert!(mine[2] >= -1e-6, "{}", mine[2]);
    assert!(mine[3] <= 1.0 + 1e-6, "{}", mine[3]);
}

#[test]
fn one_part_and_nothing_fixed_is_solve_bit_for_bit() {
    let p = chain(300, 0.05);
    assert_eq!(
        bits_of(&solve_parts_until(&p, &Stop::NEVER).unwrap()),
        bits_of(&solve(&p).unwrap())
    );
}

#[test]
fn the_parts_are_bit_for_bit_the_same_on_two_and_four_threads() {
    let p = many_parts(8);
    let on = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| solve_parts_until(&p, &Stop::NEVER).unwrap())
    };
    let one = on(1);
    assert_eq!(bits_of(&one), bits_of(&on(2)));
    assert_eq!(bits_of(&one), bits_of(&on(4)));
    let theirs = solve(&p).unwrap();
    for (k, (a, b)) in theirs.iter().zip(&one).enumerate() {
        assert!((a - b).abs() < 1e-5, "unknown {k}: solve {a}, parts {b}");
    }
}

#[test]
fn a_fixed_unknown_inside_a_row_and_inside_a_square() {
    let mut p = Problem::new(4);
    // 0 is pinned at 3 by a row with coefficient -2
    p.rows.push(row(&[(0, -2.0)], -6.0, -6.0));
    // 1 is pinned at 1 by one row that names it twice, the coefficients adding up to 1
    p.rows.push(row(&[(1, 2.0), (1, -1.0)], 1.0, 1.0));
    // 0 and 2 in a square and in a bound, 2 and 3 in an equality row
    p.add_square(1.0, &[(0, 1.0), (2, 1.0)], -1.0);
    p.rows
        .push(row(&[(0, 1.0), (2, 1.0)], f64::NEG_INFINITY, 4.0));
    p.add_square(1.0, &[(3, 1.0)], -7.0);
    p.rows.push(row(&[(2, 1.0), (3, 1.0)], 5.0, 5.0));
    let mine = solve_parts_until(&p, &Stop::NEVER).unwrap();
    assert!((mine[0] - 3.0).abs() < 1e-12, "{}", mine[0]);
    assert!((mine[1] - 1.0).abs() < 1e-12, "{}", mine[1]);
    // the pinned 3 went into the square, the bound and the equality row of the rest
    assert!((mine[2] + mine[3] - 5.0).abs() < 1e-6, "{:?}", &mine[2..]);
    assert!(mine[2] <= 1.0 + 1e-6, "{}", mine[2]);
    let theirs = solve(&p).unwrap();
    for (k, (a, b)) in theirs.iter().zip(&mine).enumerate() {
        assert!((a - b).abs() < 1e-5, "unknown {k}: solve {a}, parts {b}");
    }
}

/// The program of `at` alone: a target of 4 and a slope of at most `limit` to a neighbour at `held`.
fn beside_a_held_one(limit: f64, held: f64) -> Problem {
    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0)], -4.0);
    p.add_square(0.5, &[(0, 1.0)], -held);
    p.rows.push(row(&[(0, 1.0)], held - limit, held + limit));
    p
}

#[test]
fn a_fixed_unknown_does_not_tie_the_parts_on_its_two_sides() {
    // 0 and 2 both have a row and a square with 1, which is held: each is solved as if it were alone, bit for bit
    let mut p = Problem::new(3);
    p.rows.push(row(&[(1, 1.0)], 2.0, 2.0));
    for (k, limit) in [(0, 0.25), (2, 10.0)] {
        p.add_square(1.0, &[(k, 1.0)], -4.0);
        p.add_square(0.5, &[(k, 1.0), (1, -1.0)], 0.0);
        p.rows.push(row(&[(k, 1.0), (1, -1.0)], -limit, limit));
    }
    let x = solve_parts_until(&p, &Stop::NEVER).unwrap();
    let left = solve(&beside_a_held_one(0.25, 2.0)).unwrap();
    let right = solve(&beside_a_held_one(10.0, 2.0)).unwrap();
    assert_eq!(bits_of(&x), bits_of(&[left[0], 2.0, right[0]]));
}

#[test]
fn contradicting_fixes_are_not_solved() {
    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], 1.0, 1.0));
    p.rows.push(row(&[(0, 2.0)], 4.0, 4.0));
    let err = solve_parts_until(&p, &Stop::NEVER).unwrap_err();
    assert!(matches!(err, QpError::NotSolved { .. }), "{err:?}");

    // one value from two rows of other coefficients is no contradiction
    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], 1.0, 1.0));
    p.rows.push(row(&[(0, 2.0)], 2.0, 2.0));
    assert_eq!(solve_parts_until(&p, &Stop::NEVER).unwrap(), vec![1.0]);

    // a value that only one row pins is one row's: -6 over -12 is a half, and the row's own sign is no issue
    let mut p = Problem::new(2);
    p.add_square(1.0, &[(1, 1.0)], -2.0);
    p.rows.push(row(&[(0, -12.0)], -6.0, -6.0));
    let x = solve_parts_until(&p, &Stop::NEVER).unwrap();
    assert_eq!(x[0], 0.5);
    assert!((x[1] - 2.0).abs() < 1e-6, "{}", x[1]);
}

#[test]
fn a_row_of_fixed_unknowns_has_to_hold() {
    let mut p = Problem::new(3);
    p.rows.push(row(&[(0, 1.0)], 1.0, 1.0));
    p.rows.push(row(&[(1, 1.0)], 2.0, 2.0));
    // 1 + 2 = 3 holds, as an equality and as a bound, and so does a bound short by less than the tolerance
    p.rows.push(row(&[(0, 1.0), (1, 1.0)], 3.0, 3.0));
    p.rows
        .push(row(&[(0, 2.0), (1, 1.0)], f64::NEG_INFINITY, 4.0));
    p.rows
        .push(row(&[(0, 1.0), (1, 1.0)], f64::NEG_INFINITY, 3.0 - 1e-9));
    // 2 is a part of its own, so that there is something to solve as well
    p.add_square(1.0, &[(2, 1.0)], -1.0);
    let x = solve_parts_until(&p, &Stop::NEVER).unwrap();
    assert_eq!(&x[..2], &[1.0, 2.0]);
    assert!((x[2] - 1.0).abs() < 1e-6, "{}", x[2]);

    // one that does not hold, as an equality
    let mut q = p.clone();
    q.rows.push(row(&[(0, 1.0), (1, 1.0)], 3.5, 3.5));
    let err = solve_parts_until(&q, &Stop::NEVER).unwrap_err();
    assert!(matches!(err, QpError::NotSolved { .. }), "{err:?}");

    // and one that is short by more than the tolerance, as a bound
    let mut q = p.clone();
    q.rows
        .push(row(&[(0, 1.0), (1, 1.0)], f64::NEG_INFINITY, 2.9));
    let err = solve_parts_until(&q, &Stop::NEVER).unwrap_err();
    assert!(matches!(err, QpError::NotSolved { .. }), "{err:?}");
}

#[test]
fn one_unsolvable_part_makes_the_whole_call_fail() {
    let mut p = Problem::new(4);
    // 0 and 1 can be kept
    p.add_square(1.0, &[(0, 1.0)], -1.0);
    p.rows.push(row(&[(0, 1.0), (1, 1.0)], 0.0, 0.0));
    p.add_square(1.0, &[(1, 1.0)], 0.0);
    // 2 and 3 cannot: they sum to at most 1, and each of them is at least 1
    p.add_square(1.0, &[(2, 1.0)], 0.0);
    p.add_square(1.0, &[(3, 1.0)], 0.0);
    p.rows.push(row(&[(2, 1.0), (3, 1.0)], 0.0, 1.0));
    p.rows.push(row(&[(2, 1.0)], 1.0, f64::INFINITY));
    p.rows.push(row(&[(3, 1.0)], 1.0, f64::INFINITY));
    let err = solve_parts_until(&p, &Stop::NEVER).unwrap_err();
    assert!(matches!(err, QpError::NotSolved { .. }), "{err:?}");
    assert_eq!(solve(&p).unwrap_err().to_string(), err.to_string());
}

/// The error of a part that cannot be solved, told apart from another one that cannot either.
#[expect(
    clippy::panic,
    reason = "a helper of the tests; failing loudly is the point"
)]
fn status_of(p: &Problem) -> String {
    match solve(p) {
        Err(QpError::NotSolved { status }) => status,
        other => panic!("expected no solution, got {other:?}"),
    }
}

#[test]
fn of_several_failing_parts_the_first_in_the_order_of_the_unknowns_reports() {
    // 0 and 1 cannot be kept apart from a bound below them, 2's cost has no bound at all
    let mut infeasible = Problem::new(2);
    infeasible.add_square(1.0, &[(0, 1.0)], 0.0);
    infeasible.add_square(1.0, &[(1, 1.0)], 0.0);
    infeasible
        .rows
        .push(row(&[(0, 1.0)], f64::NEG_INFINITY, 0.0));
    infeasible.rows.push(row(&[(0, 1.0)], 1.0, f64::INFINITY));
    let mut unbounded = Problem::new(2);
    unbounded.add_square(1.0, &[(0, 1.0)], 0.0);
    unbounded.add_linear(-1.0, 1);
    let (infeasible, unbounded) = (status_of(&infeasible), status_of(&unbounded));
    assert_ne!(infeasible, unbounded, "the two have to be told apart");

    // the infeasible one first, then the other way round
    let mut first = Problem::new(4);
    first.add_square(1.0, &[(0, 1.0)], 0.0);
    first.add_square(1.0, &[(1, 1.0)], 0.0);
    first.rows.push(row(&[(0, 1.0)], f64::NEG_INFINITY, 0.0));
    first.rows.push(row(&[(0, 1.0)], 1.0, f64::INFINITY));
    first.add_square(1.0, &[(2, 1.0)], 0.0);
    first.add_linear(-1.0, 3);
    let err = solve_parts_until(&first, &Stop::NEVER).unwrap_err();
    assert!(matches!(&err, QpError::NotSolved { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        format!("the quadratic program is not solved: {infeasible}")
    );

    // the same two, the other way round in the order of the unknowns
    let mut second = Problem::new(4);
    second.add_square(1.0, &[(2, 1.0)], 0.0);
    second.add_square(1.0, &[(3, 1.0)], 0.0);
    second.rows.push(row(&[(2, 1.0)], f64::NEG_INFINITY, 0.0));
    second.rows.push(row(&[(2, 1.0)], 1.0, f64::INFINITY));
    second.add_square(1.0, &[(0, 1.0)], 0.0);
    second.add_linear(-1.0, 1);
    let err = solve_parts_until(&second, &Stop::NEVER).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("the quadratic program is not solved: {unbounded}")
    );
}

#[test]
fn invalid_input_is_invalid_in_parts_too() {
    let invalid = |p: &Problem| {
        matches!(
            solve_parts_until(p, &Stop::NEVER),
            Err(QpError::Invalid { .. })
        )
    };

    let mut p = Problem::new(1);
    p.rows.push(row(&[(1, 1.0)], 0.0, 1.0));
    assert!(invalid(&p), "row term out of range");

    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, f64::NAN)], 0.0);
    assert!(invalid(&p), "NaN coefficient");

    let mut p = Problem::new(1);
    p.add_square(1.0, &[(0, 1.0)], f64::INFINITY);
    assert!(invalid(&p), "infinite constant");

    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], 2.0, 1.0));
    assert!(invalid(&p), "lo > hi");

    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], f64::INFINITY, f64::INFINITY));
    assert!(invalid(&p), "lo = +inf");

    // a fix whose value does not fit into an f64
    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1e-320)], 1e5, 1e5));
    assert!(invalid(&p), "an infinite fix");
}

#[test]
fn no_unknowns_in_parts() {
    assert_eq!(
        solve_parts_until(&Problem::new(0), &Stop::NEVER).unwrap(),
        Vec::<f64>::new()
    );
}

#[test]
fn a_stop_that_is_already_asked_ends_the_parts() {
    let stop = Stop::new();
    stop.ask();
    let err = solve_parts_until(&many_parts(4), &stop).unwrap_err();
    assert!(matches!(err, QpError::NotSolved { .. }), "{err:?}");
}

#[test]
fn a_stop_counts_where_every_unknown_is_fixed() {
    let mut p = Problem::new(1);
    p.rows.push(row(&[(0, 1.0)], 1.0, 1.0));
    let stop = Stop::new();
    stop.ask();
    assert!(solve_parts_until(&p, &stop).is_err());
}

#[test]
fn terms_of_one_unknown_add_up_in_the_order_they_are_given() {
    // the sum of these depends on the order: 1e16 swallows the 1 that is added to it
    let mut terms = Vec::new();
    for k in 0..40_i32 {
        terms.push((1, if k % 2 == 0 { 1.0 } else { -1.0 }));
        terms.push((0, [1e16, 1.0, -1e16, 3.0][usize::try_from(k % 4).unwrap()]));
    }
    let sum = terms
        .iter()
        .filter(|(k, _)| *k == 0)
        .fold(0.0, |sum, (_, c)| sum + c);
    let mut p = Problem::new(2);
    p.add_square(1.0, &[(1, 1.0)], 0.0);
    p.rows.push(row(&terms, 6.0, 6.0));
    let x = solve_parts_until(&p, &Stop::NEVER).unwrap();
    assert_eq!(x[0].to_bits(), (6.0_f64 / sum).to_bits());
}

#[test]
fn an_unknown_that_nothing_names_takes_the_value_that_solve_gives_it() {
    let mut p = Problem::new(3);
    p.add_square(1.0, &[(0, 1.0)], -2.0);
    p.rows.push(row(&[(1, 1.0)], 0.0, f64::INFINITY));
    // unknown 2 is named by no row, by no square and by no linear term, and both leave it exactly at zero
    let mine = solve_parts_until(&p, &Stop::NEVER).unwrap();
    let theirs = solve(&p).unwrap();
    assert_eq!(
        (mine[2], theirs[2]),
        (0.0, 0.0),
        "{mine:?} against {theirs:?}"
    );
    for (k, (a, b)) in theirs.iter().zip(&mine).enumerate() {
        assert!((a - b).abs() < 1e-8, "unknown {k}: solve {a}, parts {b}");
    }
}

/// A random problem that has a solution: a target and a weight per unknown, and rows that are loose
/// around a point, so that the point keeps every one of them.
fn any_problem() -> impl Strategy<Value = Problem> {
    (1_usize..=5).prop_flat_map(|n| {
        let targets = proptest::collection::vec(-5.0_f64..5.0, n);
        let weights = proptest::collection::vec(0.1_f64..8.0, n);
        let inside = proptest::collection::vec(-2.0_f64..2.0, n);
        let rows = proptest::collection::vec(
            (
                proptest::collection::vec((0..n, -2.0_f64..2.0), 1..=3),
                0..4_u8,
            ),
            0..=4,
        );
        (targets, weights, inside, rows).prop_map(move |(targets, weights, inside, rows)| {
            let mut p = Problem::new(n);
            for (k, (&target, &weight)) in targets.iter().zip(&weights).enumerate() {
                p.add_square(weight, &[(k, 1.0)], -target);
            }
            for (terms, kind) in rows {
                let at: f64 = terms
                    .iter()
                    .filter_map(|&(k, c)| inside.get(k).map(|x| c * x))
                    .sum();
                let (lo, hi) = match kind {
                    0 => (at, at),
                    1 => (f64::NEG_INFINITY, at + 2.0),
                    2 => (at - 2.0, f64::INFINITY),
                    _ => (at - 1.5, at + 1.5),
                };
                p.rows.push(row(&terms, lo, hi));
            }
            p
        })
    })
}

proptest! {
    #![proptest_config(Config {
        cases: 300,
        rng_seed: RngSeed::Fixed(0x51),
        ..Config::default()
    })]

    #[test]
    fn the_parts_keep_every_row_and_lose_no_cost(p in any_problem()) {
        let mine = solve_parts_until(&p, &Stop::NEVER).unwrap();
        prop_assert_eq!(mine.len(), p.unknowns);
        for (i, r) in p.rows.iter().enumerate() {
            let value: f64 = r.terms.iter().map(|&(k, c)| c * mine[k]).sum();
            prop_assert!(value >= r.lo - 1e-5, "row {i}: {value} is below {}", r.lo);
            prop_assert!(value <= r.hi + 1e-5, "row {i}: {value} is above {}", r.hi);
        }
        let theirs = solve(&p).unwrap();
        let (a, b) = (p.cost(&mine), p.cost(&theirs));
        prop_assert!(a <= b + 1e-5 * b.abs().max(1.0), "the cost {a} is worse than {b}");
        for (k, (u, v)) in theirs.iter().zip(&mine).enumerate() {
            prop_assert!((u - v).abs() < 1e-4, "unknown {k}: solve {u}, parts {v}");
        }
    }
}
