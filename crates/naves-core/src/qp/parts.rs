// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! [`solve_parts_until`]: a program that falls apart, solved part by part.
//!
//! The unknowns of a corridor group's program fall into parts that share no unknown once the unknowns a row
//! pins to a single value are put in as that value: the samples that are held separate the stretches that
//! may move. Each part is a program of its own and is solved on its own, side by side in the rayon pool. On
//! the Berchtesgaden example a program of 80 000 unknowns falls into some 1000 parts, the largest of a few
//! thousand unknowns.

use rayon::prelude::*;

use super::{Problem, QpError, Row, TOLERANCE, solve_until};
use crate::stop::Stop;

/// [`super::solve`], part by part: the unknowns that no row and no square tie to each other are solved on
/// their own, side by side, each with [`solve_until`].
///
/// An unknown is put in as a constant before the parts are solved when a row names it alone and keeps it to
/// one value (`lo == hi`): the value is `hi` over its coefficient. Two rows that pin one unknown to values
/// further apart than the solver's tolerance contradict each other, and so does a row that no unknown is
/// left in and that its own value does not keep.
///
/// The result is the same bytes whatever the number of threads: a part stands for itself, and the parts are
/// written back in the order of their smallest unknown. Of several parts that have no solution, the first in
/// that order reports. An unknown that nothing names, no row, no square and no linear term, is left at zero,
/// which is the value [`solve_until`] gives it as well.
///
/// A program that is one part and pins nothing is handed to [`solve_until`] as it is, so that its answer is
/// the very same.
///
/// # Errors
///
/// [`QpError::Invalid`] for everything [`super::solve`] rejects, except a square of pinned unknowns alone whose
/// cost overflows (it is a constant and moves no minimum), and for a value a row pins an unknown to
/// that no `f64` holds; [`QpError::NotSolved`] as [`super::solve`] reports it, for rows that contradict each
/// other, for one part without a solution, for a row that the pinned values do not keep, and where `stop`
/// was asked.
pub fn solve_parts_until(problem: &Problem, stop: &Stop) -> Result<Vec<f64>, QpError> {
    problem.validate()?;
    let unknowns = problem.unknowns;
    if unknowns == 0 {
        return Ok(Vec::new());
    }
    let pinned = pinned_values(problem)?;
    let (named, place) = parts_of(problem, &pinned);
    if named.len() == 1 && pinned.iter().all(Option::is_none) {
        // one part with nothing put in is the program itself: it goes over as it stands, and so does the answer
        return solve_until(problem, stop).map(|(x, _)| x);
    }
    let programs = split_into(problem, &pinned, &named, &place)?;
    if programs.is_empty() && stop.asked() {
        // every unknown is pinned: no solver runs that would look at `stop`
        return Err(QpError::NotSolved {
            status: "stopped".to_string(),
        });
    }
    // each part stands for itself, so the order the threads take them in changes nothing
    let solved: Vec<Result<Vec<f64>, QpError>> = programs
        .par_iter()
        .map(|program| solve_until(program, stop).map(|(x, _)| x))
        .collect();
    // every unknown gets a value: the one its rows pin it to, or the one its part solves for it
    let mut x: Vec<f64> = pinned.iter().map(|value| value.unwrap_or(0.0)).collect();
    for (names, found) in named.iter().zip(solved) {
        for (&k, value) in names.iter().zip(found?) {
            if let Some(slot) = x.get_mut(k) {
                *slot = value;
            }
        }
    }
    Ok(x)
}

