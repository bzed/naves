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
//!   over all roads and over the ground under every bridge span, with the vertices a road edit holds kept fixed
//!   ([`Corridor`]).
//! - The rules of the road network (grade, grade break, cross fall, flatness, banks) become rows of one sparse
//!   quadratic program on [`crate::qp`], each with a costly slack, so that an impossible site ends as a finding and
//!   not as a failure. The rows are built in `rules`; a slack the solution used comes back in [`GridSolved::slacks`],
//!   which is the report of the solve.
//! - What a road runs into becomes rows the same way, in `structures`: the level of every bridge deck
//!   ([`GridSolved::decks`]), its ends on the ground, the clearance under it and over a road it crosses
//!   ([`GridCrossing`]), the planes of the junctions and rings, the surfaces of the lots, and the water beside a
//!   road.
//! - What a car drives on is read from the terrain through the weights [`Corridor`] numbers, which is why the cell
//!   rule of the game had to be measured first.
//! - The result is the terrain, and the report of what the solve could not keep: the slacks it used
//!   ([`GridSolved::slacks`]) merged into one [`GridFinding`] per rule and 50 m square ([`violations`] turns them
//!   into the findings of the build), and the roads as the solved terrain carries them ([`GridSolved::profiles`]).
//!
//! The values this module builds the program from live in [`constants`]; each is a start value to be measured.
//! Nothing is removed: today's per-joint solve stays, and the build chooses between the two.

pub mod constants;

mod corridor;
mod findings;
pub(crate) mod rules;
mod structures;

use corridor::corridor_widths;
pub use corridor::{Corridor, corridor, corridor_limited};
pub use findings::{GridFinding, SQUARE_M as FINDING_SQUARE_M, rail_water_violations, violations};
pub use structures::GridCrossing;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use crate::bridgeground::BridgeSpan;
use crate::heightmap::Heightmap;
use crate::junctions::Junctions;
use crate::profile::{Clearance, Profiles, RoadStrip};
use crate::qp;
use crate::roadplace::PlacedNetwork;

/// What the grid height solve works on.
#[derive(Clone, Copy)]
pub struct GridInput<'a> {
    /// The ground the solve starts from, and the terrain it writes the solved heights into.
    pub base: &'a Heightmap,
    /// The placed roads: a strip's family is `net.roads[strip.slots[k]].family`.
    pub net: &'a PlacedNetwork,
    /// The roads' strips, as [`crate::profile`] solved them.
    pub strips: &'a [RoadStrip],
    /// Empty, or one flag per vertex of `base.h`: a held vertex keeps its height.
    pub held: &'a [bool],
    /// Empty, or one flag per vertex of `base.h`: the vertices of `held` that are the water's beds and not the hand's
    /// (a subset of `held`). A railway's height is a constant for the water: the beds hold no vertex of a railway's bed,
    /// the railways' own solve does not see them, and no row of the water binds them (water plan Task 5, review finding
    /// I4). A road still keeps to them, and a place where a railway or a road parts from a bed is a finding of the
    /// water's ([`GridSolved::held_footprint`], [`GridSolved::rails_in_water`]).
    pub water_held: &'a [bool],
    /// The junctions of the network: a junction, a ring and a lot hold the ground they cover on one surface.
    pub junctions: &'a Junctions,
    /// The decks of the placed bridges, as [`crate::bridgeground`] gives them.
    pub spans: &'a [BridgeSpan],
    /// Where a bridge crosses a road, with the thickness of its deck there.
    pub crossings: &'a [GridCrossing],
    /// The stretches held at one height where two meet: the branch of a turnout and the stretch that carries the turnout
    /// ([`crate::profile::turnout_ties`]); the height rows of both are tied at the point, within a slack.
    pub ties: &'a [crate::profile::LevelTie],
    /// The bank ties of the members that run side by side, road-sided ([`crate::corridor::bank_ties`] after
    /// [`crate::corridor::road_sided`]): the terrain under the two ends of a tie differs by no more than the slope
    /// between them takes, and a railway's end is a constant (the rail is never pulled toward a road).
    pub banks: &'a [crate::corridor::BankTie],
    /// The water surface at a map point in metres, `None` where there is no water.
    pub water_level: &'a dyn Fn(f64, f64) -> Option<f64>,
}

