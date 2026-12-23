// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The heights of the whole road network as one quadratic program
//! (`docs/superpowers/specs/2026-11-16-height-solve-design.md`): the grades (G), the vertical bends (B), the
//! junction tilts (T), the rows (N) of roads that share terrain cells and the clearance under bridges over roads
//! (C, [`add_clearances`]) are one problem, solved once.
//!
//! Every variable of every chain (see [`Chain`]) has a height that is an affine expression ([`Expr`]) in the
//! unknowns: its own unknown (a free variable), the plane of the junction that holds it, the plane of a ring,
//! or the height of the road its end lies on. A chain has a variable at the joints the solve adds where a road
//! enters or leaves the patch of a junction (see `holds::ramp_joints`), and the rows (G) and (B) near junctions and
//! deck ends are those of a ramp ([`ramp_anchors`], [`bend_limit`]). The unknowns are numbered, in this order: the free heights,
//! chain by chain in placement order and variable by variable; then one height per junction that holds a
//! variable (not on a ring), in the order of [`Junctions::points`]; then one tilt per such junction with a
//! through road, in the same order; then the slacks, in the order their rows are made. Each height and tilt
//! unknown is the offset from its target (the ground, the junction's ground, the tilt of the ground), which
//! keeps the numbers near zero.

use std::collections::{BTreeMap, BTreeSet};

use crate::bridgekind::BridgeLine;
use crate::catalog::Family;
use crate::corridor::{BankExcess, BankTie, TieEnd};
use crate::heightmap::Heightmap;
use crate::junctions::{Junction, JunctionKind, Junctions, RingPlane};
use crate::limits::{
    GRADE_BREAK_HARD, GRADE_BREAK_MAX, RAMP_ZONE_M, grade_aim, grade_ceiling, min_vertical_radius,
};
use crate::lot::LotSurface;
use crate::qp::{Problem, QpError, Row};
use crate::rail::{LEVEL_STEP_TOLERANCE_M, RAIL_GRADE_CHANGE, RAIL_MAX_GRADE};
use crate::roadplace::{PlacedKind, PlacedNetwork};

use super::{
    Chain, ChainCeilings, ChainEnds, GradeExcess, GradeExcessKind, MIN_STENCIL_M, NearbyPairs,
    ProfileError, Profiles, REFERENCE_M, RoadStrip, SMOOTHNESS, SegmentCeiling, chain_of,
    end_joins, holds, joint_heights, meeting_bounds, nearest_segment, ring_of, road_on_stretch,
    segment_grades, strip_of,
};

mod nearby;

pub(crate) use nearby::Apart;

/// Weight of a junction's height against the ground's.
const JUNCTION_GROUND: f64 = 2.0;
/// Weight of a junction's tilt against the ground's.
const JUNCTION_TILT: f64 = 2.0;
/// The lever, in metres, that turns a difference of tilt into a height in the cost.
const TILT_LEVER_M: f64 = 25.0;
/// Weight of the grade above the aim.
const AIM: f64 = 1.0;
/// Weight of the slacks of the rows that are kept unless nothing else is possible.
const HARD: f64 = 1.0e4;
/// Weight of the slack of the grade ceiling of a segment inside a ramp zone: twenty times [`HARD`], so that a hold or a
/// clearance, whose slacks also grow with their square, is given up before the ceiling is: the first of the order
/// next to a junction or the end of a deck. With the breaks of a ramp cheap, the ceiling is what keeps a ramp
/// drivable. Outside a ramp zone the slack costs [`HARD`], as before.
const CEILING: f64 = 20.0 * HARD;
/// What a metre of a grade break over the limit inside a ramp zone costs, per metre of the height misfit it makes
/// at the joint (the excess of the change of grade times the length of the shorter segment next to the joint, the
/// ramp itself): a hundred times what a metre of misfit to the ground costs at one metre (so that the limit stays firm
/// unless a hold or the grade ceiling needs it given up), a hundredth of what a metre of a hold that is given up
/// costs ([`HARD`]). The order of what gives way next to a junction or the end of a deck is then: the grade ceiling
/// and the hold ([`HARD`] a metre), the grade break, the smoothing and the ground.
const RAMP_BREAK_PER_M: f64 = 100.0;
/// How far over a limit a grade or a change of grade may be before it is a finding.
const EXCESS_TOLERANCE: f64 = 1.0e-4;

/// An affine expression `Σ c_k x_k + constant` in the unknowns.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Expr {
    /// The terms `(unknown, coefficient)`, each unknown once, in the order of the unknowns.
    pub terms: Vec<(usize, f64)>,
    /// The constant.
    pub constant: f64,
}

impl Expr {
    fn constant(constant: f64) -> Expr {
        Expr {
            terms: Vec::new(),
            constant,
        }
    }

    /// `x_unknown + offset`.
    fn unknown(unknown: usize, offset: f64) -> Expr {
        Expr {
            terms: vec![(unknown, 1.0)],
            constant: offset,
        }
    }

    /// `Σ factor · part`, each unknown once.
    fn sum(parts: &[(&Expr, f64)]) -> Expr {
        let mut terms: BTreeMap<usize, f64> = BTreeMap::new();
        let mut constant = 0.0;
        for (part, factor) in parts {
            for &(k, c) in &part.terms {
                *terms.entry(k).or_insert(0.0) += factor * c;
            }
            constant += factor * part.constant;
        }
        Expr {
            terms: terms.into_iter().filter(|(_, c)| *c != 0.0).collect(),
            constant,
        }
    }

    fn value(&self, x: &[f64]) -> f64 {
        self.terms
            .iter()
            .map(|&(k, c)| c * x.get(k).copied().unwrap_or(0.0))
            .sum::<f64>()
            + self.constant
    }

    /// The terms of the expression with `(unknown, coefficient)` added.
    fn terms_with(&self, unknown: usize, coefficient: f64) -> Vec<(usize, f64)> {
        let mut terms = self.terms.clone();
        terms.push((unknown, coefficient));
        terms
    }
}

/// Where the height of a variable comes from, before the unknowns are numbered.
#[derive(Debug, Clone, Copy)]
enum Source {
    /// A height that is given (a ring's plane).
    Constant(f64),
    /// The plane of junction `junction`: its height, its tilt times `lever`, less `drop`.
    Held {
        junction: usize,
        lever: f64,
        drop: f64,
    },
    /// Linear between the variables `from` and `to` of the chain `owner`, `t` of the way.
    Meets {
        owner: usize,
        from: usize,
        to: usize,
        t: f64,
    },
    /// Its own unknown.
    Free,
}

/// One chain of the model.
pub(crate) struct ModelChain {
    /// The roads of the chain, as indices into [`PlacedNetwork::roads`].
    roads: Vec<usize>,
    /// The index of its first road.
    first: usize,
    chain: Chain,
    /// The height of each variable.
    heights: Vec<Expr>,
    /// The junction that holds each variable.
    holders: Vec<Option<usize>>,
    /// The grade ceiling of each segment.
    ceiling: Vec<f64>,
    /// The smallest vertical radius.
    radius: f64,
    /// For a rail chain, the largest change of grade at a joint ([`RAIL_GRADE_CHANGE`]), which replaces the vertical
    /// radius and the ramp zones.
    rail: bool,
    /// The slack `f` of the grade rows of each segment that has them.
    over_ceiling: Vec<Option<usize>>,
    /// The ways along the chain, from its first joint, of the places the ramp zones are measured from (see
    /// [`ramp_anchors`]).
    anchors: Vec<f64>,
}

/// The unknowns of a junction: its height and, with a through road, its tilt.
#[derive(Debug, Clone, Copy)]
struct JunctionUnknowns {
    height: usize,
    tilt: Option<usize>,
    /// The tilt of the ground along the through road, what the tilt unknown is measured from.
    ground_tilt: f64,
}

/// The quadratic program of the heights of a network, and what is needed to read its solution.
pub(crate) struct Model {
    pub(crate) chains: Vec<ModelChain>,
    junctions: Vec<Option<JunctionUnknowns>>,
    pub(crate) problem: Problem,
    /// The pairs of spots the rows (N) were made from.
    pub(crate) pairs: NearbyPairs,
    /// The bank ties the rows (T2) were made from, in the order they were given.
    banks: Vec<PlacedTie>,
    /// The water ties that snapped to no joint of their road (see [`PlacedWater`]): their places are read after the solve.
    dropped_water: Vec<PlacedWater>,
}

/// A water tie that snapped to no joint of its road: kept with the place and the height the road has there, so that a
/// road under the bank top is still reported after the solve (water plan Task 5, ruling I2).
struct PlacedWater {
    at: (f64, f64),
    a: String,
    /// The road's height at its own place, between the joints that bracket it.
    height: Expr,
    bank_top: f64,
    soft: bool,
}

/// A [`BankTie`] as a model placed it: where it is, which two lines it holds together, and the two slack unknowns its
/// rows made.
struct PlacedTie {
    at: (f64, f64),
    a: String,
    b: String,
    at_b: (f64, f64),
    above: usize,
    below: usize,
    /// Whether this tie is the water's bank top (see [`BankTie::water`]).
    water: bool,
    /// Whether it gives way to every limit of the road (see [`BankTie::soft`]).
    soft: bool,
}

fn invalid(what: String) -> ProfileError {
    ProfileError::Invalid { what }
}

/// Whether the height and tilt of a junction are given instead of solved: a lot entry's, and a levelled crossing's
/// whose bridge keeps its line (see [`Junction::fixed`]).
fn given(junction: &Junction) -> bool {
    junction.kind == JunctionKind::LotEntry || junction.fixed
}

