// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The start values of the grid height solve: how far its corridor reaches and what its rows tolerate.
//!
//! **Every value here is a start value, not a measurement.** They are chosen so that the solve produces a terrain
//! to look at, and each one is measured and set on real input in Task 8 of
//! `docs/superpowers/plans/2026-12-05-naves-grid-height-solve.md`; the weights, which Task 4 adds, are the same
//! kind of value.

/// How many terrain cells the corridor of a road reaches beyond its half width at least, on ground that is flat
/// across the road.
///
/// Three cells let the ground fall away across the road over the width of the corridor, so that a bank beside the
/// road has the vertices to form in. A start value, to be measured in Task 8 of the plan.
pub const MARGIN_MIN_CELLS: f64 = 3.0;

/// The widest margin the corridor of a road gets on one side, in metres, however steep the ground across it is.
///
/// A cutting or an embankment on a mountainside needs more room than one on the flat, and
/// [`crate::limits::earthwork_allowance_m`] says how much more earthwork such a site may take; without the cap a
/// steep site would reach across a large part of the map. A start value, to be measured in Task 8 of the plan.
pub const MARGIN_MAX_M: f64 = 40.0;

/// What counts as flat ground under a road, in metres: a vertex the solve wants on the road's plane may miss it by
/// this much before it costs.
///
/// The game reads a cell as two planes, so the terrain under a road is never exactly plane; this is the slack the
/// flatness rule leaves it. A start value, to be measured in Task 8 of the plan.
pub const FLAT_TOLERANCE_M: f64 = 0.05;

/// What counts as level across the road, in metres of fall over the road's width, before the cross-fall rule
/// costs: the lean of a road that is meant to have none.
///
/// A start value, to be measured in Task 8 of the plan.
pub const EQUAL_TOLERANCE_M: f64 = 0.01;

/// The most unknowns the solve hands to the solver: four million heights.
///
/// The solver works on a dense factorisation of its rows, so the memory it needs grows much faster than this
/// number; the cap protects the 12 GB the build runs in, and a corridor this large is a bug in the corridor, not a
/// map to solve. Task 8 of the plan measures the number a real map has.
pub const MAX_UNKNOWNS: usize = 4_000_000;
