// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A long computation that is asked to stop.

use naves_core::corridor::{CorridorError, Params, solve_among_until};
use naves_core::qp::{Problem, QpError, Row, solve, solve_until};
use naves_core::stop::{Stop, Stopped};

/// The least square of `x - 3` with `x` up to 2.
fn problem() -> Problem {
    let mut problem = Problem::new(1);
    problem.add_square(1.0, &[(0, 1.0)], -3.0);
    problem.rows.push(Row {
        terms: vec![(0, 1.0)],
        lo: f64::NEG_INFINITY,
        hi: 2.0,
    });
    problem
}

#[test]
fn a_stop_is_seen_by_its_clones_and_stays() {
    let stop = Stop::new();
    let seen = stop.clone();
    assert_eq!(seen.check(), Ok(()));
    stop.ask();
    assert!(seen.asked() && stop.asked());
    assert_eq!(seen.check(), Err(Stopped));
    Stop::NEVER.ask();
    assert!(!Stop::NEVER.asked() && !Stop::default().asked());
}

#[test]
fn the_solver_ends_when_it_is_asked_and_gives_the_same_result_when_it_is_not() {
    let stop = Stop::new();
    let (x, _) = solve_until(&problem(), &stop).unwrap();
    assert_eq!(x, solve(&problem()).unwrap());
    stop.ask();
    assert!(matches!(
        solve_until(&problem(), &stop),
        Err(QpError::NotSolved { .. })
    ));
}

#[test]
fn a_corridor_solve_that_is_not_wanted_is_no_solution() {
    let stop = Stop::new();
    let solve = || solve_among_until(&[], &[], &[], None, Params::FIRST, &stop);
    assert!(solve().is_ok());
    stop.ask();
    assert!(matches!(solve(), Err(CorridorError::Stopped(Stopped))));
}