/// The ring whose plane a junction lies on.
fn ring_of_junction<'a>(junctions: &'a Junctions, junction: &Junction) -> Option<&'a RingPlane> {
    junctions
        .rings
        .iter()
        .find(|ring| !ring.stretches.is_disjoint(&junction.stretches))
}

/// The run of segment `i`, at least [`MIN_STENCIL_M`].
fn run_of(chain: &Chain, i: usize) -> f64 {
    chain
        .spacing
        .get(i)
        .copied()
        .unwrap_or(REFERENCE_M)
        .max(MIN_STENCIL_M)
}

/// The length of the deck that variable `v` stands for: along its joints.
fn deck_length(chain: &Chain, v: usize) -> f64 {
    chain
        .joints
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] if a.2 == v && b.2 == v => Some((b.0 - a.0).hypot(b.1 - a.1)),
            _ => None,
        })
        .sum()
}

/// The grade limits of each segment of a chain: [`segment_grades`] gives one per road that is not a bridge,
/// and the segment a road ends is the one between the variable before it and the variable it opens.
fn limits_per_segment(
    chain: &Chain,
    roads: &[usize],
    net: &PlacedNetwork,
    per_road: &[f64],
    base: f64,
) -> Vec<f64> {
    let mut out = vec![base; chain.spacing.len()];
    let mut counted = 0;
    for (k, road) in roads.iter().enumerate() {
        if net
            .roads
            .get(*road)
            .is_none_or(|r| r.kind == PlacedKind::Bridge)
        {
            continue;
        }
        let limit = per_road.get(counted).copied().unwrap_or(base);
        counted += 1;
        if let (Some(from), Some(to)) = (chain.joints.get(k), chain.joints.get(k + 1))
            && to.2 != from.2
            && let Some(slot) = to.2.checked_sub(1).and_then(|s| out.get_mut(s))
        {
            *slot = limit;
        }
    }
    out
}

/// What pass one finds for a chain: everything except the numbered unknowns.
struct Draft {
    roads: Vec<usize>,
    first: usize,
    chain: Chain,
    ring: bool,
    sources: Vec<Source>,
    holders: Vec<Option<usize>>,
    ground: Vec<f64>,
    aim: Vec<f64>,
    ceiling: Vec<f64>,
    radius: f64,
    /// Whether the chain is a railway (see [`ModelChain::rail`]).
    rail: bool,
    /// The junctions the strip runs through the patch of between a deck and the next variable.
    crossings: Vec<holds::Crossing>,
    /// The places the ramp zones are measured from, see [`ramp_anchors`].
    anchors: Vec<f64>,
}

/// The height of a ring's plane at `at`; an error that says where if it is not a number.
fn ring_height(plane: &RingPlane, at: (f64, f64)) -> Result<f64, ProfileError> {
    let height = plane.height_at(at);
    if height.is_finite() {
        Ok(height)
    } else {
        Err(invalid(format!(
            "the plane of the ring at ({:.1}, {:.1}) has no height at ({:.1}, {:.1})",
            plane.at.0, plane.at.1, at.0, at.1
        )))
    }
}

/// The height of a junction that holds its height and tilt itself (a lot entry), at `at`.
fn fixed_height(junction: &Junction, at: (f64, f64)) -> Result<f64, ProfileError> {
    let height = junction.height_at(at);
    if height.is_finite() {
        Ok(height)
    } else {
        Err(invalid(format!(
            "the plane of the junction at ({:.1}, {:.1}) has no height at ({:.1}, {:.1})",
            junction.at.0, junction.at.1, at.0, at.1
        )))
    }
}

/// Sets the source of every variable that a junction holds: the junction's plane, or a constant where the
/// junction lies on a ring or is a lot entry, whose height and tilt are given.
fn hold_sources(
    sources: &mut [Source],
    holds: &[Option<holds::Hold>],
    junctions: &Junctions,
    ids: &BTreeSet<String>,
) -> Result<(), ProfileError> {
    for (slot, hold) in sources.iter_mut().zip(holds) {
        let Some(hold) = hold else { continue };
        let at = &hold.at;
        let Some(j) = junctions.points.get(hold.junction) else {
            continue;
        };
        let drop = holds::overlay_drop(j, ids);
        *slot = if given(j) {
            Source::Constant(fixed_height(j, *at)?)
        } else {
            match ring_of_junction(junctions, j) {
                Some(plane) => Source::Constant(ring_height(plane, *at)? - drop),
                None => Source::Held {
                    junction: hold.junction,
                    lever: j
                        .tilt_axis
                        .map_or(0.0, |u| u.0 * (at.0 - j.at.0) + u.1 * (at.1 - j.at.1)),
                    drop,
                },
            }
        };
    }
    Ok(())
}

/// The ground target of each variable of a chain; a deck is held to the ground at its abutments, not to the
/// valley floor under it. A joint over a smoothed lot is held to the lot's surface there (`target`, with the
/// surface's `lambda`) instead of the original ground. A joint whose roads are all of one bridge line's
/// stretches is held to the line instead (see [`BridgeLine`]), and so are the ends of a deck on one of them: a
/// road held to a line does not follow the gap it crosses.
fn ground_targets(
    chain: &Chain,
    net: &PlacedNetwork,
    hm: &Heightmap,
    lots: &[LotSurface],
    lines: &[BridgeLine],
) -> Result<Vec<f64>, ProfileError> {
    let ground_at = |p: (f64, f64)| f64::from(hm.sample(p.0, p.1).height);
    // a bridge line holds a place instead of the ground there, and comes before the lots
    let on_line = |roads: &[usize], at: (f64, f64)| line_height(lines, net, roads, at);
    let target_at = |var: usize, at: (f64, f64)| {
        if let Some(height) = on_line(&touching_roads(chain, var), at) {
            return height;
        }
        let ground = ground_at(at);
        lots.iter()
            .find(|surface| surface.contains(at))
            .map_or(ground, |surface| {
                let target = surface.target(at, ground);
                if target.is_finite() { target } else { ground }
            })
    };
    chain
        .at
        .iter()
        .enumerate()
        .zip(&chain.deck)
        .map(|((var, at), deck)| {
            let target = match deck {
                Some((from, to)) => {
                    // a deck's ends are the bridge's, not the roads' beside it: the line of its own road holds them
                    let end = |p: (f64, f64)| {
                        deck_road(chain, var)
                            .and_then(|road| on_line(std::slice::from_ref(&road), p))
                            .unwrap_or_else(|| ground_at(p))
                    };
                    f64::midpoint(end(*from), end(*to))
                }
                None => target_at(var, *at),
            };
            if target.is_finite() {
                Ok(target)
            } else {
                Err(invalid(format!(
                    "no ground data under the road at ({:.1}, {:.1})",
                    at.0, at.1
                )))
            }
        })
        .collect()
}

/// The roads of the segments of `chain` that touch the variable `var`: the segment that ends at each of the
/// variable's joints and the one that leaves it.
fn touching_roads(chain: &Chain, var: usize) -> Vec<usize> {
    let mut roads = Vec::new();
    for (joint, (_, _, of)) in chain.joints.iter().enumerate() {
        if *of != var {
            continue;
        }
        roads.extend(joint.checked_sub(1).and_then(|k| chain.legs.get(k)));
        roads.extend(chain.legs.get(joint));
    }
    roads
}

/// The road of the deck of the variable `var` of `chain`: the segment that leaves the deck's first joint (the
/// deck's own piece, not the approach that ends on it).
fn deck_road(chain: &Chain, var: usize) -> Option<usize> {
    let first = chain.joints.iter().position(|(_, _, of)| *of == var)?;
    chain.legs.get(first).copied()
}

/// The height of the first of the bridge lines `lines` that holds every one of the `roads` and has a height at
/// `at`; `None` if no line does (no roads, a road of another stretch, or no height there).
fn line_height(
    lines: &[BridgeLine],
    net: &PlacedNetwork,
    roads: &[usize],
    at: (f64, f64),
) -> Option<f64> {
    let stretches: Vec<&str> = roads
        .iter()
        .filter_map(|road| net.roads.get(*road))
        .map(|road| road.slot.stretch.as_str())
        .collect();
    if stretches.is_empty() {
        return None;
    }
    lines.iter().find_map(|line| {
        let holds = stretches.iter().all(|id| line.stretches.contains(*id));
        holds.then(|| line.height_at(at)).flatten()
    })
}

/// Sets the source of every variable that meets a road (`joins`) or the end of a deck (`on_decks`).
fn meeting_sources(
    sources: &mut [Source],
    joins: &[(usize, super::Meeting)],
    on_decks: &[(usize, usize, usize)],
    drafts: &[Draft],
) {
    // a meeting found later for the same variable wins, as it does today
    for (var, meet) in joins {
        let owner = drafts.get(meet.owner);
        let variable = |joint: usize| owner.and_then(|o| o.chain.joints.get(joint)).map(|j| j.2);
        if let (Some(slot), Some(from), Some(to)) = (
            sources.get_mut(*var),
            variable(meet.segment),
            variable(meet.segment + 1),
        ) {
            *slot = Source::Meets {
                owner: meet.owner,
                from,
                to,
                t: meet.t,
            };
        }
    }
    for &(var, owner, owner_var) in on_decks {
        if let Some(slot) = sources.get_mut(var) {
            *slot = Source::Meets {
                owner,
                from: owner_var,
                to: owner_var,
                t: 0.0,
            };
        }
    }
}