impl std::fmt::Debug for GridInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GridInput")
            .field("cell_m", &self.base.cell_m)
            .field("size", &self.base.size)
            .field("roads", &self.net.roads.len())
            .field("strips", &self.strips.len())
            .field("held", &self.held.len())
            .field("water_held", &self.water_held.len())
            .field("junctions", &self.junctions.points.len())
            .field("spans", &self.spans.len())
            .field("crossings", &self.crossings.len())
            .field("ties", &self.ties.len())
            .field("banks", &self.banks.len())
            .finish_non_exhaustive()
    }
}

/// A rule the grid height solve had to give way on: which slack, what for, where.
#[derive(Debug, Clone, PartialEq)]
pub struct Slack {
    /// The slack unknown in the problem, after the corridor's unknowns.
    pub unknown: usize,
    /// The rule the slack belongs to.
    pub rule: SlackRule,
    /// The map point the row was written at, in metres.
    pub at: (f64, f64),
    /// The index into [`PlacedNetwork::roads`] of the road the row belongs to, `None` where it belongs to no single
    /// road (a bank between two vertices, a bridge deck, a junction plane or the water).
    pub road: Option<usize>,
}

/// The rule a [`Slack`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SlackRule {
    /// The grade along a road is steeper than [`crate::limits::grade_ceiling`] allows (rise over run).
    Grade,
    /// The grade of a road changes faster than its vertical radius, or than the ramp-zone limit, allows (change of
    /// grade, rise over run).
    GradeBreak,
    /// A road leans across more than [`crate::limits::CROSS_FALL_LIMIT`] allows (rise over width).
    Lean,
    /// A road's surface is not flat across, or the ground of a junction, a ring or a lot is not on its surface: an
    /// inner point misses the line from edge to edge, or a vertex misses the plane (metres).
    FlatAcross,
    /// Two neighbouring vertices outside a road's footprint differ by more than the cut or the fill slope allows
    /// (metres).
    Bank,
    /// A bridge hangs too low: the ground under a span does not stay below its underside, or the deck leaves too
    /// little room over a road it crosses (metres).
    Clearance,
    /// As [`SlackRule::Clearance`], at a crossing of a road and a rail.
    RailClearance,
    /// As [`SlackRule::Clearance`], over the water under the deck.
    WaterClearance,
    /// The terrain at the end of a bridge deck does not meet the deck (metres).
    DeckEnd,
    /// The ground of a road lies below the water surface beside it (metres).
    Water,
    /// The branch of a turnout does not meet the height of the stretch that carries the turnout (metres).
    BranchTie,
    /// Two members side by side differ in height by more than the slope between them takes (metres).
    BankTie,
    /// A tie of a road to the bank top of the water it crosses could not be held: the road is that far below the bank
    /// top (metres). The water's ties are the water's finding, not a conflict of the corridor's (water plan Task 5,
    /// review finding N3).
    WaterTie,
}

/// A slack with the amount of it the solution used, in the rule's own unit: rise over run for
/// [`SlackRule::Grade`], [`SlackRule::GradeBreak`] and [`SlackRule::Lean`], metres for the others.
#[derive(Debug, Clone, PartialEq)]
pub struct UsedSlack {
    /// The rule, and where it was given way on.
    pub slack: Slack,
    /// How much of it the solution used.
    pub amount: f64,
}

