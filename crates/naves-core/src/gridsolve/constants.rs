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

/// What one square metre of ground the solve moves away from the height it found costs.
///
/// The ground is what the map is; every other weight trades against it. A start value, to be measured in Task 8 of
/// the plan.
pub const W_GROUND: f64 = 1.0;

/// What one unit of grade above the family's aim (rise over run, as an excess unknown) costs, so that a road is
/// held to the grade it was built for and only leaves it where it has to.
///
/// Not a slack: the solve never reports it, it is the aim the road prefers. A start value, to be measured in Task 8
/// of the plan.
pub const W_GRADE_AIM: f64 = 1.0;

/// What one metre of lean, the fall from the left edge of a road to its right edge, costs when squared.
///
/// This is the aim across the road: [`crate::limits::CROSS_FALL_LIMIT`] only limits the lean, so on a hillside the
/// ground cost pulls the road back onto the slope and the road lies at the ceiling. The aim pulls the two edges to
/// one height, so a road across a slope is level across. Measured on Berchtesgaden at 2048
/// (`docs/research/2026-12-06-grid-height-solve-results.md`): 10 left 7.6 % of the road samples leaning more than 10 %,
/// 300 leaves 1.2 % (the joint solve 1.4 %); 1000 nearly doubles the grade findings.
pub const W_LEAN_AIM: f64 = 300.0;

/// What a square metre of second difference along or across the road costs (the curvature of the surface a car
/// drives on).
///
/// It keeps the terrain from kinking between the samples the rules are written on. A start value, to be measured in
/// Task 8 of the plan.
pub const W_SMOOTH: f64 = 30.0;

/// What one unit of slack costs, in the rule's own unit: the amount of a rule the solve gives way on.
///
/// It has to dominate [`W_GROUND`] by far, so that the solve takes a great deal of earthwork before it lets a rule
/// go, and the slack it then reports is a site that really cannot be built. A start value, to be measured in Task 8
/// of the plan.
pub const SLACK_COST: f64 = 1.0e4;

/// What one unit of slack costs on the rows of a railway (its grade, its change of grade, the clearance over or under
/// it): a thousand times [`SLACK_COST`].
///
/// A railway's limits are hard in the joint solve, which bends no profile for the ground; in the grid solve a slack at
/// the common cost gave them up wherever the ground cost of holding them was higher (a railway across a valley: 20 %
/// grade, 26 % change of grade on a line of 4 % and 0.5 %). At this cost the solve takes the earthwork instead; what
/// it cannot hold is a site that cannot be built, and is reported as before.
pub const RAIL_SLACK_COST: f64 = 1000.0 * SLACK_COST;

/// The amount a slack has to use before the solve reports it: below this it is the solver's own tolerance, not a
/// rule that was given up.
pub const SLACK_REPORT: f64 = 1.0e-3;

/// The most unknowns the solve hands to the solver: four million heights.
///
/// The solver works on a dense factorisation of its rows, so the memory it needs grows much faster than this
/// number; the cap protects the 12 GB the build runs in, and a corridor this large is a bug in the corridor, not a
/// map to solve. Task 8 of the plan measures the number a real map has.
pub const MAX_UNKNOWNS: usize = 4_000_000;