/// How near a chain end must lie to the end of another chain's deck to meet it, in metres.
const DECK_MEET_M: f64 = 1.0;

/// The ends of `chain` that lie at the end of the deck of an earlier chain (of `drafts`) and are not held by the
/// stronger rules of a junction (a junction piece, or the end rule, which holds the end itself): the variable of
/// the end, the earlier chain and its deck's variable. The end takes the deck's height, which the junction
/// rules that reach further in (`Inward`, `Arm`, `Patch`) do not give it: the deck is level and cannot follow
/// a junction plane, so the road beyond it has to.
fn deck_meetings(
    chain: &Chain,
    drafts: &[Draft],
    holds: &[Option<holds::Hold>],
) -> Vec<(usize, usize, usize)> {
    let count = chain.at.len();
    let mut found = Vec::new();
    for (side, end) in [0, count.saturating_sub(1)].into_iter().enumerate() {
        let strong = holds
            .get(end)
            .copied()
            .flatten()
            .is_some_and(|h| matches!(h.rule, holds::HoldRule::End | holds::HoldRule::Piece));
        let Some(joint) = (if side == 0 {
            chain.joints.first()
        } else {
            chain.joints.last()
        }) else {
            continue;
        };
        if strong || found.iter().any(|f: &(usize, usize, usize)| f.0 == end) {
            continue;
        }
        let near = |p: (f64, f64)| (p.0 - joint.0).hypot(p.1 - joint.1) < DECK_MEET_M;
        let on_deck = drafts.iter().enumerate().find_map(|(owner, d)| {
            d.chain.deck.iter().enumerate().find_map(|(v, ends)| {
                let (a, b) = (*ends)?;
                (near(a) || near(b)).then_some((end, owner, v))
            })
        });
        found.extend(on_deck);
    }
    found
}

/// The grade aim and the grade ceiling of each segment of a chain of `family`: a railway's is one limit everywhere (the
/// project's, not a meeting grade or a tight bend's), a road's is its family's lowered at meetings and in bends.
fn chain_limits(
    net: &PlacedNetwork,
    ends: &ChainEnds,
    chain: &Chain,
    roads: &[usize],
    family: Family,
    held: &[Option<f64>],
) -> (Vec<f64>, Vec<f64>) {
    if family.is_rail() {
        let all = vec![net.rail_max_grade.unwrap_or(RAIL_MAX_GRADE); chain.spacing.len()];
        return (all.clone(), all);
    }
    let per_family = |base: f64| {
        limits_per_segment(
            chain,
            &chain.legs,
            net,
            &segment_grades(net, ends, chain, roads, base, held),
            base,
        )
    };
    (
        per_family(grade_aim(family)),
        per_family(grade_ceiling(family)),
    )
}

/// Pass one: the chains, which junction holds which variable, the meetings, the targets and the limits.
///
/// The rail chains come after the road chains (see [`PlacedNetwork::chains`]). A rail chain has no junctions (a
/// railway is none of the road network's junctions, rings or lots) and meets only other rail chains; its limits are
/// those of a railway: the grade [`PlacedNetwork::rail_max_grade`] (or [`RAIL_MAX_GRADE`]) everywhere, with no meeting
/// grade, and [`RAIL_GRADE_CHANGE`] at every joint (see [`bend_limit_of`]).
#[expect(
    clippy::too_many_lines,
    reason = "pass one is one list of steps in the order they run, as it was before the rails"
)]
fn drafts(
    net: &PlacedNetwork,
    hm: &Heightmap,
    junctions: &Junctions,
) -> Result<Vec<Draft>, ProfileError> {
    let cell = f64::from(hm.cell_m);
    let ends = ChainEnds::new(net);
    let mut strips: Vec<RoadStrip> = Vec::new();
    let mut bounds: Vec<[f64; 4]> = Vec::new();
    let mut drafts: Vec<Draft> = Vec::new();
    let no_junctions = Junctions::default();
    let ground_at = |p: (f64, f64)| f64::from(hm.sample(p.0, p.1).height);
    // the first rail chain's index among the strips and drafts: rails see only rails
    let mut first_rail: Option<usize> = None;
    for roads in &net.chains {
        let Some((first, road)) = roads.first().and_then(|i| Some((*i, net.roads.get(*i)?))) else {
            continue;
        };
        let family = road.family;
        let rail = family.is_rail();
        let junctions = if rail { &no_junctions } else { junctions };
        let Some(chain) = chain_of(net, roads, cell, junctions, Some(&ground_at)) else {
            continue;
        };
        if rail && first_rail.is_none() {
            first_rail = Some(drafts.len());
        }
        let seen = if rail { first_rail.unwrap_or(0) } else { 0 };
        let count = chain.at.len();
        let mut holds =
            holds::junction_heights(net, &chain, road.width / 2.0, cell, junctions, true);
        // a junction the strip crosses where no variable lies in its patch is held by a row, not a variable
        let crossings = if ring_of(net, roads, junctions).is_some() {
            Vec::new()
        } else {
            holds::crossings(&chain, junctions, &holds::stretch_ids(net, roads), &holds)
        };
        // an end that lies at the end of another chain's deck takes the deck's height (a railway has no deck yet)
        let on_decks = if rail {
            Vec::new()
        } else {
            deck_meetings(&chain, &drafts, &holds)
        };
        for &(var, _, _) in &on_decks {
            if let Some(slot) = holds.get_mut(var) {
                *slot = None;
            }
        }
        let flags: Vec<Option<f64>> = holds.iter().map(|h| h.map(|h| h.height)).collect();
        let (_, mut joins) = end_joins(
            &chain,
            strips.get(seen..).unwrap_or_default(),
            bounds.get(seen..).unwrap_or_default(),
            cell,
            &flags,
        );
        for (_, meet) in &mut joins {
            meet.owner += seen;
        }
        let ring = ring_of(net, roads, junctions);
        let mut sources = vec![Source::Free; count];
        meeting_sources(&mut sources, &joins, &on_decks, &drafts);
        // a junction beats a meeting
        hold_sources(
            &mut sources,
            &holds,
            junctions,
            &holds::stretch_ids(net, roads),
        )?;
        if let Some(plane) = ring {
            for (slot, at) in sources.iter_mut().zip(&chain.at) {
                *slot = Source::Constant(ring_height(plane, *at)?);
            }
        }
        let holders: Vec<Option<usize>> = holds.iter().map(|h| h.map(|h| h.junction)).collect();
        // the limits: a ring is held everywhere (as today), so no meeting grade lowers it
        let held: Vec<Option<f64>> = if ring.is_some() {
            vec![Some(0.0); count]
        } else {
            flags
        };
        let (aim, ceiling) = chain_limits(net, &ends, &chain, roads, family, &held);
        let ground = if ring.is_some() {
            Vec::new()
        } else {
            ground_targets(&chain, net, hm, &junctions.lots, &junctions.bridge_lines)?
        };
        strips.push(strip_of(
            net,
            &chain.legs,
            joint_heights(&chain, &[]),
            &[],
            road,
        ));
        if let Some(strip) = strips.last() {
            bounds.push(meeting_bounds(strip));
        }
        let anchors = ramp_anchors(&chain, &holds, &crossings);
        drafts.push(Draft {
            roads: chain.legs.clone(),
            first,
            chain,
            ring: ring.is_some(),
            sources,
            holders,
            ground,
            aim,
            ceiling,
            radius: min_vertical_radius(family),
            rail,
            crossings,
            anchors,
        });
    }
    Ok(drafts)
}

/// Counts unknowns and adds the slack rows and costs.
struct Builder {
    problem: Problem,
    next: usize,
}

impl Builder {
    fn unknown(&mut self) -> usize {
        let k = self.next;
        self.next += 1;
        k
    }

    fn row(&mut self, terms: Vec<(usize, f64)>, lo: f64, hi: f64) {
        self.problem.rows.push(Row { terms, lo, hi });
    }

    /// `d ≤ limit + e` with `e ≥ 0`; returns `e`.
    fn band_up(&mut self, d: &Expr, limit: f64) -> usize {
        let e = self.unknown();
        self.row(d.terms_with(e, -1.0), f64::NEG_INFINITY, limit - d.constant);
        self.row(vec![(e, 1.0)], 0.0, f64::INFINITY);
        e
    }

    /// `−(limit + e) ≤ d ≤ limit + e` with `e ≥ 0`; returns `e`.
    fn band(&mut self, d: &Expr, limit: f64) -> usize {
        let e = self.unknown();
        self.row(d.terms_with(e, -1.0), f64::NEG_INFINITY, limit - d.constant);
        self.row(d.terms_with(e, 1.0), -limit - d.constant, f64::INFINITY);
        self.row(vec![(e, 1.0)], 0.0, f64::INFINITY);
        e
    }

    /// The rows (G) of a segment whose height difference is `d` over `run` metres: returns `f`.
    fn grade(&mut self, d: &Expr, run: f64, aim: f64, ceiling: f64, weight: f64) -> usize {
        let e = self.band(d, aim * run);
        let f = self.unknown();
        self.row(
            vec![(e, 1.0), (f, -1.0)],
            f64::NEG_INFINITY,
            (ceiling - aim).max(0.0) * run,
        );
        self.row(vec![(f, 1.0)], 0.0, f64::INFINITY);
        self.problem.add_square(AIM, &[(e, 1.0)], 0.0);
        self.problem.add_linear(weight, f);
        self.problem.add_square(weight, &[(f, 1.0)], 0.0);
        f
    }