/// The value each unknown is pinned to: the one a row that names it alone and keeps it to a point gives it.
fn pinned_values(problem: &Problem) -> Result<Vec<Option<f64>>, QpError> {
    let mut pinned: Vec<Option<f64>> = vec![None; problem.unknowns];
    let mut merging = Merging::default();
    for (i, row) in problem.rows.iter().enumerate() {
        // `validate` made `lo ≤ hi`, so a row that is no wider than a point is one
        if row.lo < row.hi {
            continue;
        }
        let [only] = merging.run(&row.terms) else {
            continue;
        };
        let (k, coefficient) = *only;
        if coefficient == 0.0 {
            // a row whose coefficients of one unknown add up to zero pins nothing
            continue;
        }
        let value: f64 = row.hi / coefficient;
        if !value.is_finite() {
            return Err(QpError::Invalid {
                what: format!("row {i}: unknown {k} is pinned at {value}, which no f64 holds"),
            });
        }
        match pinned.get(k).copied().flatten() {
            // the solver's tolerance is relative, so a difference is weighed against the size of the values
            Some(before)
                if (before - value).abs() > TOLERANCE * (1.0 + before.abs().max(value.abs())) =>
            {
                return Err(QpError::NotSolved {
                    status: format!(
                        "row {i} pins unknown {k} at {value}, another row pins it at {before}"
                    ),
                });
            }
            Some(_) => {}
            None => {
                if let Some(slot) = pinned.get_mut(k) {
                    *slot = Some(value);
                }
            }
        }
    }
    Ok(pinned)
}

/// The unknowns of each part, in the order of the problem.
type Named = Vec<Vec<usize>>;

/// For each unknown of the problem, the part it belongs to and its index inside that part.
type Place = Vec<Option<(usize, usize)>>;

/// Which unknowns a row or a square ties together, and which part each unknown of the problem ends up in.
///
/// The parts come out ordered by their smallest unknown.
fn parts_of(problem: &Problem, pinned: &[Option<f64>]) -> (Named, Place) {
    let mut forest = Forest::new(problem.unknowns);
    let mut merging = Merging::default();
    let lists = problem
        .rows
        .iter()
        .map(|row| &row.terms)
        .chain(problem.squares.iter().map(|square| &square.terms));
    for terms in lists {
        // an unknown that is put in as a value ties nothing: what stands on its two sides are parts of their own
        let mut free = merging
            .run(terms)
            .iter()
            .map(|&(k, _)| k)
            .filter(|&k| pinned.get(k).copied().flatten().is_none());
        let Some(first) = free.next() else {
            continue;
        };
        for k in free {
            forest.join(first, k);
        }
    }
    let mut named = Named::new();
    let mut at_part: Vec<Option<usize>> = vec![None; problem.unknowns];
    let mut place: Place = vec![None; problem.unknowns];
    for k in 0..problem.unknowns {
        if pinned.get(k).copied().flatten().is_some() {
            continue;
        }
        // the forest keeps the smallest unknown of a part its root, and no part can come up before its
        // smallest unknown, so the parts are made in the order of the problem
        let root = forest.root(k);
        let part = if let Some(part) = at_part.get(root).copied().flatten() {
            part
        } else {
            named.push(Vec::new());
            let part = named.len().saturating_sub(1);
            if let Some(slot) = at_part.get_mut(root) {
                *slot = Some(part);
            }
            part
        };
        if let Some(names) = named.get_mut(part) {
            if let Some(slot) = place.get_mut(k) {
                *slot = Some((part, names.len()));
            }
            names.push(k);
        }
    }
    (named, place)
}

/// The program of each part, in its own unknowns, with the pinned values put into the bounds of the rows and
/// into the constants of the squares.
fn split_into(
    problem: &Problem,
    pinned: &[Option<f64>],
    named: &[Vec<usize>],
    place: &[Option<(usize, usize)>],
) -> Result<Vec<Problem>, QpError> {
    let mut programs: Vec<Problem> = named
        .iter()
        .map(|names| Problem::new(names.len()))
        .collect();
    let mut merging = Merging::default();
    for (i, row) in problem.rows.iter().enumerate() {
        let (part, terms, known) = split(merging.run(&row.terms), pinned, place);
        if let Some(program) = part.and_then(|part| programs.get_mut(part)) {
            program.rows.push(Row {
                terms,
                lo: row.lo - known,
                hi: row.hi - known,
            });
        } else if !holds(row, known) {
            // the rows the pinned values leave no unknown in have to hold as they stand, or nothing does
            return Err(QpError::NotSolved {
                status: format!(
                    "row {i} keeps only pinned unknowns, and they come to {known}, outside {} ..= {}",
                    row.lo, row.hi
                ),
            });
        }
    }
    for square in &problem.squares {
        let (part, terms, known) = split(merging.run(&square.terms), pinned, place);
        if let Some(program) = part.and_then(|part| programs.get_mut(part)) {
            program.add_square(square.weight, &terms, square.constant + known);
        }
        // a square that only pinned values are left in is a constant of the cost, and no constant moves a minimum
    }
    for &(k, weight) in &problem.linear {
        if let Some((part, at)) = place.get(k).copied().flatten()
            && let Some(program) = programs.get_mut(part)
        {
            program.add_linear(weight, at);
        }
    }
    Ok(programs)
}