/// The result of the grid height solve.
#[derive(Debug, Clone, PartialEq)]
pub struct GridSolved {
    /// `base` with the solved unknowns written into it, as the `f32` a heightmap carries.
    pub heightmap: Heightmap,
    /// Every slack the solution used more than [`constants::SLACK_REPORT`] of, in the order the rows made them.
    pub slacks: Vec<UsedSlack>,
    /// The level every deck of a bridge stretch was solved to, by stretch id.
    pub decks: BTreeMap<String, f64>,
    /// The roads as the solved terrain carries them, for the placement and the report: every joint keeps its x and
    /// y, with its height from the solved deck or from the solved terrain.
    pub profiles: Profiles,
    /// What the solve could not keep, one finding per rule and 50 m square: see [`GridFinding`].
    pub findings: Vec<GridFinding>,
    /// The vertices the corridor shaped, sorted and without repetition: the unknowns of the solve, which are the road
    /// and rail footprints and their slopes on the vertices around them, and the vertices a road edit holds. Every
    /// other vertex of [`GridSolved::heightmap`] carries the height `base` gives it.
    ///
    /// It is what a build takes its ground from: outside these vertices the terrain it starts from is not the original
    /// ground but whatever else shaped it, such as the beds the water dug (water plan Task 5, ruling N1).
    pub shaped: Vec<usize>,
    /// The vertices of the beds of the railways (within the rail's half width of a segment that is no deck and no
    /// abandoned line's path), sorted: a railway's height is a constant, so a build that puts the ground the water dug
    /// back after the solve leaves these vertices as the solve made them.
    pub rail_beds: Vec<usize>,
    /// Every vertex of a road's or a railway's footprint that the water holds ([`GridInput::water_held`]), with the height
    /// the line wants there, sorted by vertex: the solve cannot move such a vertex of a road, so a build compares these
    /// heights with the beds the water dug (see [`crate::conform::held_bed_conflicts`]).
    pub held_footprint: Vec<HeldFootprint>,
    /// The places where a railway's bed lies under the water surface ([`GridInput::water_level`]), one per 50 m square at
    /// its worst, sorted by place: the track does not give way, so the water is the one that loses.
    pub rails_in_water: Vec<RailInWater>,
    /// The size of the problem and the time the solver took: measurement only, never part of the result.
    pub size: SolveSize,
}

/// A vertex of a footprint that the water holds, and the height the line wants over it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldFootprint {
    /// The vertex, an index into [`Heightmap::h`].
    pub vertex: usize,
    /// The height the line wants at the vertex, in metres: a road's own height at the nearest point of its strip, a
    /// railway's the height the solve gave its bed.
    pub height: f64,
    /// Whether the line is a railway.
    pub rail: bool,
}

/// A place where a railway's bed lies under the water surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailInWater {
    /// The vertex of the bed, in map metres.
    pub at: (f64, f64),
    /// The height of the bed there, in metres.
    pub height: f64,
    /// The height of the water surface there, in metres.
    pub surface: f64,
}

/// How large the quadratic program of one grid height solve was, and how long the solver took on it.
///
/// Measurement only: the solve's output is the same whatever these numbers are, and they are not part of what the
/// build writes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolveSize {
    /// The unknowns of the program: the corridor's vertices, and a slack, an excess, a deck or a plane term after
    /// them.
    pub unknowns: usize,
    /// The linear rows of the program.
    pub rows: usize,
    /// The nonzeros of its rows, its squares and its linear cost.
    pub nonzeros: usize,
    /// The seconds the solver took.
    pub seconds: f64,
    /// The iterations the solver took.
    pub iterations: u32,
    /// Whether the solver stopped at `AlmostSolved` (its tolerance was not quite reached) rather than `Solved`.
    pub almost_solved: bool,
}

/// How close a joint of a road has to be to the port of a bridge span to take that span's deck level, in metres.
const DECK_PORT_M: f64 = 0.5;