    /// A row (B): the change of grade `change` within `limit`. Outside a ramp zone the excess costs as the other
    /// hard rows do (scaled to [`REFERENCE_M`]); inside one, where the limit is that of a ramp ([`bend_limit`]), it
    /// costs [`RAMP_BREAK_PER_M`] a metre of the misfit it makes over `lever`, less than a hold that is given up;
    /// the part of it over [`GRADE_BREAK_HARD`] (a second band) costs as it does outside a zone, as a hold given up.
    fn bend(&mut self, change: &Expr, limit: f64, lever: f64, ramp: bool) {
        if change.terms.is_empty() {
            return;
        }
        let b = self.band(change, limit);
        if ramp {
            self.problem.add_linear(RAMP_BREAK_PER_M * lever, b);
            self.problem
                .add_square(RAMP_BREAK_PER_M, &[(b, lever)], 0.0);
            let steep = self.band(change, limit.max(GRADE_BREAK_HARD));
            self.problem.add_linear(HARD * REFERENCE_M, steep);
            self.problem.add_square(HARD, &[(steep, REFERENCE_M)], 0.0);
        } else {
            self.problem.add_linear(HARD * REFERENCE_M, b);
            self.problem.add_square(HARD, &[(b, REFERENCE_M)], 0.0);
        }
    }
}

/// The places along a chain, as the way from its first joint in metres, that its ramp zones are measured from: a
/// junction's hold (the joint the junction holds, which lies in or within reach of its patch, and the joints added
/// at its patch), the ends of a bridge deck, and the places where a strip runs through a junction's patch without a
/// joint (`crossings`). A change of grade within [`RAMP_ZONE_M`] of one of them is in a ramp zone.
fn ramp_anchors(
    chain: &Chain,
    holds: &[Option<holds::Hold>],
    crossings: &[holds::Crossing],
) -> Vec<f64> {
    let stations = chain.stations();
    let mut anchors = Vec::new();
    for (v, span) in stations.iter().enumerate() {
        let is_deck = chain.deck.get(v).is_some_and(Option::is_some);
        if is_deck || holds.get(v).is_some_and(Option::is_some) {
            anchors.extend([span.0, span.1]);
        }
    }
    for crossing in crossings {
        if let (Some(from), Some(to)) = (stations.get(crossing.from), stations.get(crossing.to)) {
            anchors.push(from.1 + crossing.t * (to.0 - from.1));
        }
    }
    anchors
}

/// Whether the way `station` along a chain is within [`RAMP_ZONE_M`] of one of its `anchors` (see [`ramp_anchors`]).
fn in_ramp_zone(anchors: &[f64], station: f64) -> bool {
    anchors.iter().any(|a| (a - station).abs() <= RAMP_ZONE_M)
}

/// The largest change of grade at a bend whose rows (B) are over `run` metres: `run / radius` outside a ramp zone;
/// inside one (`station`, the way along the chain, within [`RAMP_ZONE_M`] of an anchor) the larger of that and
/// [`GRADE_BREAK_MAX`]. Returns the limit and whether it is a ramp's.
fn bend_limit(anchors: &[f64], station: f64, run: f64, radius: f64) -> (f64, bool) {
    let by_radius = run / radius;
    if in_ramp_zone(anchors, station) {
        (by_radius.max(GRADE_BREAK_MAX), GRADE_BREAK_MAX > by_radius)
    } else {
        (by_radius, false)
    }
}

/// The largest change of grade at a bend of a chain: that of a railway ([`RAIL_GRADE_CHANGE`] at every joint, whatever the
/// run, never a ramp's) where `rail`, else [`bend_limit`]. Returns the limit and whether it is a ramp's.
fn bend_limit_of(rail: bool, anchors: &[f64], station: f64, run: f64, radius: f64) -> (f64, bool) {
    if rail {
        (RAIL_GRADE_CHANGE, false)
    } else {
        bend_limit(anchors, station, run, radius)
    }
}

/// A bend of a chain: where the grade changes, and by how much.
struct Bend {
    /// Where.
    at: (f64, f64),
    /// The way along the chain from its first joint to it.
    station: f64,
    /// The change of grade.
    change: Expr,
    /// The run the rows (B) measure it over.
    run: f64,
    /// The length of the shorter segment next to the bend, which an excess of the change of grade is a height
    /// misfit over, in metres.
    lever: f64,
}

/// The change of grade at each bend of a chain; a deck variable has one per deck end, between the grade of its
/// approach and the level deck.
fn bends_of(chain: &Chain, grade: &dyn Fn(usize) -> Option<Expr>) -> Vec<Bend> {
    let count = chain.at.len();
    let stations = chain.stations();
    let station = |v: usize, last: bool| {
        stations
            .get(v)
            .map_or(0.0, |s| if last { s.1 } else { s.0 })
    };
    let mut out = Vec::new();
    for i in 0..count {
        let at = chain.at.get(i).copied().unwrap_or_default();
        if let Some((start, end)) = chain.deck.get(i).copied().flatten() {
            let length = deck_length(chain, i);
            if let Some(before) = i.checked_sub(1).and_then(grade) {
                let run = f64::midpoint(run_of(chain, i - 1), length);
                out.push(Bend {
                    at: start,
                    station: station(i, false),
                    change: Expr::sum(&[(&before, -1.0)]),
                    run,
                    lever: run_of(chain, i - 1),
                });
            }
            if let Some(after) = grade(i) {
                let run = f64::midpoint(run_of(chain, i), length);
                out.push(Bend {
                    at: end,
                    station: station(i, true),
                    change: after,
                    run,
                    lever: run_of(chain, i),
                });
            }
        } else if let (Some(before), Some(after)) = (i.checked_sub(1).and_then(grade), grade(i)) {
            let run = f64::midpoint(run_of(chain, i - 1), run_of(chain, i));
            out.push(Bend {
                at,
                station: station(i, false),
                change: Expr::sum(&[(&after, 1.0), (&before, -1.0)]),
                run,
                lever: run_of(chain, i - 1).min(run_of(chain, i)),
            });
        }
    }
    out
}

/// The grade of segment `i` of a chain whose variables have the heights `heights`.
fn grade_expr(chain: &Chain, heights: &[Expr], i: usize) -> Option<Expr> {
    let (from, to) = (heights.get(i)?, heights.get(i + 1)?);
    let run = run_of(chain, i);
    Some(Expr::sum(&[(to, 1.0 / run), (from, -1.0 / run)]))
}

/// The height unknown of every junction that holds a variable (not on a ring), then the tilt unknown of each
/// of them that has a through road.
fn junction_unknowns(
    builder: &mut Builder,
    drafts: &[Draft],
    junctions: &Junctions,
) -> Result<Vec<Option<JunctionUnknowns>>, ProfileError> {
    let holding: BTreeSet<usize> = drafts
        .iter()
        .flat_map(|d| &d.sources)
        .filter_map(|s| match s {
            Source::Held { junction, .. } => Some(*junction),
            _ => None,
        })
        .chain(
            drafts
                .iter()
                .flat_map(|d| &d.crossings)
                .map(|c| c.junction)
                .filter(|j| {
                    junctions
                        .points
                        .get(*j)
                        .is_some_and(|p| ring_of_junction(junctions, p).is_none() && !given(p))
                }),
        )
        .collect();
    let mut unknowns: Vec<Option<JunctionUnknowns>> = vec![None; junctions.points.len()];
    for &j in &holding {
        let Some(point) = junctions.points.get(j) else {
            continue;
        };
        if !point.ground.is_finite() {
            return Err(invalid(format!(
                "the junction at ({:.1}, {:.1}) has no ground height",
                point.at.0, point.at.1
            )));
        }
        let height = builder.unknown();
        if let Some(slot) = unknowns.get_mut(j) {
            *slot = Some(JunctionUnknowns {
                height,
                tilt: None,
                ground_tilt: 0.0,
            });
        }
    }
    for (j, slot) in unknowns.iter_mut().enumerate() {
        let (Some(unknown), Some(point)) = (slot.as_mut(), junctions.points.get(j)) else {
            continue;
        };
        let Some(axis) = point.tilt_axis else {
            continue;
        };
        let ground_tilt = point.gradient.0 * axis.0 + point.gradient.1 * axis.1;
        if !ground_tilt.is_finite() || !point.tilt_cap.is_finite() || point.tilt_cap < 0.0 {
            return Err(invalid(format!(
                "the junction at ({:.1}, {:.1}) has a tilt of {ground_tilt} and a cap of {}",
                point.at.0, point.at.1, point.tilt_cap
            )));
        }
        unknown.tilt = Some(builder.unknown());
        unknown.ground_tilt = ground_tilt;
    }
    Ok(unknowns)
}

/// The height of the plane of junction `junction` at a place whose tilt lever is `lever`, less `drop`.
fn plane_expr(
    junction: usize,
    lever: f64,
    drop: f64,
    unknowns: &[Option<JunctionUnknowns>],
    junctions: &Junctions,
) -> Result<Expr, ProfileError> {
    let (Some(point), Some(u)) = (
        junctions.points.get(junction),
        unknowns.get(junction).copied().flatten(),
    ) else {
        return Err(invalid(format!("junction {junction} has no unknown")));
    };
    let mut expr = Expr::unknown(u.height, point.ground - drop);
    if let Some(s) = u.tilt {
        expr.terms.push((s, lever));
        expr.constant += lever * u.ground_tilt;
    }
    Ok(expr)
}