/// The terms of one row or square as one part's: its own index for each unknown, the pinned values added up
/// into `known`, and the part the unknowns that are left belong to (`None` where none is left).
fn split(
    terms: &[(usize, f64)],
    pinned: &[Option<f64>],
    place: &[Option<(usize, usize)>],
) -> (Option<usize>, Vec<(usize, f64)>, f64) {
    let mut known = 0.0;
    let mut part = None;
    let mut own = Vec::with_capacity(terms.len());
    for &(k, coefficient) in terms {
        match pinned.get(k).copied().flatten() {
            Some(value) => known += coefficient * value,
            None => {
                if let Some((of, at)) = place.get(k).copied().flatten() {
                    part = Some(of);
                    own.push((at, coefficient));
                }
            }
        }
    }
    (part, own, known)
}

/// Whether a row whose unknowns are all put in keeps its value, within the solver's tolerance, which is as
/// relative as its own feasibility test: the size of the bound scales it.
fn holds(row: &Row, value: f64) -> bool {
    let slack = |bound: f64| TOLERANCE * (1.0 + bound.abs());
    (row.lo.is_infinite() || value >= row.lo - slack(row.lo))
        && (row.hi.is_infinite() || value <= row.hi + slack(row.hi))
}

/// Which unknown of a part stands for another: one tree per part, pointing at the smallest unknown of it.
struct Forest {
    parent: Vec<usize>,
}

impl Forest {
    /// A forest of `unknowns` trees, each of one unknown.
    fn new(unknowns: usize) -> Forest {
        Forest {
            parent: (0..unknowns).collect(),
        }
    }

    /// The unknown that stands for the part `k` is in.
    fn root(&mut self, mut k: usize) -> usize {
        loop {
            match self.parent.get(k).copied() {
                Some(up) if up != k => {
                    // halve the path on the way up, so that a long chain is walked once
                    let higher = self.parent.get(up).copied().unwrap_or(up);
                    if let Some(slot) = self.parent.get_mut(k) {
                        *slot = higher;
                    }
                    k = higher;
                }
                _ => return k,
            }
        }
    }

    /// Makes one part of the two that `a` and `b` are in, the smaller of their roots standing for it.
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if a != b {
            let (low, high) = if a < b { (a, b) } else { (b, a) };
            if let Some(slot) = self.parent.get_mut(high) {
                *slot = low;
            }
        }
    }
}

/// A scratch for one row or square's terms with the coefficients of an unknown added up.
#[derive(Default)]
struct Merging {
    sorted: Vec<(usize, f64)>,
    merged: Vec<(usize, f64)>,
}

impl Merging {
    /// The terms with one entry per unknown and no coefficient that is zero, in the order of the unknowns.
    fn run(&mut self, terms: &[(usize, f64)]) -> &[(usize, f64)] {
        self.sorted.clear();
        self.sorted.extend_from_slice(terms);
        // a stable sort: the terms of one unknown add up in the order they are given, as in `super::merged`
        self.sorted.sort_by_key(|&(k, _)| k);
        self.merged.clear();
        for run in self.sorted.chunk_by(|a, b| a.0 == b.0) {
            let sum: f64 = run.iter().map(|&(_, coefficient)| coefficient).sum();
            if sum == 0.0 {
                continue;
            }
            if let Some(&(k, _)) = run.first() {
                self.merged.push((k, sum));
            }
        }
        &self.merged
    }
}
