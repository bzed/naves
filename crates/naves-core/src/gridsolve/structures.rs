// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of what a road runs into: bridge decks, junction and ring planes, lot surfaces, and water.
//!
//! These are the structures the terrain has to meet on top of the road rules of [`super::rules`], all written the
//! same way: on the terrain the game reads back, as one equation of the corridor's unknowns.
//!
//! - A **deck** is one level per bridge stretch ([`crate::bridgeground::BridgeSpan`]), so a bridge is level along its
//!   whole length: at each end that is no joint of two parts the ground has to meet it, under the span the ground
//!   stays below the underside it hangs down to plus [`BRIDGE_AIR_M`] and, within the end guard of a free end, below
//!   the deck's surface (the same vertices and the same heights the build's own check measures, see
//!   [`crate::conform::spans_above_underside`]), and over a road it crosses the deck keeps
//!   [`crate::profile::BRIDGE_CLEARANCE_M`] above the ground the road below lies on.
//! - A **junction** and a **ring** hold the ground of their patch on a plane of three free unknowns: the plane may
//!   tilt along the ground it found, and the ground of the patch is moved onto it.
//! - A **lot**'s surface is not free: it is the surface [`crate::lot`] fitted, and the ground of a road over a lot
//!   is held to it.
//! - **Water** is a lower bound on the ground of a road: the terrain under a road never lies below the water surface
//!   there.
//!
//! Everything that a site can make impossible carries a slack, like the rules of the roads: a deck that cannot reach
//! the ground, ground that cannot fall below an underside, a plane a footprint cannot meet, and a road under water
//! come back as a reported [`SlackRule`], never as a failure. Edits still win: a held vertex enters every row as a
//! constant, so the rule around it slacks instead of moving it.

use std::collections::{BTreeMap, BTreeSet};

use crate::bridgeground::BridgeSpan;
use crate::conform::{BRIDGE_AIR_M, Grid, band, free_ends, guard_length};
use crate::junctions::Junctions;

use super::constants::{EQUAL_TOLERANCE_M, RAIL_SLACK_COST, SLACK_COST, W_GROUND};
use super::corridor::Corridor;
use super::rules::{Builder, Expr};
use super::{GridInput, GridSolveError, SlackRule};

/// Two ports of one bridge closer than this are one port: the joint of two parts of a deck, not an end of it.
const SHARED_PORT_M: f64 = 0.5;

/// A bridge over a road, as the build measured it: where the deck of `stretch` crosses the road below, and how
/// thick the deck is there (what hangs below its surface).
#[derive(Debug, Clone, PartialEq)]
pub struct GridCrossing {
    /// The id of the bridge stretch, as its [`BridgeSpan`]s name it.
    pub stretch: String,
    /// Where the deck crosses the road below, in map metres.
    pub at: (f64, f64),
    /// How thick the deck is at the crossing, in metres: what hangs below its surface there.
    pub thickness: f64,
    /// The room the deck keeps over the line below, in metres: [`crate::profile::BRIDGE_CLEARANCE_M`], or
    /// [`crate::rail::RAIL_CLEARANCE_M`] for a road bridge over a rail.
    pub wanted: f64,
    /// Whether one of the two lines is a rail: a shortage is `rail_clearance`, not `bridge_clearance`.
    pub rail: bool,
    /// The height of the water below the deck there, in metres, where the deck crosses water and not a road: the
    /// clearance is over this fixed level, and a shortage is `water_clearance`.
    pub level: Option<f64>,
}