/// Solves the heights of the grid vertices around `input`'s roads, with [`crate::qp::solve`].
///
/// # Errors
///
/// [`GridSolveError::Invalid`] for input the solve cannot work on (see [`corridor`]), and
/// [`GridSolveError::NotSolved`] when the quadratic program has no solution.
pub fn solve_grid(input: &GridInput<'_>) -> Result<GridSolved, GridSolveError> {
    let report = std::cell::RefCell::new(None);
    let mut solved = solve_grid_with(input, &|problem| {
        let (x, reported) = qp::solve_reported(problem)?;
        *report.borrow_mut() = Some(reported);
        Ok(x)
    })?;
    if let Some(reported) = report.into_inner() {
        solved.size.iterations = reported.iterations;
        solved.size.almost_solved = reported.status == "AlmostSolved";
    }
    Ok(solved)
}

/// The railways' strips of an input that has roads as well: what the solve of the railways alone is given.
struct RailsAlone {
    /// The strips of the railways.
    strips: Vec<RoadStrip>,
    /// The vertices the hand holds: the water's beds are not among them, a railway never sees them.
    held: Vec<bool>,
}

impl RailsAlone {
    /// `input` with the railways' strips only: no road, no junction, no bridge, no crossing and no bank tie.
    fn input<'a>(&'a self, input: &GridInput<'a>) -> GridInput<'a> {
        GridInput {
            base: input.base,
            net: input.net,
            strips: &self.strips,
            held: &self.held,
            water_held: &[],
            junctions: &NO_JUNCTIONS,
            spans: &[],
            crossings: &[],
            ties: input.ties,
            banks: &[],
            // the railways alone are solved as they are with no water at all
            water_level: &no_water,
        }
    }
}

/// No water anywhere: the level of the railways' own solve.
fn no_water(_: f64, _: f64) -> Option<f64> {
    None
}

/// No junctions: the solve of the railways alone has none (a railway is none of the road network's junctions).
static NO_JUNCTIONS: Junctions = Junctions {
    rings: Vec::new(),
    lots: Vec::new(),
    points: Vec::new(),
    links: Vec::new(),
    unresolved: Vec::new(),
    bridge_lines: Vec::new(),
};

/// The railways' strips of `input` where it has a road as well, `None` where it has none of either: with no road there
/// is nothing that could pull a railway, and with no railway nothing to hold.
fn rails_alone_input(input: &GridInput<'_>) -> Option<RailsAlone> {
    let is_rail = |strip: &RoadStrip| strip_is_rail(input.net, strip);
    let (rails, roads): (Vec<&RoadStrip>, Vec<&RoadStrip>) =
        input.strips.iter().partition(|strip| is_rail(strip));
    (!rails.is_empty() && !roads.is_empty()).then(|| RailsAlone {
        strips: rails.into_iter().cloned().collect(),
        held: hand_held(input),
    })
}