/// The row that holds a strip to the plane of a junction it crosses (see [`holds::Crossing`]): the strip's
/// height at the crossing, between the variables `from` and `to`, equals the plane's, within a slack that costs
/// `HARD`, as a bend over its limit does. The hold is given up where keeping it costs more than the break: a
/// height `h` at the crossing moves `to` by `h / t` (a crossing near `from` has a long lever), and next to a level
/// deck that is a change of grade at the deck's end that the bend rows (B: the vertical radius over the run) price
/// at more than `h`, though the grade itself stays under its ceiling (74208396: 16 to 20 % against 27 %, a bend of
/// 0.16 to 0.20 against a limit of 0.046). The break that remains is reported by `bridge_end_step`
/// (`validate::bridge_end_steps` compares the strip with the plane from the solved heights), not by `road_grade`.
///
/// This row is for the runs where no joint can be added at the patch (one lies within
/// [`crate::limits::RAMP_JOINT_MIN_M`] of where it would go, see `holds::ramp_joints`); with a joint there the
/// junction holds that variable and a ramp closes the difference.
fn add_crossing(
    builder: &mut Builder,
    heights: &[Expr],
    crossing: &holds::Crossing,
    ids: &BTreeSet<String>,
    unknowns: &[Option<JunctionUnknowns>],
    junctions: &Junctions,
) -> Result<(), ProfileError> {
    let (Some(point), Some(from), Some(to)) = (
        junctions.points.get(crossing.junction),
        heights.get(crossing.from),
        heights.get(crossing.to),
    ) else {
        return Ok(());
    };
    let drop = holds::overlay_drop(point, ids);
    let plane = if given(point) {
        Expr::constant(fixed_height(point, crossing.at)?)
    } else if let Some(ring) = ring_of_junction(junctions, point) {
        Expr::constant(ring_height(ring, crossing.at)? - drop)
    } else {
        let lever = point.tilt_axis.map_or(0.0, |u| {
            u.0 * (crossing.at.0 - point.at.0) + u.1 * (crossing.at.1 - point.at.1)
        });
        plane_expr(crossing.junction, lever, drop, unknowns, junctions)?
    };
    let d = Expr::sum(&[(from, 1.0 - crossing.t), (to, crossing.t), (&plane, -1.0)]);
    if !d.terms.is_empty() {
        let e = builder.band(&d, 0.0);
        builder.problem.add_linear(HARD, e);
        builder.problem.add_square(HARD, &[(e, 1.0)], 0.0);
    }
    Ok(())
}

/// The height of every variable, chain by chain: the owner of a meeting comes before the chain that meets it.
fn height_exprs(
    drafts: &[Draft],
    free: &[Vec<Option<usize>>],
    unknowns: &[Option<JunctionUnknowns>],
    junctions: &Junctions,
) -> Result<Vec<Vec<Expr>>, ProfileError> {
    let mut heights: Vec<Vec<Expr>> = Vec::with_capacity(drafts.len());
    for (draft, free) in drafts.iter().zip(free) {
        let mut chain_heights = Vec::with_capacity(draft.sources.len());
        for (v, source) in draft.sources.iter().enumerate() {
            let expr = match *source {
                Source::Constant(height) => Expr::constant(height),
                Source::Free => match (free.get(v).copied().flatten(), draft.ground.get(v)) {
                    (Some(k), Some(ground)) => Expr::unknown(k, *ground),
                    _ => return Err(invalid(format!("variable {v} has no unknown"))),
                },
                Source::Held {
                    junction,
                    lever,
                    drop,
                } => plane_expr(junction, lever, drop, unknowns, junctions)?,
                Source::Meets { owner, from, to, t } => {
                    let owner = heights.get(owner);
                    let (Some(a), Some(b)) = (
                        owner.and_then(|o: &Vec<Expr>| o.get(from)),
                        owner.and_then(|o: &Vec<Expr>| o.get(to)),
                    ) else {
                        return Err(invalid(format!("a meeting of variable {v} has no road")));
                    };
                    Expr::sum(&[(a, 1.0 - t), (b, t)])
                }
            };
            chain_heights.push(expr);
        }
        heights.push(chain_heights);
    }
    Ok(heights)
}

/// Builds the problem of the heights of `net` (see the module documentation).
pub(crate) fn build(
    net: &PlacedNetwork,
    hm: &Heightmap,
    junctions: &Junctions,
    apart: &[Apart],
) -> Result<Model, ProfileError> {
    let drafts = drafts(net, hm, junctions)?;
    let mut builder = Builder {
        problem: Problem::new(0),
        next: 0,
    };
    // the free heights, then the junction heights, then the junction tilts
    let mut free: Vec<Vec<Option<usize>>> = Vec::with_capacity(drafts.len());
    for draft in &drafts {
        free.push(
            draft
                .sources
                .iter()
                .map(|s| matches!(s, Source::Free).then(|| builder.unknown()))
                .collect(),
        );
    }
    let unknowns = junction_unknowns(&mut builder, &drafts, junctions)?;
    let heights = height_exprs(&drafts, &free, &unknowns, junctions)?;
    // the rows (N) tie roads that share terrain cells: rails are not tied to anything but the ground (the interaction of
    // rails and roads is its own rules, spec 5.3), and the rail chains come after the road chains
    let roads_only = drafts.iter().take_while(|d| !d.rail).count();
    let pairs = nearby::add(
        &mut builder,
        net,
        hm,
        drafts.get(..roads_only).unwrap_or_default(),
        heights.get(..roads_only).unwrap_or_default(),
        junctions,
        apart,
    );
    // the cost and the rows of each chain
    let mut chains = Vec::with_capacity(drafts.len());
    for (draft, chain_heights) in drafts.into_iter().zip(heights) {
        let mut over_ceiling = vec![None; draft.chain.spacing.len()];
        if !draft.ring {
            add_chain(&mut builder, &draft, &chain_heights, &mut over_ceiling);
        }
        let ids = if draft.crossings.is_empty() {
            BTreeSet::new()
        } else {
            holds::stretch_ids(net, &draft.roads)
        };
        for crossing in &draft.crossings {
            add_crossing(
                &mut builder,
                &chain_heights,
                crossing,
                &ids,
                &unknowns,
                junctions,
            )?;
        }
        chains.push(ModelChain {
            roads: draft.roads,
            first: draft.first,
            chain: draft.chain,
            heights: chain_heights,
            holders: draft.holders,
            ceiling: draft.ceiling,
            radius: draft.radius,
            rail: draft.rail,
            over_ceiling,
            anchors: draft.anchors,
        });
    }
    // the junctions: their height and tilt near the ground's, the tilt within its cap (T)
    for (j, u) in unknowns.iter().enumerate() {
        let (Some(u), Some(point)) = (u, junctions.points.get(j)) else {
            continue;
        };
        builder
            .problem
            .add_square(JUNCTION_GROUND, &[(u.height, 1.0)], 0.0);
        if let Some(s) = u.tilt {
            builder
                .problem
                .add_square(JUNCTION_TILT, &[(s, TILT_LEVER_M)], 0.0);
            builder.row(
                vec![(s, 1.0)],
                -point.tilt_cap - u.ground_tilt,
                point.tilt_cap - u.ground_tilt,
            );
        }
    }
    builder.problem.unknowns = builder.next;
    Ok(Model {
        chains,
        junctions: unknowns,
        problem: builder.problem,
        pairs,
        banks: Vec::new(),
        dropped_water: Vec::new(),
    })
}

impl Model {
    /// The grade ceiling of every segment the rows (G) hold, chain by chain.
    pub(crate) fn ceilings(&self) -> Vec<ChainCeilings> {
        self.chains
            .iter()
            .map(|mc| ChainCeilings {
                roads: mc.roads.clone(),
                segments: mc
                    .over_ceiling
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.is_some())
                    .filter_map(|(i, _)| {
                        let joints = &mc.chain.joints;
                        Some(SegmentCeiling {
                            from: joints.iter().rposition(|j| j.2 == i)?,
                            to: joints.iter().position(|j| j.2 == i + 1)?,
                            run: run_of(&mc.chain, i),
                            ceiling: *mc.ceiling.get(i)?,
                        })
                    })
                    .collect(),
            })
            .collect()
    }
}

/// The cost and the rows (G) and (B) of one chain that is not a ring.
fn add_chain(
    builder: &mut Builder,
    draft: &Draft,
    heights: &[Expr],
    over_ceiling: &mut [Option<usize>],
) {
    let chain = &draft.chain;
    // the ground
    for (h, ground) in heights.iter().zip(&draft.ground) {
        if !h.terms.is_empty() {
            builder
                .problem
                .add_square(1.0, &h.terms, h.constant - ground);
        }
    }
    // the smoothness: the change of grade per metre at every bend, scaled to REFERENCE_M. A bend is an interior
    // variable, or a deck end (between the grade of its approach and the level deck, with the run of the rows (B)):
    // one stencil across a deck would reward equal grades on both sides, the jump off one end the rows forbid
    let grade = |i: usize| grade_expr(chain, heights, i);
    let bends = bends_of(chain, &grade);
    for bend in &bends {
        let (change, run) = (&bend.change, bend.run);
        let kappa = Expr::sum(&[(change, REFERENCE_M * REFERENCE_M / run)]);
        if !kappa.terms.is_empty() {
            builder
                .problem
                .add_square(SMOOTHNESS, &kappa.terms, kappa.constant);
        }
    }
    // (G)
    let stations = chain.stations();
    for (i, slot) in over_ceiling.iter_mut().enumerate() {
        let (Some(from), Some(to)) = (heights.get(i), heights.get(i + 1)) else {
            continue;
        };
        let d = Expr::sum(&[(to, 1.0), (from, -1.0)]);
        if d.terms.is_empty() {
            continue;
        }
        let aim = draft.aim.get(i).copied().unwrap_or(0.0);
        let ceiling = draft.ceiling.get(i).copied().unwrap_or(aim);
        // a segment within a ramp zone (any of it within RAMP_ZONE_M of an anchor) holds its ceiling firmer
        let ramp = stations
            .get(i)
            .zip(stations.get(i + 1))
            .is_some_and(|(a, b)| {
                draft
                    .anchors
                    .iter()
                    .any(|x| *x >= a.1 - RAMP_ZONE_M && *x <= b.0 + RAMP_ZONE_M)
            });
        let weight = if ramp { CEILING } else { HARD };
        *slot = Some(builder.grade(&d, run_of(chain, i), aim, ceiling, weight));
    }
    // (B)
    for bend in &bends {
        let (limit, ramp) = bend_limit_of(
            draft.rail,
            &draft.anchors,
            bend.station,
            bend.run,
            draft.radius,
        );
        builder.bend(&bend.change, limit, bend.lever, ramp);
    }
}

