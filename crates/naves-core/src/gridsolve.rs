// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The grid height solve: the heights of the terrain grid vertices around the roads, solved as one.
//!
//! The game gives a road no surface of its own: a car drives on the terrain under it, and the terrain is the grid
//! of heightmap vertices, read with the game's own cell rule ([`crate::heightmap::Heightmap::sample_game`],
//! `docs/formats/terrain-cell.md`). So this solve takes the heights of the grid vertices around the roads as its
//! unknowns and solves them together, instead of solving a height per road joint and shaping the terrain to it
//! afterwards.
//!
//! - [`corridor`] picks the unknowns: every vertex within a road's half width and a margin per side slope, unioned
//!   over all roads, with the vertices a road edit holds kept fixed ([`Corridor`]).
//! - The rules of the road network (grade, grade break, cross fall, flatness, banks, clearance) become rows of one
//!   sparse quadratic program on [`crate::qp`], each with a costly slack, so that an impossible site ends as a
//!   finding and not as a failure.
//! - What a car drives on is read from the terrain through the weights [`Corridor`] numbers, which is why the cell
//!   rule of the game had to be measured first.
//!
//! The values this module builds the program from live in [`constants`]; each is a start value to be measured.
//! Nothing is removed: today's per-joint solve stays, and the build chooses between the two.

pub mod constants;

mod corridor;

pub use corridor::{Corridor, corridor, corridor_limited};

/// Why the grid height solve did not run or did not come back with heights.
#[derive(Debug, thiserror::Error)]
pub enum GridSolveError {
    /// The input cannot be solved as it is: a heightmap or an edit list of the wrong shape, a terrain cell that is
    /// no cell, a road joint that is no position, or no ground height inside a corridor.
    #[error("invalid input to the grid height solve: {what}")]
    Invalid {
        /// What is wrong, and where.
        what: String,
    },
    /// The quadratic program found no solution.
    #[error(transparent)]
    NotSolved(#[from] crate::qp::QpError),
    /// More unknowns than the solve may hand to the solver.
    #[error("the grid height solve has {unknowns} unknowns, more than the limit {limit}")]
    TooLarge {
        /// The number of unknowns the corridor has.
        unknowns: usize,
        /// The number [`constants::MAX_UNKNOWNS`] allows.
        limit: usize,
    },
}