/// [`solve_grid`] with the solver given, so that a test can watch what the solve hands to it.
///
/// # Errors
///
/// [`GridSolveError::Invalid`] for input the solve cannot work on, a strip on a road the network does not have, a
/// joint height that is no number, or a solver that returns a number of values the problem does not have or a height
/// that is no `f32`; [`GridSolveError::NotSolved`] when the solver does not solve the program.
pub fn solve_grid_with(
    input: &GridInput<'_>,
    solver: &dyn Fn(&qp::Problem) -> Result<Vec<f64>, qp::QpError>,
) -> Result<GridSolved, GridSolveError> {
    let _span = tracing::debug_span!("fn.gridsolve.solve_grid").entered();
    // the beds of the railways: a track never gives way, so the water holds none of its vertices
    let (rail_footprint, rail_widened) = rail_beds_of(input);
    let held = held_without_rail_beds(input, &rail_footprint);
    let corridor = corridor_widths(
        input.base,
        input.strips,
        &|strip, k| rules::half_width_of(input.net, strip, k),
        input.spans,
        &held,
        constants::MAX_UNKNOWNS,
    )?;
    let mut builder = rules::Builder::new(input.base, input.net, input.strips, &corridor)?;
    builder.widen_rail_beds(&rail_widened, &corridor);
    builder.add_ties(input.net, input.strips, input.ties);
    builder.add_bank_ties(input.net, input.strips, input.banks);
    // a railway's height is never pulled toward a road: with both in the solve, the railways are solved alone first (their
    // own rows, the turnouts' ties, no road, no bank tie) and their beds are held at that
    if let Some(rails) = rails_alone_input(input) {
        let alone = solve_grid_with(&rails.input(input), solver)?;
        builder.hold_rail_beds(&alone.heightmap);
    }
    let decks = builder.add_structures(input, &corridor, &rail_footprint)?;
    let started = Instant::now();
    let x = {
        let _qp = tracing::debug_span!("fn.gridsolve.qp_solve").entered();
        solver(&builder.problem).map_err(GridSolveError::NotSolved)?
    };
    let seconds = started.elapsed().as_secs_f64();
    if x.len() != builder.problem.unknowns {
        return Err(GridSolveError::Invalid {
            what: format!(
                "the solver returned {} values for {} unknowns",
                x.len(),
                builder.problem.unknowns
            ),
        });
    }
    let mut heightmap = input.base.clone();
    for (unknown, &vertex) in corridor.vertices.iter().enumerate() {
        let height = narrow(x.get(unknown).copied().unwrap_or(f64::NAN), vertex)?;
        match heightmap.h.get_mut(vertex) {
            Some(slot) => *slot = height,
            None => {
                return Err(GridSolveError::Invalid {
                    what: format!(
                        "the corridor names vertex {vertex}, which the heightmap does not have"
                    ),
                });
            }
        }
    }
    let mut slacks = Vec::new();
    for slack in std::mem::take(&mut builder.slacks) {
        let amount = x.get(slack.unknown).copied().unwrap_or(0.0);
        if !amount.is_finite() {
            continue;
        }
        // a slack bounded by ≥ 0 can come back a few 1e-9 below zero (see `qp::solve`)
        let amount = amount.max(0.0);
        if amount > constants::SLACK_REPORT {
            slacks.push(UsedSlack { slack, amount });
        }
    }
    let decks: BTreeMap<String, f64> = decks
        .into_iter()
        .filter_map(|(stretch, unknown)| {
            let level = x.get(unknown).copied()?;
            level.is_finite().then_some((stretch, level))
        })
        .collect();
    let profiles = solved_profiles(input, &heightmap, &decks);
    let findings = findings::of_slacks(input.net, &slacks);
    // a water tie with no joint to hold it is reported where the road ends under the bank top, as the joint solve does
    let findings = findings::with_dropped_ties(findings, builder.dropped_water(), &heightmap);
    let held_footprint = held_footprint(input, &builder, &heightmap, &rail_footprint);
    let rails_in_water = rails_in_water(input, &builder, &heightmap, &rail_footprint);
    let mut shaped = corridor.vertices.clone();
    shaped.extend(corridor.fixed.iter().copied());
    shaped.sort_unstable();
    shaped.dedup();
    let size = SolveSize {
        unknowns: builder.problem.unknowns,
        rows: builder.problem.rows.len(),
        nonzeros: builder.problem.nonzeros(),
        seconds,
        iterations: 0,
        almost_solved: false,
    };
    Ok(GridSolved {
        heightmap,
        slacks,
        decks,
        profiles,
        findings,
        shaped,
        rail_beds: rail_footprint.into_iter().collect(),
        held_footprint,
        rails_in_water,
        size,
    })
}

/// Whether segment `k` of `strip` is a railway's: a rail family that is no abandoned line's path (which has a road's
/// weight and a road's finding).
fn is_track(net: &PlacedNetwork, strip: &RoadStrip, k: usize) -> bool {
    strip.slots.get(k).is_some_and(|&slot| {
        net.roads
            .get(slot)
            .is_some_and(|road| road.family.is_rail())
            && !net.path_roads.contains(&slot)
    })
}