/// The solution of the problem of `model` found by `solver`: one value per unknown. The size of the problem goes
/// into the error when the solver reports no solution.
pub(crate) fn solve_x(
    model: &Model,
    solver: &dyn Fn(&Problem) -> Result<Vec<f64>, QpError>,
) -> Result<Vec<f64>, ProfileError> {
    let x = solver(&model.problem).map_err(|e| match e {
        QpError::NotSolved { status } => ProfileError::NotSolved {
            status: format!(
                "{} unknowns, {} rows: {status}",
                model.problem.unknowns,
                model.problem.rows.len()
            ),
        },
        QpError::Invalid { what } => ProfileError::Invalid { what },
    })?;
    if x.len() != model.problem.unknowns {
        return Err(invalid(format!(
            "the solver gave {} values for {} unknowns",
            x.len(),
            model.problem.unknowns
        )));
    }
    Ok(x)
}

/// The profiles and the junctions that the solution `x` of the problem of `model` stands for.
pub(crate) fn read(
    model: &Model,
    net: &PlacedNetwork,
    junctions: &Junctions,
    side: &[f64],
    x: &[f64],
) -> Result<(Profiles, Junctions), ProfileError> {
    let mut profiles = Profiles::default();
    for mc in &model.chains {
        let heights: Vec<f64> = mc.heights.iter().map(|h| h.value(x)).collect();
        if heights.iter().any(|h| !h.is_finite()) {
            return Err(ProfileError::NotSolved {
                status: "a height is not a number".to_string(),
            });
        }
        let Some(first) = net.roads.get(mc.first) else {
            continue;
        };
        profiles.excesses.extend(excesses_of(mc, &heights));
        profiles.strips.push(strip_of(
            net,
            &mc.roads,
            joint_heights(&mc.chain, &heights),
            side,
            first,
        ));
    }
    profiles.banks = bank_excesses(model, x);
    let mut out = junctions.clone();
    for (point, u) in out.points.iter_mut().zip(&model.junctions) {
        let Some(u) = u else { continue };
        point.height = point.ground + x.get(u.height).copied().unwrap_or(0.0);
        point.gradient = match (u.tilt, point.tilt_axis) {
            (Some(s), Some(axis)) => {
                let tilt = u.ground_tilt + x.get(s).copied().unwrap_or(0.0);
                (tilt * axis.0, tilt * axis.1)
            }
            _ => (0.0, 0.0),
        };
    }
    out.unresolved = unresolved(model, x, junctions);
    Ok((profiles, out))
}

/// The links of the junctions that hold an end of a segment over its ceiling (`f > 1e-4 · run`): the link
/// between the nearest held variables before and after the segment, when they are held to two junctions.
fn unresolved(model: &Model, x: &[f64], junctions: &Junctions) -> Vec<usize> {
    let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    for mc in &model.chains {
        for (i, f) in mc.over_ceiling.iter().enumerate() {
            let Some(f) = f else { continue };
            let over = x.get(*f).copied().unwrap_or(0.0).max(0.0);
            if over <= EXCESS_TOLERANCE * run_of(&mc.chain, i) {
                continue;
            }
            let holder = |v: usize| mc.holders.get(v).copied().flatten();
            if holder(i).is_none() && holder(i + 1).is_none() {
                continue;
            }
            let before = (0..=i).rev().find_map(holder);
            let after = (i + 1..mc.holders.len()).find_map(holder);
            if let (Some(a), Some(b)) = (before, after)
                && a != b
            {
                pairs.insert((a.min(b), a.max(b)));
            }
        }
    }
    junctions
        .links
        .iter()
        .enumerate()
        .filter(|(_, link)| pairs.contains(&(link.a, link.b)))
        .map(|(i, _)| i)
        .collect()
}

/// Where a solved chain is over its limits: the grades over the ceiling of their segment and the changes of
/// grade over `run / R`, each by more than [`EXCESS_TOLERANCE`]; at a deck, per deck end.
fn excesses_of(mc: &ModelChain, heights: &[f64]) -> Vec<GradeExcess> {
    let chain = &mc.chain;
    let constants: Vec<Expr> = heights.iter().map(|h| Expr::constant(*h)).collect();
    let grade = |i: usize| grade_expr(chain, &constants, i);
    let mut excesses = Vec::new();
    for bend in bends_of(chain, &grade) {
        let (change, run) = (bend.change.constant, bend.run);
        let (limit, ramp) = bend_limit_of(mc.rail, &mc.anchors, bend.station, run, mc.radius);
        if change.abs() > limit + EXCESS_TOLERANCE {
            excesses.push(if mc.rail {
                GradeExcess {
                    at: bend.at,
                    kind: GradeExcessKind::RailGradeChange,
                    grade: change.abs(),
                    limit,
                }
            } else if ramp {
                GradeExcess {
                    at: bend.at,
                    kind: GradeExcessKind::GradeBreak,
                    grade: change.abs(),
                    limit,
                }
            } else {
                GradeExcess {
                    at: bend.at,
                    kind: GradeExcessKind::VerticalBend,
                    grade: change.abs() / run,
                    limit: 1.0 / mc.radius,
                }
            });
        }
    }
    for i in 0..chain.spacing.len() {
        let Some(g) = grade(i).map(|g| g.constant) else {
            continue;
        };
        let limit = mc.ceiling.get(i).copied().unwrap_or(f64::INFINITY);
        if g.abs() > limit + EXCESS_TOLERANCE {
            excesses.push(GradeExcess {
                at: chain.at.get(i).copied().unwrap_or_default(),
                kind: if mc.rail {
                    GradeExcessKind::RailGrade
                } else {
                    GradeExcessKind::Grade
                },
                grade: g,
                limit,
            });
        }
    }
    excesses
}

/// A bridge over a road whose deck thickness is known: what the rows (C) are made from.
pub(crate) struct Crossing {
    /// Where the lines of the two roads cross.
    pub at: (f64, f64),
    /// The id of the stretch of the bridge.
    pub upper: String,
    /// What is below the deck.
    pub lower: Lower,
    /// The distance from the surface of the deck to its underside.
    pub thickness: f64,
    /// The room to keep between the surface of the line below and the underside of the deck: [`super::BRIDGE_CLEARANCE_M`] over a
    /// road, [`crate::rail::RAIL_CLEARANCE_M`] for a road over a rail.
    pub wanted: f64,
}

/// What a bridge passes over.
pub(crate) enum Lower {
    /// A road or a railway: the ids of its own stretch and the stretches it continues (see
    /// [`crate::roadnet::Roads`]), since a road shorter than a piece is covered by pieces that carry their own ids.
    Road(Vec<String>),
    /// Water, at this fixed height.
    Water(f64),
}

/// A level crossing of a road and a rail: the two lines at one height at `at`.
pub(crate) struct Tie {
    /// Where the lines cross.
    pub at: (f64, f64),
    /// The ids of the stretches of the road (see [`Crossing::lower`]).
    pub road: Vec<String>,
    /// The ids of the stretches of the rail.
    pub rail: Vec<String>,
    /// How far above the rail the road is held, in metres.
    pub rise: f64,
}

/// A place on a chain: `t` of the way from its variable `from` to its variable `to`.
struct Place {
    chain: usize,
    from: usize,
    to: usize,
    t: f64,
}

/// The place of a road on any of the stretches `ids` nearest `at`: what `surface_near` finds on the strips (both go
/// through [`nearest_segment`]), so that the rows are made for what the clearance is measured on.
fn place_near(model: &Model, net: &PlacedNetwork, at: (f64, f64), ids: &[String]) -> Option<Place> {
    let segments = model.chains.iter().enumerate().flat_map(|(ci, mc)| {
        let half = net.roads.get(mc.first).map_or(0.0, |r| r.width / 2.0);
        mc.roads.iter().enumerate().filter_map(move |(k, road)| {
            let road = net.roads.get(*road)?;
            if !ids.iter().any(|id| road_on_stretch(road, id)) {
                return None;
            }
            let (from, to) = (mc.chain.joints.get(k)?, mc.chain.joints.get(k + 1)?);
            Some(((ci, from.2, to.2), (from.0, from.1), (to.0, to.1), half))
        })
    });
    nearest_segment(at, segments).map(|((chain, from, to), t)| Place { chain, from, to, t })
}