impl Builder<'_> {
    /// Adds the rows of `input`'s decks, junction and ring planes, lot surfaces and water, after the road's own
    /// rules, and returns the deck unknown of every bridge stretch by its id.
    ///
    /// The rows are added in a fixed order — decks by stretch id, then junction points, rings, lots and water, each
    /// in input order and, inside one, in sorted vertex order — so the same input always gives the same program.
    ///
    /// # Errors
    ///
    /// [`GridSolveError::Invalid`] when a span, a junction, a ring or a crossing of `input` has a height, a place or
    /// a thickness that is no number, or the water surface there is no number.
    pub(crate) fn add_structures(
        &mut self,
        input: &GridInput<'_>,
        corridor: &Corridor,
        rails: &BTreeSet<usize>,
    ) -> Result<Vec<(String, usize)>, GridSolveError> {
        // the rows below are added through `&mut self`, so the footprint the road rules found is taken once
        let footprint = self.footprint().clone();
        let decks = self.add_decks(input)?;
        self.add_junctions(input.junctions, &footprint)?;
        self.add_rings(input.junctions, &footprint)?;
        self.add_lots(input.junctions, corridor)?;
        self.add_water(input, &footprint, rails)?;
        Ok(decks)
    }

    /// The level of every bridge stretch and its rows, by stretch id.
    fn add_decks(&mut self, input: &GridInput<'_>) -> Result<Vec<(String, usize)>, GridSolveError> {
        let mut by_stretch: BTreeMap<&str, Vec<(usize, &BridgeSpan)>> = BTreeMap::new();
        for (index, span) in input.spans.iter().enumerate() {
            if !span.first.2.is_finite() || !span.second.2.is_finite() {
                return Err(invalid(format!(
                    "a span of bridge {} runs from deck height {} to {}, which is no height",
                    span.stretch, span.first.2, span.second.2
                )));
            }
            by_stretch
                .entry(span.stretch.as_str())
                .or_default()
                .push((index, span));
        }
        // the free ends of every span of the network: a deck meets the ground at its free ends, and only there is
        // the ground inside it held to its surface
        let free = free_ends(input.spans);
        let grid = self.grid().ok_or_else(|| {
            invalid(
                "the terrain has no vertex grid for the decks to hold the ground against"
                    .to_string(),
            )
        })?;
        let mut decks = Vec::new();
        for (stretch, spans) in &by_stretch {
            let deck = self.new_free();
            // the deck keeps to the height the build gave it, as far as its ends, the ground under it and the roads
            // it crosses allow
            let wanted = spans
                .iter()
                .map(|(_, span)| span.first.2 + span.second.2)
                .sum::<f64>()
                / count(2 * spans.len());
            self.problem.add_square(W_GROUND, &[(deck, 1.0)], -wanted);
            for (k, (index, span)) in spans.iter().enumerate() {
                self.add_deck_ends(deck, span, spans, k);
                let ends = free.get(*index).copied().unwrap_or((false, false));
                self.add_deck_underside(deck, span, ends, grid);
            }
            for crossing in input.crossings.iter().filter(|c| c.stretch == *stretch) {
                self.add_crossing(deck, stretch, crossing)?;
            }
            decks.push(((*stretch).to_string(), deck));
        }
        Ok(decks)
    }

    /// The rows at the free ends of `span`: the terrain there meets the deck. A port shared with another span of
    /// the same stretch is the joint of two parts of one deck, not an end of it.
    fn add_deck_ends(
        &mut self,
        deck: usize,
        span: &BridgeSpan,
        spans: &[(usize, &BridgeSpan)],
        me: usize,
    ) {
        for port in [span.first, span.second] {
            let shared = spans.iter().enumerate().any(|(other, (_, candidate))| {
                other != me
                    && [candidate.first, candidate.second]
                        .iter()
                        .any(|q| (q.0 - port.0).hypot(q.1 - port.1) < SHARED_PORT_M)
            });
            if shared {
                continue;
            }
            let at = (port.0, port.1);
            let terrain = self.sample(at.0, at.1);
            let slack = self.new_slack(SlackRule::DeckEnd, at, None, SLACK_COST);
            self.bound(
                &terrain.sub(&Expr::unknown(deck)),
                EQUAL_TOLERANCE_M,
                slack,
                1.0,
            );
        }
    }

    /// The rows under `span`: the ground of every vertex the build's check counts as in the deck stays below what
    /// that check measures against (see [`crate::conform::spans_above_underside`]). Beyond the end guard of a free
    /// end that is the underside, the depth the deck hangs down to plus [`BRIDGE_AIR_M`]; inside it only the deck's
    /// surface, so the ground meets the deck at its end and not only on the line of its port. `ends` are the span's
    /// free ends, `grid` the terrain the check walks, so the rows cover its vertices and no others: the corridor
    /// reaches past the widest point of the part (see [`crate::gridsolve::corridor`]). A vertex an edit holds enters
    /// as its own height, so a deck over it is a finding and never a moved vertex.
    fn add_deck_underside(
        &mut self,
        deck: usize,
        span: &BridgeSpan,
        ends: (bool, bool),
        grid: Grid,
    ) {
        let length = span.length();
        let (first, second) = ends;
        let guard = guard_length(span, grid.cell());
        band(span, grid, |vertex, along, across, half| {
            if across.abs() > half {
                return;
            }
            let Some(at) = self.position(vertex) else {
                return;
            };
            let guarded = (first && along <= guard) || (second && along >= length - guard);
            let height = self.vertex(vertex).sub(&Expr::unknown(deck));
            let slack = self.new_slack(SlackRule::Clearance, at, None, SLACK_COST);
            // the deck's surface inside the guard, its underside (less the air kept below it) elsewhere
            let below = if guarded {
                0.0
            } else {
                -span.hang_at(along) - BRIDGE_AIR_M
            };
            self.bound_upper(&height, below, slack, 1.0);
        });
    }

    /// The row of `crossing`: the deck keeps [`crate::profile::BRIDGE_CLEARANCE_M`] over the ground the road it crosses lies on.
    fn add_crossing(
        &mut self,
        deck: usize,
        stretch: &str,
        crossing: &GridCrossing,
    ) -> Result<(), GridSolveError> {
        if !crossing.at.0.is_finite()
            || !crossing.at.1.is_finite()
            || !crossing.thickness.is_finite()
        {
            return Err(invalid(format!(
                "a crossing of bridge {stretch} is at ({}, {}) with a deck {} m thick",
                crossing.at.0, crossing.at.1, crossing.thickness
            )));
        }
        // the road below lies on the terrain there, water stands at its level
        let below = match crossing.level {
            Some(level) if !level.is_finite() => {
                return Err(invalid(format!(
                    "the water under bridge {stretch} is at {level}, which is no height"
                )));
            }
            Some(level) => Expr::constant(level),
            None => self.sample(crossing.at.0, crossing.at.1),
        };
        let clear = Expr::unknown(deck)
            .sub(&Expr::constant(crossing.thickness))
            .sub(&below);
        let rule = if crossing.level.is_some() {
            SlackRule::WaterClearance
        } else if crossing.rail {
            SlackRule::RailClearance
        } else {
            SlackRule::Clearance
        };
        let cost = if crossing.rail {
            RAIL_SLACK_COST
        } else {
            SLACK_COST
        };
        let slack = self.new_slack(rule, crossing.at, None, cost);
        self.bound_lower(&clear, crossing.wanted, slack, 1.0);
        Ok(())
    }

    /// The plane rows of the junctions: each holds the ground of its patch on a plane that may tilt.
    fn add_junctions(
        &mut self,
        junctions: &Junctions,
        footprint: &BTreeSet<usize>,
    ) -> Result<(), GridSolveError> {
        for junction in &junctions.points {
            if !junction.at.0.is_finite()
                || !junction.at.1.is_finite()
                || !junction.height.is_finite()
            {
                return Err(invalid(format!(
                    "the junction at ({}, {}) is at height {}, which is no place or no height",
                    junction.at.0, junction.at.1, junction.height
                )));
            }
            let at = junction.at;
            let patch = junction.patch_m;
            self.add_plane(at, junction.height, footprint, &|p| {
                (p.0 - at.0).hypot(p.1 - at.1) <= patch
            });
        }
        Ok(())
    }

    /// The plane rows of the rings, as [`Builder::add_junctions`] does them for a junction's patch.
    fn add_rings(
        &mut self,
        junctions: &Junctions,
        footprint: &BTreeSet<usize>,
    ) -> Result<(), GridSolveError> {
        for ring in &junctions.rings {
            if !ring.at.0.is_finite() || !ring.at.1.is_finite() || !ring.height.is_finite() {
                return Err(invalid(format!(
                    "the ring at ({}, {}) is at height {}, which is no place or no height",
                    ring.at.0, ring.at.1, ring.height
                )));
            }
            let at = ring.at;
            let radius = ring.radius;
            self.add_plane(at, ring.height, footprint, &|p| {
                (p.0 - at.0).hypot(p.1 - at.1) <= radius
            });
        }
        Ok(())
    }

    /// The rows of one free plane through `at` at `height`: the three unknowns of the plane, its cost against
    /// `height`, and every vertex of `footprint` that `within` holds on it.
    fn add_plane(
        &mut self,
        at: (f64, f64),
        height: f64,
        footprint: &BTreeSet<usize>,
        within: &dyn Fn((f64, f64)) -> bool,
    ) {
        let (a, b, c) = (self.new_free(), self.new_free(), self.new_free());
        self.problem.add_square(W_GROUND, &[(a, 1.0)], -height);
        for &vertex in footprint {
            let Some(p) = self.position(vertex) else {
                continue;
            };
            if !within(p) {
                continue;
            }
            let plane = Expr::unknown(a)
                .add(&Expr::unknown(b).scale(p.0 - at.0))
                .add(&Expr::unknown(c).scale(p.1 - at.1));
            let found = self.vertex(vertex);
            let slack = self.new_slack(SlackRule::FlatAcross, p, None, SLACK_COST);
            self.bound(&found.sub(&plane), EQUAL_TOLERANCE_M, slack, 1.0);
        }
    }

    /// The rows of the lot surfaces: the ground of a corridor vertex over a lot is held to the surface fitted there.
    fn add_lots(
        &mut self,
        junctions: &Junctions,
        corridor: &Corridor,
    ) -> Result<(), GridSolveError> {
        for lot in &junctions.lots {
            for &vertex in &corridor.vertices {
                let Some(p) = self.position(vertex) else {
                    continue;
                };
                if !lot.contains(p) {
                    continue;
                }
                let target = lot.surface.height_at(p);
                if !target.is_finite() {
                    return Err(invalid(format!(
                        "the surface of lot {} is at height {target} m at ({}, {})",
                        lot.group, p.0, p.1
                    )));
                }
                let found = self.vertex(vertex);
                let slack = self.new_slack(SlackRule::FlatAcross, p, None, SLACK_COST);
                self.bound(
                    &found.sub(&Expr::constant(target)),
                    EQUAL_TOLERANCE_M,
                    slack,
                    1.0,
                );
            }
        }
        Ok(())
    }

    /// The rows of the water: no ground of a road's footprint lies below the water surface there.
    fn add_water(
        &mut self,
        input: &GridInput<'_>,
        footprint: &BTreeSet<usize>,
        rails: &BTreeSet<usize>,
    ) -> Result<(), GridSolveError> {
        for &vertex in footprint {
            // a railway's height is a constant: the water gives it no row, and a track under the surface is the water's
            // finding after the solve (water plan Task 5, review finding I4)
            if rails.contains(&vertex) {
                continue;
            }
            // ground that keeps its height is nobody's to raise to the water: a bed the water dug is held below the
            // surface on purpose, and hand-shaped ground is the user's (water plan Task 5, ruling I4)
            if input.held.get(vertex).copied().unwrap_or(false) {
                continue;
            }
            let Some(p) = self.position(vertex) else {
                continue;
            };
            let Some(level) = (input.water_level)(p.0, p.1) else {
                continue;
            };
            if !level.is_finite() {
                return Err(invalid(format!(
                    "the water surface at ({}, {}) is {level} m",
                    p.0, p.1
                )));
            }
            let found = self.vertex(vertex);
            let slack = self.new_slack(SlackRule::Water, p, None, SLACK_COST);
            self.bound_lower(&found, level, slack, 1.0);
        }
        Ok(())
    }
}

/// `n` as a float: a count of ports of a bridge stays far below 2^53, so the f64 keeps it exact.
#[expect(
    clippy::cast_precision_loss,
    reason = "a bridge has a handful of spans, so a count of ports stays far below 2^53"
)]
fn count(n: usize) -> f64 {
    n as f64
}

/// An invalid input to the solve, saying what and where.
fn invalid(what: String) -> GridSolveError {
    GridSolveError::Invalid { what }
}