/// The vertices of the beds of the railways of `input` and, of them, the ones the water's beds widen it by
/// ([`corridor::rail_footprint`]).
fn rail_beds_of(input: &GridInput<'_>) -> (BTreeSet<usize>, BTreeSet<usize>) {
    corridor::rail_footprint(
        input.base,
        input.strips,
        &|strip, k| rules::half_width_of(input.net, strip, k),
        &|strip, k| is_track(input.net, strip, k),
        &|vertex| input.water_held.get(vertex).copied().unwrap_or(false),
    )
}

/// The flags the corridor is made with: `input.held` without the water's beds where a railway does not keep to them. With
/// no road among the strips that is every bed (the solve is the railways' own, and a bed that fixes a vertex beside the track
/// bends the track's heights through the rows of the banks); with roads, the beds under a railway's bed (the railways' own
/// solve, [`rails_alone_input`], has none of them, and the bed is held at what it gave).
fn held_without_rail_beds<'a>(
    input: &GridInput<'a>,
    rail_footprint: &BTreeSet<usize>,
) -> std::borrow::Cow<'a, [bool]> {
    let wet = |vertex: usize| input.water_held.get(vertex).copied().unwrap_or(false);
    let only_rails = input
        .strips
        .iter()
        .all(|strip| strip_is_rail(input.net, strip));
    if only_rails {
        return std::borrow::Cow::Owned(hand_held(input));
    }
    if !rail_footprint.iter().any(|&vertex| wet(vertex)) {
        return std::borrow::Cow::Borrowed(input.held);
    }
    let mut held = input.held.to_vec();
    for &vertex in rail_footprint {
        if let Some(flag) = held.get_mut(vertex).filter(|_| wet(vertex)) {
            *flag = false;
        }
    }
    std::borrow::Cow::Owned(held)
}

/// `input.held` without the water's beds: the vertices the hand holds.
fn hand_held(input: &GridInput<'_>) -> Vec<bool> {
    input
        .held
        .iter()
        .enumerate()
        .map(|(vertex, &held)| held && !input.water_held.get(vertex).copied().unwrap_or(false))
        .collect()
}

/// Whether the strip is a railway's: its first segment lies on a road of a rail family.
fn strip_is_rail(net: &PlacedNetwork, strip: &RoadStrip) -> bool {
    strip
        .slots
        .first()
        .and_then(|slot| net.roads.get(*slot))
        .is_some_and(|road| road.family.is_rail())
}

/// The footprint vertices of `input` that the water holds, with the height each line wants there: the strip's own height
/// at the nearest point for a road, the solved height of the bed for a railway.
fn held_footprint(
    input: &GridInput<'_>,
    builder: &rules::Builder<'_>,
    solved: &Heightmap,
    rail_footprint: &BTreeSet<usize>,
) -> Vec<HeldFootprint> {
    if input.water_held.is_empty() {
        return Vec::new();
    }
    let mut out = builder.held_footprint(input.water_held);
    for point in &mut out {
        if point.rail && rail_footprint.contains(&point.vertex) {
            point.height = solved
                .h
                .get(point.vertex)
                .map_or(point.height, |&h| f64::from(h));
        }
    }
    out
}