/// The height of the surface at `place`.
fn height_at(model: &Model, place: &Place) -> Option<Expr> {
    let heights = &model.chains.get(place.chain)?.heights;
    Some(Expr::sum(&[
        (heights.get(place.from)?, 1.0 - place.t),
        (heights.get(place.to)?, place.t),
    ]))
}

/// The weight of the slack of a level crossing's tie: a quarter of [`HARD`], so that the grade ceilings (the rail's
/// 4 %, the road's own) are given up after it: the rail's limits win and the road follows within its own.
const LEVEL_TIE: f64 = HARD / 4.0;

/// The rows (T) of every level crossing in `ties` whose road and rail are both placed: the surface of the road and of the
/// rail at the crossing differ by `d`, `−e ≤ d ≤ e` with `e ≥ 0` costing [`LEVEL_TIE`], so that the two lines are at one
/// height unless the grade limits of one of them do not let them (the ceilings weigh more).
///
/// **The rail's height is never pulled toward the road** (the maintainer's decision): a tie of a rail and a road (not of
/// two railways, a turnout's branch) holds the road to the rail's height, which is a constant, `rail_heights[k]` for
/// tie `k` (the rail solved first, without the road). With `rail_heights` `None` such a tie makes no row; it is the rail's
/// first solve.
pub(crate) fn add_level_ties(
    model: &mut Model,
    net: &PlacedNetwork,
    ties: &[Tie],
    rail_heights: Option<&[Option<f64>]>,
) {
    let mut builder = Builder {
        next: model.problem.unknowns,
        problem: std::mem::replace(&mut model.problem, Problem::new(0)),
    };
    for (k, tie) in ties.iter().enumerate() {
        let places = place_near(model, net, tie.at, &tie.road)
            .zip(place_near(model, net, tie.at, &tie.rail));
        let Some((road_place, rail_place)) = places else {
            continue;
        };
        let rail_of = |place: &Place| model.chains.get(place.chain).is_some_and(|mc| mc.rail);
        let crossing = rail_of(&rail_place) && !rail_of(&road_place);
        let Some(road) = height_at(model, &road_place) else {
            continue;
        };
        let rail = if crossing {
            let Some(height) = rail_heights.and_then(|h| h.get(k).copied().flatten()) else {
                continue;
            };
            Expr::constant(height)
        } else {
            let Some(rail) = height_at(model, &rail_place) else {
                continue;
            };
            rail
        };
        let mut d = Expr::sum(&[(&road, 1.0), (&rail, -1.0)]);
        if d.terms.is_empty() {
            continue;
        }
        // the road is held `rise` above the rail's profile (the top of the crossing block)
        d.constant -= tie.rise;
        let e = builder.band(&d, 0.0);
        builder.problem.add_linear(LEVEL_TIE, e);
        builder.problem.add_square(LEVEL_TIE, &[(e, 1.0)], 0.0);
    }
    builder.problem.unknowns = builder.next;
    model.problem = builder.problem;
}

/// Holds every height of the rail chains of `model` at its value in the solution `x` of `first`, the model of the
/// railways alone: an equality row for each, so that nothing that involves a road (a bridge's clearance, a level crossing,
/// a bank tie) can move a railway. The rail chains of the two are the same lines in the same order; if they are not, nothing
/// is held.
pub(crate) fn hold_rails(model: &mut Model, first: &Model, x: &[f64]) {
    let rails = |m: &Model| m.chains.iter().filter(|mc| mc.rail).count();
    if rails(model) != rails(first) {
        return;
    }
    for (second, alone) in model
        .chains
        .iter()
        .filter(|mc| mc.rail)
        .zip(first.chains.iter().filter(|mc| mc.rail))
    {
        if second.heights.len() != alone.heights.len() {
            continue;
        }
        for (height, then) in second.heights.iter().zip(&alone.heights) {
            if height.terms.is_empty() {
                continue;
            }
            let value = then.value(x);
            model.problem.rows.push(Row {
                terms: height.terms.clone(),
                lo: value - height.constant,
                hi: value - height.constant,
            });
        }
    }
}

/// The weight of the slack of a bank tie's row: the level ties' (see [`LEVEL_TIE`]), so that a line's own grade
/// ceilings weigh more and give way first, and the road is the one raised or lowered to the track's bench.
const BANK_TIE: f64 = LEVEL_TIE;

/// The weights of the slack of a soft tie (the band of a road beside water, plan Task 19), a metre, below and over its
/// band. Linear only, far under a grade ceiling (a metre of grade over it costs [`HARD`] and its square) and a hold: a
/// slack that grows with its square would outweigh them where a bank stands far above a road, and the road would be bent
/// for it. Not under everything: a break of grade inside a ramp zone costs only [`RAMP_BREAK_PER_M`] a metre of misfit,
/// and a few such breaks are what the ties take (`road_grade`). Measured on Berchtesgaden 2048 (road sections not
/// drivable, 246 without the tie): 229 with these, 236 with 3 under and 8 over, 244 with 10 both ways; these also leave
/// the fewest metres of road off the band.
const WATER_TIE_UNDER: f64 = 10.0;
/// As [`WATER_TIE_UNDER`], over the band: a road that hangs over the water beside it comes down to it.
const WATER_TIE_HANG: f64 = 25.0;

/// The position and height of the joints of a stretch.
type JointIndex<'a> = BTreeMap<String, Vec<((f64, f64), &'a Expr)>>;

/// The joints of the road chains by the id of the stretch they lie on (a junction piece carries the ids of both its
/// roads), built once for all ties: what a tie's end is snapped to. A rail chain has no entry, so that no tie end can
/// ever stand for a railway's height: a railway is never pulled toward a road.
fn joint_index<'a>(chains: &'a [ModelChain], net: &PlacedNetwork) -> JointIndex<'a> {
    let mut index: JointIndex<'a> = BTreeMap::new();
    for mc in chains.iter().filter(|mc| !mc.rail) {
        for (j, joint) in mc.chain.joints.iter().enumerate() {
            let Some(height) = mc.heights.get(joint.2) else {
                continue;
            };
            let legs = [j.checked_sub(1), Some(j)]
                .into_iter()
                .flatten()
                .filter_map(|leg| mc.chain.legs.get(leg))
                .filter_map(|road| net.roads.get(*road));
            for road in legs {
                for id in road.slot.stretch.split('|') {
                    let list = index.entry(id.to_owned()).or_default();
                    // the joint between two legs of one stretch is listed once
                    if !list
                        .last()
                        .is_some_and(|(_, last)| std::ptr::eq(*last, height))
                    {
                        list.push(((joint.0, joint.1), height));
                    }
                }
            }
        }
    }
    index
}

/// The rows (T2) of every bank tie whose road end is a placed road: the heights of the two ends differ by `d`,
/// `−below ≤ d ≤ above`, each side with a slack that costs [`BANK_TIE`].
///
/// **A railway's height is never pulled toward a road** (the maintainer's decision): the ties are road-sided
/// ([`crate::corridor::road_sided`]), the road's height against a constant, and the first end of a tie snaps to a joint
/// of a road chain only (see [`joint_index`]), never to a rail's. A tie whose end has no joint of its stretch within
/// [`crate::corridor::TIE_SNAP_M`] is dropped, but for the soft ties and the fords' (they hold the road at its own place); the grid solve takes no soft tie, snaps the others as before and does not read the road between joints.
#[expect(
    clippy::too_many_lines,
    reason = "one pass per tie: the snap of each end, the water's own place, and the dropped ones"
)]
pub(crate) fn add_bank_ties(model: &mut Model, net: &PlacedNetwork, banks: &[BankTie]) {
    // the height of a road end at its own place on the road, between the two joints that bracket it
    let at_place = |id: &str, at: (f64, f64)| {
        place_near(model, net, at, &[id.to_owned()]).and_then(|place| height_at(model, &place))
    };
    let own: Vec<Option<Expr>> = banks
        .iter()
        .map(|tie| match tie.b {
            TieEnd::Fixed(_) => at_place(&tie.a, tie.at_a),
            TieEnd::Member(_) => None,
        })
        .collect();
    let Model {
        chains,
        problem,
        banks: placed,
        dropped_water: unresolved,
        ..
    } = model;
    let mut builder = Builder {
        next: problem.unknowns,
        problem: std::mem::replace(problem, Problem::new(0)),
    };
    let index = joint_index(chains, net);
    let near_at = |id: &str, at: (f64, f64)| {
        let candidates = index.get(id).into_iter().flatten().copied();
        crate::corridor::snap_to(at, candidates)
    };
    let near = |id: &str, at: (f64, f64)| near_at(id, at).map(|(_, height)| height);
    // the ties of a road to a track's constant height by the joint they snap to: where two or more of them stand within what a
    // railway under its own grade limit rises between two ties that snap to one joint, they are one bench of one track and
    // contradict only for want of a place: each is held at its own place on the road, between two joints (two ties that
    // snapped to one joint asked it for two heights, a road 0.1 to 0.3 m off the track's, B3b T2). A tie alone at its joint, or in
    // a group that asks more of one joint than a track's grade can, is a data conflict (a bridge's approach): it stays on
    // its joint as before, and the road is not pulled harder where the rows cannot meet it (a pull spread along the road
    // there broke the road's grade and buried a bridge)
    let key = |tie: &BankTie| {
        near_at(&tie.a, tie.at_a).map(|(point, _)| {
            (
                tie.a.clone(),
                (point.0 * 1000.0).round().to_bits(),
                (point.1 * 1000.0).round().to_bits(),
            )
        })
    };
    let mut groups: BTreeMap<(String, u64, u64), Vec<f64>> = BTreeMap::new();
    for tie in banks {
        // a water tie holds its road at its own place already: it is no part of a track's bench, and its bank top, far
        // from the track's height, would take the bench from the ties beside it
        if tie.water {
            continue;
        }
        if let (Some(key), TieEnd::Fixed(height)) = (key(tie), &tie.b) {
            groups.entry(key).or_default().push(*height);
        }
    }
    let one_bench = |tie: &BankTie| {
        key(tie)
            .and_then(|key| groups.get(&key))
            .is_some_and(|heights| {
                let (low, high) = heights
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), h| {
                        (low.min(*h), high.max(*h))
                    });
                heights.len() >= 2 && high - low <= SNAPPED_TIES_SPREAD_M
            })
    };
    for (tie, own_a) in banks.iter().zip(own) {
        // the ties that read the road at its own place need no joint near: a ford's (no room above or below) and the soft
        // band of a road beside water, which holds a road over its whole run, not only near its joints
        let at_own_place = tie.soft || (tie.water && tie.above_m <= 0.0 && tie.below_m <= 0.0);
        let Some(a) = near(&tie.a, tie.at_a).or_else(|| own_a.as_ref().filter(|_| at_own_place))
        else {
            // a water tie that snaps to no joint still says something: the road at its own place may lie under the bank
            // top, and then it stands in the water there (water plan Task 5, ruling I2)
            if tie.water
                && let (TieEnd::Fixed(bank_top), Some(own_a)) = (&tie.b, own_a.as_ref())
            {
                unresolved.push(PlacedWater {
                    at: tie.at_a,
                    a: tie.a.clone(),
                    height: own_a.clone(),
                    bank_top: *bank_top,
                    soft: tie.soft,
                });
            }
            continue;
        };
        // a water tie holds the road at its own place, between the joints that bracket it, not at the joint it snaps to
        let a = if tie.water {
            own_a.as_ref().unwrap_or(a)
        } else {
            own_a.as_ref().filter(|_| one_bench(tie)).unwrap_or(a)
        };
        let (b, name) = match &tie.b {
            TieEnd::Member(id) => match near(id, tie.at_b) {
                Some(height) => (height.clone(), id.clone()),
                None => continue,
            },
            TieEnd::Fixed(height) => (Expr::constant(*height), String::new()),
        };
        let d = Expr::sum(&[(a, 1.0), (&b, -1.0)]);
        // a joint that is held keeps its height: a tie it already keeps makes no row, and one it does not is a slack the
        // rows below cannot avoid, which is the finding
        if d.terms.is_empty() && d.constant <= tie.above_m && d.constant >= -tie.below_m {
            continue;
        }
        let above = builder.band_up(&d, tie.above_m);
        let below = builder.band_up(&Expr::sum(&[(&d, -1.0)]), tie.below_m);
        if tie.soft {
            builder.problem.add_linear(WATER_TIE_HANG, above);
            builder.problem.add_linear(WATER_TIE_UNDER, below);
        } else {
            builder.problem.add_linear(BANK_TIE, above);
            builder.problem.add_square(BANK_TIE, &[(above, 1.0)], 0.0);
            builder.problem.add_linear(BANK_TIE, below);
            builder.problem.add_square(BANK_TIE, &[(below, 1.0)], 0.0);
        }
        placed.push(PlacedTie {
            at: tie.at_a,
            a: tie.a.clone(),
            b: name,
            at_b: tie.at_b,
            above,
            below,
            water: tie.water,
            soft: tie.soft,
        });
    }
    builder.problem.unknowns = builder.next;
    *problem = builder.problem;
}

/// The most two bank ties that snap to one joint may differ in the track height they hold the road to for the road to be read
/// at their own places, in metres: what a railway under its grade limit ([`crate::rail::RAIL_MAX_GRADE`]) rises between two
/// ties that are at most two snap radii apart ([`crate::corridor::TIE_SNAP_M`]).
const SNAPPED_TIES_SPREAD_M: f64 = crate::rail::RAIL_MAX_GRADE * 2.0 * crate::corridor::TIE_SNAP_M;

/// The bank ties of `model` that the solution `x` gave up: the larger of the two slacks of each, signed by the side it
/// was used on. Only what is over [`LEVEL_STEP_TOLERANCE_M`] is a finding; below that it is the solver's tolerance.
fn bank_excesses(model: &Model, x: &[f64]) -> Vec<BankExcess> {
    let mut found: Vec<BankExcess> = model
        .dropped_water
        .iter()
        .filter_map(|placed| {
            // the road's own height at the tie's place, after the solve
            let over = placed.height.value(x) - placed.bank_top;
            (over < -LEVEL_STEP_TOLERANCE_M).then(|| BankExcess {
                at: placed.at,
                a: placed.a.clone(),
                b: String::new(),
                at_b: placed.at,
                over_m: over,
                water: true,
                soft: placed.soft,
            })
        })
        .collect();
    found.extend(model.banks.iter().filter_map(|tie| {
        let above = x.get(tie.above).copied().unwrap_or(0.0).max(0.0);
        let below = x.get(tie.below).copied().unwrap_or(0.0).max(0.0);
        let over = if above >= below { above } else { -below };
        (over.abs() > LEVEL_STEP_TOLERANCE_M).then(|| BankExcess {
            at: tie.at,
            a: tie.a.clone(),
            b: tie.b.clone(),
            at_b: tie.at_b,
            over_m: over,
            water: tie.water,
            soft: tie.soft,
        })
    }));
    found
}

/// The rows (C) of every crossing in `crossings` that is placed.
///
/// The deck is held at least [`super::BRIDGE_CLEARANCE_M`] and its thickness above the surface of the road below at the
/// crossing, less a slack that costs as the other hard ones: `h_deck − h_low ≥ BRIDGE_CLEARANCE_M + thickness − q`,
/// `q ≥ 0`. Both heights are expressions in the unknowns (the surface of the road below between the two variables
/// that bracket the crossing), so the bridge's road may rise and the road below may be lowered, each within its own
/// rows and costs. Where the two heights share all their unknowns (one junction holds both), the row has only `q`.
pub(crate) fn add_clearances(model: &mut Model, net: &PlacedNetwork, crossings: &[Crossing]) {
    let mut builder = Builder {
        next: model.problem.unknowns,
        problem: std::mem::replace(&mut model.problem, Problem::new(0)),
    };
    for crossing in crossings {
        let place = |ids: &[String]| place_near(model, net, crossing.at, ids);
        let surface = |ids: &[String]| place(ids).and_then(|p| height_at(model, &p));
        let heights = surface(std::slice::from_ref(&crossing.upper)).zip(match &crossing.lower {
            Lower::Road(ids) => surface(ids),
            Lower::Water(level) => Some(Expr::constant(*level)),
        });
        let Some((deck, low)) = heights else {
            continue;
        };
        let gap = Expr::sum(&[(&deck, 1.0), (&low, -1.0)]);
        let short = builder.unknown();
        builder.row(
            gap.terms_with(short, 1.0),
            crossing.wanted + crossing.thickness - gap.constant,
            f64::INFINITY,
        );
        builder.row(vec![(short, 1.0)], 0.0, f64::INFINITY);
        builder.problem.add_linear(HARD, short);
        builder.problem.add_square(HARD, &[(short, 1.0)], 0.0);
    }
    builder.problem.unknowns = builder.next;
    model.problem = builder.problem;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_break_outside_every_ramp_zone_is_judged_by_the_radius_alone() {
        // 18.75 m of run on a 250 m radius allows 7.5 %; an 8 % break is over it, 40 m from the nearest anchor
        let (limit, ramp) = bend_limit(&[0.0, 10.0], 50.5, 18.75, 250.0);
        assert!((limit - 0.075).abs() < 1e-12 && !ramp);
        let (limit, ramp) = bend_limit(&[], 5.0, 18.75, 250.0);
        assert!((limit - 0.075).abs() < 1e-12 && !ramp);
    }

    #[test]
    fn inside_a_ramp_zone_the_limit_is_the_larger_of_the_break_limit_and_the_radius() {
        // 25 m from an anchor is inside, a little more is not
        let (limit, ramp) = bend_limit(&[100.0], 125.0, 18.75, 250.0);
        assert!((limit - GRADE_BREAK_MAX).abs() < 1e-12 && ramp);
        let (limit, ramp) = bend_limit(&[100.0], 125.1, 18.75, 250.0);
        assert!(limit < GRADE_BREAK_MAX && !ramp);
        // a radius that allows more over the run than the break limit (a track: 12.5 m on 60 m is 21 %) keeps it, and
        // is a bend over the radius, not a break
        let (limit, ramp) = bend_limit(&[100.0], 100.0, 12.5, 60.0);
        assert!((limit - 12.5 / 60.0).abs() < 1e-12 && !ramp);
    }

    #[test]
    fn the_weights_are_ordered_as_the_design_says() {
        // only the constants: the order of what gives way next to a junction or the end of a deck (one named constant
        // per weight). The behaviour is tested through the solve: a hold beats a break
        // (`a_kept_hold_beats_a_grade_break...`), the ceiling beats a hold (`a_deck_too_thick...` in `tests/profile.rs`)
        // and a break over `GRADE_BREAK_HARD` is held back (the same test)
        const {
            assert!(CEILING > HARD);
            assert!(HARD > RAMP_BREAK_PER_M);
            assert!(RAMP_BREAK_PER_M > 1.0);
            assert!(GRADE_BREAK_HARD > GRADE_BREAK_MAX);
        }
    }
}