/// The places where the bed of a railway lies more than [`constants::SLACK_REPORT`] under the water surface, one per 50 m
/// square at the deepest.
fn rails_in_water(
    input: &GridInput<'_>,
    builder: &rules::Builder<'_>,
    solved: &Heightmap,
    rail_footprint: &BTreeSet<usize>,
) -> Vec<RailInWater> {
    let mut squares: BTreeMap<(i64, i64), (f64, RailInWater)> = BTreeMap::new();
    for &vertex in rail_footprint {
        let (Some(at), Some(&height)) = (builder.position(vertex), solved.h.get(vertex)) else {
            continue;
        };
        let Some(surface) = (input.water_level)(at.0, at.1).filter(|level| level.is_finite())
        else {
            continue;
        };
        let under = surface - f64::from(height);
        if under <= constants::SLACK_REPORT {
            continue;
        }
        let Some(square) = findings::square_of(at) else {
            continue;
        };
        let found = RailInWater {
            at,
            height: f64::from(height),
            surface,
        };
        let worst = squares.entry(square).or_insert((under, found));
        if under > worst.0 {
            *worst = (under, found);
        }
    }
    squares.into_values().map(|(_, found)| found).collect()
}

/// The roads as the solved `heightmap` carries them: every joint of `input`'s strips keeps its x and y, and its z is
/// the deck level where the joint is the end of a solved deck (within [`DECK_PORT_M`]), else the height the game
/// reads from the solved terrain at that point.
///
/// The clearance under every crossing of [`GridCrossing`] that the solve gave a deck comes from the same terrain, so
/// a site reads what a car will find under the deck and not what the profile solve guessed before.
fn solved_profiles(
    input: &GridInput<'_>,
    heightmap: &Heightmap,
    decks: &BTreeMap<String, f64>,
) -> Profiles {
    let strips: Vec<RoadStrip> = input
        .strips
        .iter()
        .map(|strip| RoadStrip {
            joints: strip
                .joints
                .iter()
                .map(|&(x, y, _)| {
                    let z = deck_at(input.spans, decks, (x, y))
                        .unwrap_or_else(|| heightmap.sample_game(x, y));
                    (x, y, z)
                })
                .collect(),
            ..strip.clone()
        })
        .collect();
    let clearances: Vec<Clearance> = input
        .crossings
        .iter()
        .filter_map(|crossing| {
            let deck = *decks.get(&crossing.stretch)?;
            // the water's clearance is measured by the build against the water
            if crossing.level.is_some() {
                return None;
            }
            Some(Clearance {
                at: crossing.at,
                reached: deck
                    - crossing.thickness
                    - heightmap.sample_game(crossing.at.0, crossing.at.1),
                wanted: crossing.wanted,
                rail: crossing.rail,
            })
        })
        .collect();
    Profiles {
        clearances,
        // the ties are the solve's own: a slack it used is a finding, not a profile
        banks: Vec::new(),
        strips,
        excesses: Vec::new(),
    }
}

/// The deck level at `at`: the level of the first span of `spans` that has a port within [`DECK_PORT_M`] of `at` and
/// whose stretch the solve gave a deck.
fn deck_at(spans: &[BridgeSpan], decks: &BTreeMap<String, f64>, at: (f64, f64)) -> Option<f64> {
    for span in spans {
        let port = [span.first, span.second]
            .iter()
            .any(|port| (port.0 - at.0).hypot(port.1 - at.1) <= DECK_PORT_M);
        if !port {
            continue;
        }
        if let Some(&level) = decks.get(&span.stretch) {
            return Some(level);
        }
    }
    None
}

/// The height the solve found, as the `f32` a heightmap carries, checked.
fn narrow(value: f64, vertex: usize) -> Result<f32, GridSolveError> {
    if !value.is_finite() {
        return Err(GridSolveError::Invalid {
            what: format!("the solve gave vertex {vertex} the height {value}"),
        });
    }
    let narrowed = as_f32(value);
    if !narrowed.is_finite() {
        return Err(GridSolveError::Invalid {
            what: format!("the height {value} of vertex {vertex} does not fit in an f32"),
        });
    }
    Ok(narrowed)
}

/// `value` as an `f32`: finite, and checked by [`narrow`] to stay finite.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the caller checks that the value is finite and that the f32 it becomes is finite too"
)]
fn as_f32(value: f64) -> f32 {
    value as f32
}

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
