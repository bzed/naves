// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The solve for one group (spec 5.3): where the room is short, the group's lines are moved sideways until they have it.
//!
//! One convex quadratic program per group ([`crate::qp`]), on the samples the measurement walks the members in
//! ([`super::STEP_M`] apart, [`super::neighbours`] names them by index).
//!
//! **Unknowns:** the sideways offset of every free sample, along its own left normal, the displacement of every node that
//! may move (two numbers), and one slack for every room row. A sample is free in the part of its member that has a neighbour
//! plus [`TAPER_M`] on each side, and nowhere a [`super::Hold`] covers it; only the samples of that window and the one on
//! each side of them are unknowns, so a kilometre of line beyond it costs nothing — a row that names such a sample names one
//! that does not move. A sample that may not move is a variable bounded to zero, so that a row can name it like any other.
//!
//! **Cost:** the move cost of spec 4.4, `weight × o² + EARTH(m) × width × (g × o)²`, which is what decides who gives way: the
//! weights on the flat, and the earthwork a move takes with it where the ground slopes — heavy for a channel, whose cut it is,
//! light for a road or a rail, which follows the ground ([`Kind::earth_weight`]); [`SHIFT_COST`] on the change of the offset
//! between two neighbouring samples, so that a move is a long, even shift and not a dent; and [`SLACK_COST`] on every slack, so
//! that room is given up last (spec 5.3).
//!
//! Every cost that is the price of a metre of line is weighed by the metres the sample stands for ([`share_m`]: half the step
//! to each neighbour, and the shares of a line add up to its length), not by the row. The move cost and the slack cost of a
//! row are therefore `(weight + EARTH(m) × width × g²) × share × o²` and [`SLACK_COST`]` × share × slack²`. Without that, the
//! weight of a member in a trade would depend on how two sample grids happen to fall together: two members whose samples are
//! offset get a room row from each side of the pair, one from each sample, while two whose samples line up get one row, and a
//! member would then weigh twice as much per metre in the first case as in the second. The sums over the line are the same
//! either way.
//!
//! `g` is the slope of the ground across the line at the sample ([`ground_slope`]), read 4 m out along the normal on each side
//! and taken as the larger of the two, so that `g × o` is how far the ground rises or falls under the moved line — the depth of
//! the cut or fill the move costs (spec 4.4). Its weight is the kind's, [`Kind::earth_weight`]: a channel is dug wherever it
//! goes and pays in full, a road or a rail follows the ground and pays a little. With `ground` `None` the term is zero and a
//! group is what it was before the term existed: the weights alone decide who gives way.
//!
//! **Rows:** the **room rows** from [`super::neighbours`], `distance + n · (move(b) − move(a)) + slack ≥ room` with `n` the
//! unit vector from `a`'s sample to `b`'s, and `0 ≤ slack ≤ room` — the last bound is what keeps a member on its side, so
//! that two members never swap; the **bend rows**, the discrete curvature of the moved line against the member's tightest
//! bend wherever the line was within it before, and one such row across each node that moves for each pair of its arms (at a
//! node that stays, for two roads that the moves alone would fold there); the
//! **bounds**, `±max_move_m`; and `0 ≤ o` at every sample that does not move. With [`Params::rails_free`] the railway
//! additionally moves no more than [`Params::rail_slope_per_m`] per metre along its line, and no tighter than
//! [`Params::rail_radius_factor`] times its tightest arc.
//!
//! **Nodes** (spec 5.4) are the places where two or more of the group's arms end at one OpenStreetMap node. A node that may
//! move has one displacement `d`, two unknowns. What moves with a node moves **by `d`, exactly**: the samples of each arm
//! within [`crate::reroute::PLAN_JUNCTION_STRAIGHT_M`] of the node along the drawn line (and the sample that closes that
//! stretch), and every sample of a turning loop. They have no offset of their own; in a room row, against a member or an
//! obstacle, their move is `n · d`, and it costs `weight × share × |d|²` like any move of that much line. A translation keeps
//! every curvature, so there are no bend rows inside such a stretch, and a loop keeps its radius to the bit. From the last
//! sample that moves with the node the arm goes on with offsets of its own, joined to it by a smoothness term
//! ([`JOINT_COST`]) on the change of the offset there.
//!
//! The slide of a node along a leaning arm is taken whole by the stretch and falls off linearly over the free samples after it
//! (`Slide`): they are respaced, not overrun, so the transition from the stretch to the free part is a curve the bend rows see.
//! A room row asks no more than the samples it names can give next to a sample that does not move (`δ² / 2R` at `δ` metres
//! from it): what is left stays as slack and is reported, and no bulge is bought with it.
//!
//! In [`Solution::lines`] a stretch that moves with its node is the drawn line plus `d`. A node that slides along its arm makes
//! the arm longer or shorter: the free samples the slide carried into the stretch or past it go, and the line ends exactly at
//! the node's new position. All the arms of a node that was posed end at one point — its new position, or where it stood when
//! it moved by less than a centimetre. A node one of whose arms a [`super::Hold`] covers within that stretch, a node where
//! members of different kinds meet (a level crossing, a ford, a culvert at one node), a node with an arm that has no variable
//! at its end, and a node that a short arm joins to a node that does not move (an arm needs two samples of its own beyond what
//! moves with its node to bend between a fixed node and a moving one, or it would take a dogleg) does not move, and the ends of
//! all its arms are bounded to zero with it: the room such a node lacks is reported ([`Solution::left`]), not made here. A
//! [`crate::roadnet::NO_NODE`] end and a node only one arm ends at are no node at all, and their sample moves like any other.
//! A loop whose node does not move keeps its own offsets and its bend rows, held to [`crate::roadnet::ROUNDABOUT_KEEP_M`] and
//! its family's arc.
//!
//! A pair's room is asked **once per metre of it**: the rows are posed from the first member's samples, one for each, and the
//! second member's own samples get a row only where the first's sample cannot cover their metre — its foot on the second's
//! line is an end of that line, or the second reaches past the end of the first. Two members whose samples are offset would
//! otherwise ask the same metre twice, once from each side, and a member would then weigh twice as much per metre against a
//! grid that lines up.
//!
//! Two things are added on top of the spec's rows. A lake, a pond or a river drawn as an area is an [`super::Obstacle`]
//! that never moves (spec 4.3), so it has a room row of its own with its move fixed at zero: its room is made by the member
//! that runs beside it, and a member that is clear of it before the solve gets the row as well, so that no move of it can
//! take it into the room it does not need to give up. That row never gets worse than it was before the solve — its slack is
//! bounded by `max(0, need + ROOM_SLACK_M − distance)`, so it may give up the room a member already lacks there and not a
//! centimetre more, and `o = 0` satisfies it wherever the sample stands, so no lake can ever make a group infeasible. A lake
//! never moves and nothing is ever pushed deeper into one; a shortfall that is already there may shrink. [[`super::measure`]'s
//! even-odd test decides whether a sample is **inside** the outline; there the distance is negative — the depth of the sample
//! in the water — and the row asks for the way out, so a road that OpenStreetMap draws a riverbank over is moved out of the
//! lake instead of deeper into it, and the room it lacks in the meantime is reported. And where the room depends on the height between two members (spec
//! 4.2), a row asks for the room with the slope of the ground only where a pair would be short with it — the neighbourhood
//! itself is decided on level ground (the plan's ruling), so a row does not ask for slope room the measurement would not
//! report. Beside a reach the height difference follows the move instead: two rows of the pair's slack, one for each side
//! the other member may stand higher, carry the gradient of the ground at both places, also for a pair that is not short
//! yet, so that a move towards higher ground asks the room it will need there.
//!
//! A group whose program has no solution keeps its lines, and its shortfalls are returned in [`Solution::left`]: the room is
//! then reported, not made. [`CorridorError`] is for input that cannot be posed at all (a coordinate that is not a number, a
//! member without a line), never for a group that cannot be helped. Nothing in it depends on the order of a map — the pairs
//! come [`super::neighbours`]' own order, which is sorted, and the rows are built in the order of the members — and it runs
//! on one thread, so the same group gives the same bits (plan Task 11 solves the groups in parallel).

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;

use crate::qp::{self, Problem, Row};
use crate::railclear::{SHORT_TOLERANCE_M, densify, nearest};
use crate::smooth::{radius_at, simplify_line};
use crate::stop::{Stop, Stopped};

use super::{Ground, Kind, Member, Obstacle, Pt, Run, Side, conflicts, neighbours, room};

/// How far beyond the part of a member that has a neighbour the member is still free, in metres (spec 5.2): the move tapers
/// out over this much of the line on each side, and the rest of it is not a variable.
pub const TAPER_M: f64 = 60.0;

/// The room the solve asks for beyond the room of the model, in metres: the room rows are linearised and the moved line is
/// simplified to a few centimetres, which leaves centimetres of shortfall, and the corridor asks for none of them (plan
/// Task 16, measured as [`crate::railclear`] measures, to its own tolerance of a centimetre).
pub const ROOM_SLACK_M: f64 = 0.1;

/// The cost of a slack, per square metre (spec 5.3): room is given up last.
const SLACK_COST: f64 = 1e4;

/// The cost of the change of the offset between two samples (spec 5.3): small, so that it shapes a move without deciding
/// where it goes.
const SHIFT_COST: f64 = 1e-2;

/// How far out along its normal, in metres, the ground is read at a sample to find the slope across the line (spec 4.4): one
/// cell of the terrain grid, so that a slope narrower than a cell — which the grid cannot shape (spec 3) — is no slope here
/// either.
const GROUND_SAMPLE_M: f64 = 4.0;

/// A move below this, in metres, is no move: the member keeps its own line.
const NO_MOVE_M: f64 = 0.01;

/// The tolerance a moved line is simplified to, in metres (spec 5.3): a densified line comes back as the line it is.
const SIMPLIFY_M: f64 = 0.05;

/// How close two members may lie and still leave no direction from one to the other worth reading, in metres: nearer than
/// this the room row takes the side the moving sample's own normal gives, so that a track lying on a road is moved off it the
/// same way on every run. A centimetre, the tolerance the measurement works to.
const NO_DIRECTION_M: f64 = SHORT_TOLERANCE_M;

/// The cost of the displacement of a node, per square metre (spec 5.4): a junction takes the smallest move its arms' offsets
/// allow, which is what settles the part of its displacement that slides along an arm. Small against a member's own move
/// cost, so that it shapes the slide and does not decide where the arms go.
const NODE_COST: f64 = 1.0;

/// The cost, per square metre, of the change of the offset between the last sample that moves with a node and the free one
/// after it (spec 5.4): the arm bends smoothly where the stretch that translates with its node ends.
const JOINT_COST: f64 = 1.0;

/// How near a moved sample has to be to its node's new position to count as at it, in metres: the arm is cut there, and its
/// end is the node exactly.
const AT_NODE_M: f64 = 1e-6;

/// The longest road whose ends are bound against each other ([`Params::short_links`]), in metres.
pub const SHORT_LINK_M: f64 = 30.0;

/// The most the two ends of a short link may move against each other, as a share of its length.
pub const SHORT_LINK_SWING: f64 = 0.15;

/// How the solve is posed: spec 5.3's two passes and the retry of the second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Whether the track is a variable like the roads and the channels (the second pass) or held (the first).
    pub rails_free: bool,
    /// The most a railway's offset may change along its line, in metres per metre of it: 1 m in 25 m, 1 m in 50 m on retry.
    pub rail_slope_per_m: f64,
    /// How much of its tightest arc a moved railway may use: 1.0, or 1.5 on the retry.
    pub rail_radius_factor: f64,
    /// Whether the short links are bound: the two ends of a free road of at most [`SHORT_LINK_M`] between two nodes move
    /// at most [`SHORT_LINK_SWING`] of its length against each other, in each of the two map directions. A short link whose
    /// ends move apart swings round its own middle: no pieces fit it (a `road_gap`), and the arms at its nodes meet it at
    /// other angles than drawn (a `join_without_junction`).
    pub short_links: bool,
}

impl Params {
    /// The first pass of spec 5.3: rails held, roads and channels make the room.
    pub const FIRST: Params = Params {
        rails_free: false,
        rail_slope_per_m: 1.0 / 25.0,
        rail_radius_factor: 1.0,
        short_links: false,
    };

    /// The second pass of spec 5.3: the rail is freed as a whole, moving no more than 1 m in 25 m and no tighter than its
    /// own tightest arc.
    pub const SECOND: Params = Params {
        rails_free: true,
        rail_slope_per_m: 1.0 / 25.0,
        rail_radius_factor: 1.0,
        short_links: false,
    };

    /// The retry of the second pass: 1 m in 50 m and 1.5 times the tightest arc.
    pub const RETRY: Params = Params {
        rails_free: true,
        rail_slope_per_m: 1.0 / 50.0,
        rail_radius_factor: 1.5,
        short_links: false,
    };
}

/// What the solve made of a group (spec 5.3).
#[derive(Debug, Clone, PartialEq)]
pub struct Solution {
    /// The line of every member, in the order they were given: the member's own line where it did not move.
    pub lines: Vec<Vec<Pt>>,
    /// The new position of every node that moved (spec 5.4): the place the ends of its arms now stand at.
    pub nodes: BTreeMap<i64, Pt>,
    /// The furthest any sample of each member moved, in metres.
    pub moved_m: Vec<f64>,
    /// Where the room is still short between the moved lines (spec 5.5).
    pub left: Vec<Run>,
    /// Whether the program was solved: `false` where the solver gave up (the iteration limit, say) and the lines are the ones
    /// the members came with.
    pub solved: bool,
    /// How many unknowns the program had: 0 where nothing was posed (a group of held members).
    pub unknowns: usize,
}

/// Why a group cannot be solved at all.
#[derive(Debug, thiserror::Error)]
pub enum CorridorError {
    /// The members cannot be posed as a problem: a coordinate that is not a number, a member without a line. Never a group
    /// that cannot be helped — that one keeps its lines and reports what it lacks.
    #[error("the corridor solve failed for the group at ({0:.0}, {1:.0}): {2}")]
    Solve(f64, f64, String),
    /// The solve was not wanted any more.
    #[error(transparent)]
    Stopped(#[from] Stopped),
}

/// The lines of `members` moved so that they have the room they need to each other and to the `obstacles`, with the two
/// passes of spec 5.3 as `params` asks them.
///
/// The members are one group (plan Task 11 builds the groups and solves them in parallel): a member is free in the part of it
/// that has a neighbour plus [`TAPER_M`], and held everywhere a [`super::Hold`] covers it.
///
/// # Errors
///
/// [`CorridorError::Solve`] for input that cannot be posed: a member without a line, a coordinate that is not a number. A
/// group whose program has no solution is not an error: its lines stay what they were and its shortfalls are in
/// [`Solution::left`].
pub fn solve(
    members: &[Member],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
    params: Params,
) -> Result<Solution, CorridorError> {
    posed(members)?;
    solve_among(members, &neighbours(members), obstacles, ground, params)
}

/// [`solve`] with the [`neighbours`] of `members` given: they depend on the lines and the widths and not on what is held
/// or free, so solves that differ only in that can share them.
///
/// # Errors
///
/// As [`solve`].
pub fn solve_among(
    members: &[Member],
    pairs: &[(usize, usize, usize, usize)],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
    params: Params,
) -> Result<Solution, CorridorError> {
    solve_among_until(members, pairs, obstacles, ground, params, &Stop::NEVER)
}

/// [`solve_among`] that ends early once `stop` is asked.
///
/// # Errors
///
/// As [`solve`], and [`CorridorError::Stopped`].
pub fn solve_among_until(
    members: &[Member],
    pairs: &[(usize, usize, usize, usize)],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
    params: Params,
    stop: &Stop,
) -> Result<Solution, CorridorError> {
    stop.check()?;
    posed(members)?;
    let walks: Vec<Walked> = members.par_iter().map(Walked::of).collect();
    // what is short of an obstacle already: it is what the free window is grown from, and nothing else
    let short_of_an_obstacle = against(members, &walks, obstacles);
    let windowed = windows(members, &walks, pairs, &short_of_an_obstacle);
    let mut free: Vec<Vec<bool>> = members
        .iter()
        .zip(&walks)
        .zip(&windowed)
        .map(|((member, walk), window)| walk.free(member, *window, params))
        .collect();
    // the nodes of the group: where one may not move, the ends of all its arms are bounded to zero, so that no move takes an
    // arm off a node that stays
    let mut nodes = nodes_of(members, &walks, &free);
    settle(members, &walks, &mut free, &mut nodes);
    // what moves with a node, by the node's displacement and by nothing else: no offset of its own
    let rigid_node = rigid_of(members, &walks, &nodes);
    let unknown = unknown_of(&walks, &free, &rigid_node);
    let mut bound_of = bounds_of(members, &walks, &unknown, &free);
    pose_nodes(members, &mut nodes, &mut bound_of);
    let rigid = rigid_ids(&rigid_node, &nodes);
    let slides = slides_of(&walks, &free, &rigid_node, &nodes);
    let moves = Moves {
        walks: &walks,
        unknown: &unknown,
        rigid: &rigid,
        slides: &slides,
        members,
        free: &free,
    };
    let mut rooms = neighbour_rooms(pairs, members, &moves, ground);
    rooms.extend(obstacle_rooms(members, &free, &moves, obstacles));
    // a row whose room no move of the samples it names can make is no row: nothing would meet it, and a group whose lines
    // stand as they are must always be solvable
    rooms.retain(|room| reachable(room, &bound_of));
    let slack_at = bound_of.len();
    let mut problem = Problem::new(slack_at + rooms.len());
    node_rows(&mut problem, members, &walks, ground, &rigid_node, &nodes);
    for ((member, may), (ids, walk)) in members.iter().zip(&free).zip(unknown.iter().zip(&walks)) {
        for (k, id) in ids.iter().enumerate() {
            let Some(&id) = id.as_ref() else {
                continue;
            };
            let here = may.get(k).copied().unwrap_or(false);
            // a sample that does not move is an unknown that is zero: a row names it like any other
            let bound = bound_of.get(id).copied().unwrap_or(0.0);
            problem.rows.push(Row {
                terms: vec![(id, 1.0)],
                lo: -bound,
                hi: bound,
            });
            if here {
                // the move cost of spec 4.4 is per metre of line, so a sample pays for the length it stands for: its weight
                // and the earthwork the move takes with it
                let cost = member.weight + earth_cost(member, walk, k, ground);
                problem.add_square(cost * share_m(walk, k), &[(id, 1.0)], 0.0);
            }
        }
        // a move is a long, even shift: the offset changes little from sample to sample
        for k in 1..ids.len() {
            let both_free =
                may.get(k - 1).copied().unwrap_or(false) && may.get(k).copied().unwrap_or(false);
            if let (Some(Some(before)), Some(Some(here))) = (ids.get(k - 1), ids.get(k))
                && both_free
            {
                problem.add_square(
                    SHIFT_COST * share_m(walk, k),
                    &[(*before, 1.0), (*here, -1.0)],
                    0.0,
                );
            }
        }
    }
    joint_rows(&mut problem, &moves, &free);
    if params.short_links {
        link_rows(&mut problem, members, &walks, &nodes);
    }
    bend_rows(&mut problem, members, &moves, params);
    corner_rows(&mut problem, members, &moves, params);
    let (across, at_rest) = node_bend_rows(members, &moves, &nodes);
    problem.rows.extend(across);
    slope_rows(&mut problem, members, &walks, &unknown, params);
    for (k, room) in rooms.iter().enumerate() {
        push_room_row(&mut problem, slack_at + k, room);
    }
    // a group whose program does not solve keeps its lines and reports what it lacks: that is no input error
    let found = unfolded(&mut problem, at_rest, stop);
    stop.check()?;
    let solution = match found {
        Ok(x) => finish(
            members,
            &walks,
            &moves,
            &rigid_node,
            &free,
            &nodes,
            &x,
            obstacles,
            ground,
        ),
        Err(_) => left_as_they_are(members, obstacles, ground),
    };
    Ok(Solution {
        unknowns: problem.unknowns,
        ..solution
    })
}

/// The room each pair of neighbours needs, where one of them can make it.
fn neighbour_rooms(
    pairs: &[(usize, usize, usize, usize)],
    members: &[Member],
    moves: &Moves<'_>,
    ground: Option<&Ground<'_>>,
) -> Vec<Requirement> {
    // the sample of each member that already has the row of its metre towards each partner: a pair is covered once, whichever
    // side of it the row is posed from, and a sample's row to one partner leaves its rows to the others
    let mut covered: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
    pairs
        .iter()
        .filter_map(|&pair| neighbour_room(pair, members, moves, ground, &mut covered))
        .collect()
}

/// The cosine of the most two arms of a node may turn, 45 degrees, to be one road that runs on through it.
const RUNS_ON_COS: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// The tangent of half that turn.
const RUNS_ON_HALF_TAN: f64 = std::f64::consts::SQRT_2 - 1.0;
/// The most times a group is solved again for the roads that its moves fold at nodes that stay (see [`unfolded`]).
const UNFOLD_ROUNDS: usize = 4;

/// Solves `problem`, and again with the rows of those `at_rest` that its solution folds, until it folds none. A road that
/// runs on through a node that stays is folded there only where both its halves give way to the same side, which is rare;
/// a group without such a fold is solved once, and its solution is the one it has without these rows.
///
/// Where the program has no solution with the rows, the solution before them stands: a fold is better than no room.
fn unfolded(
    problem: &mut Problem,
    mut at_rest: Vec<AtRest>,
    stop: &Stop,
) -> Result<Vec<f64>, qp::QpError> {
    let mut x = qp::solve_parts_until(problem, stop)?;
    for _ in 0..UNFOLD_ROUNDS {
        let (folded, kept): (Vec<AtRest>, Vec<AtRest>) =
            at_rest.into_iter().partition(|arms| arms.is_folded(&x));
        if folded.is_empty() {
            break;
        }
        at_rest = kept;
        problem.rows.extend(folded.into_iter().map(|arms| arms.row));
        match qp::solve_parts_until(problem, stop) {
            Ok(again) => x = again,
            Err(_) => break,
        }
    }
    Ok(x)
}

/// The bend row of two arms that are one road at a node that stays, and when to pose it.
#[derive(Debug)]
struct AtRest {
    /// The row.
    row: Row,
    /// What the drawn line comes to in the terms of the row.
    own: f64,
    /// The bend, in the same measure, from which on the road no longer runs on through the node ([`RUNS_ON_COS`]).
    fold: f64,
}

impl AtRest {
    /// Whether the moves `x` fold the road at the node. A smaller bend over the limit is left to the fit of the pieces, as
    /// everywhere else.
    fn is_folded(&self, x: &[f64]) -> bool {
        let moved: f64 = self
            .row
            .terms
            .iter()
            .map(|&(id, factor)| factor * x.get(id).copied().unwrap_or(0.0))
            .sum();
        (self.own + moved).abs() > self.fold
    }
}

/// Gives each posed node its two unknowns after the ones in `bound_of`, and their bounds.
fn pose_nodes(members: &[Member], nodes: &mut BTreeMap<i64, Node>, bound_of: &mut Vec<f64>) {
    let mut cursor = bound_of.len();
    for node in nodes.values_mut() {
        if node.posed {
            node.moved = Some((cursor, cursor + 1));
            cursor += 2;
            let limit = node_limit(members, node);
            bound_of.extend([limit, limit]);
        }
    }
}

/// The check that the members can be posed at all: a member with a line and no coordinate that is not a number.
fn posed(members: &[Member]) -> Result<(), CorridorError> {
    // the group's own position names it in the error: the middle of the points it does have
    let mut sum = (0.0, 0.0);
    let mut count = 0_u64;
    for p in members
        .iter()
        .flat_map(|member| member.line.iter())
        .filter(|p| p.0.is_finite() && p.1.is_finite())
    {
        sum = (sum.0 + p.0, sum.1 + p.1);
        count += 1;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count of samples, exact in f64 far past any map"
    )]
    let middle = if count > 0 {
        let n = count as f64;
        (sum.0 / n, sum.1 / n)
    } else {
        (0.0, 0.0)
    };
    for member in members {
        if member.line.is_empty() {
            return Err(CorridorError::Solve(
                middle.0,
                middle.1,
                format!("member {} has no line", member.id),
            ));
        }
        if member
            .line
            .iter()
            .any(|p| !p.0.is_finite() || !p.1.is_finite())
        {
            return Err(CorridorError::Solve(
                middle.0,
                middle.1,
                format!("member {} has a coordinate that is not a number", member.id),
            ));
        }
    }
    Ok(())
}

/// A member's line as the solve samples it: the samples [`super::neighbours`] counts, with the left unit normal an offset
/// moves the sample along and the length along the line at it.
#[derive(Debug)]
struct Walked {
    /// Where each sample is, in map metres.
    at: Vec<Pt>,
    /// The left unit normal at each sample; `(0, 0)` where the line has no direction there.
    normal: Vec<Pt>,
    /// The length along the member's line at each sample, in metres: what a [`super::Hold`] is found by.
    along_m: Vec<f64>,
}

impl Walked {
    /// The samples of `member`'s line, one every [`super::STEP_M`] metres at most.
    fn of(member: &Member) -> Walked {
        let points = densify(&member.line);
        let mut at: Vec<Pt> = Vec::with_capacity(points.len());
        let mut normal: Vec<Pt> = Vec::with_capacity(points.len());
        let mut along_m: Vec<f64> = Vec::with_capacity(points.len());
        let mut along = 0.0;
        for (k, p) in points.iter().enumerate() {
            if let Some(before) = k.checked_sub(1).and_then(|j| points.get(j)) {
                along += dist(*before, *p);
            }
            at.push(*p);
            normal.push(left_normal(&points, k));
            along_m.push(along);
        }
        Walked {
            at,
            normal,
            along_m,
        }
    }

    /// Which of the samples of this line may move: those inside `window` (the part with a neighbour plus [`TAPER_M`], `None`
    /// where the member has no neighbour at all), no [`super::Hold`] over them, and a rail only where `params` frees it.
    fn free(&self, member: &Member, window: Option<(f64, f64)>, params: Params) -> Vec<bool> {
        if !member.free || (member.kind == Kind::Rail && !params.rails_free) {
            return vec![false; self.at.len()];
        }
        let Some((lo, hi)) = window else {
            return vec![false; self.at.len()];
        };
        self.along_m
            .iter()
            .map(|&along| lo <= along && along <= hi && !is_held(member, along))
            .collect()
    }

    /// Whether a [`super::Hold`] covers sample `k`.
    fn held(&self, member: &Member, k: usize) -> bool {
        self.along_m
            .get(k)
            .is_some_and(|&along| is_held(member, along))
    }
}

/// How far outside a [`super::Hold`]'s range a sample may lie and still be covered by it, in metres: the place along a line
/// is a running sum over its densified steps, and that sum can be a hair more than the length the line was measured to be,
/// so a hold that ends at the line's end (`to_m == length`) would otherwise miss the last sample and let it move. The bank
/// ties compare against the same holds, so they take the same slack ([`super::bank`]).
pub(super) const HOLD_EPS_M: f64 = 1e-6;

/// Whether a [`super::Hold`] of `member` covers the length `along` metres from its start, [`HOLD_EPS_M`] either side of its
/// range.
fn is_held(member: &Member, along: f64) -> bool {
    member
        .holds
        .iter()
        .any(|hold| hold.from_m - HOLD_EPS_M <= along && along <= hold.to_m + HOLD_EPS_M)
}

/// The direction of `points` at sample `k` as a unit vector: towards the sample after it, or towards the one before it where
/// the line ends or does not move.
fn direction_at(points: &[Pt], k: usize) -> Pt {
    let forward = points
        .get(k)
        .zip(points.get(k + 1))
        .map(|(a, b)| (b.0 - a.0, b.1 - a.1));
    let backward = k
        .checked_sub(1)
        .and_then(|j| points.get(j))
        .zip(points.get(k))
        .map(|(a, b)| (b.0 - a.0, b.1 - a.1));
    let dir = forward
        .filter(|d| d.0.hypot(d.1) > 0.0)
        .or(backward.filter(|d| d.0.hypot(d.1) > 0.0))
        .unwrap_or((0.0, 0.0));
    let length = dir.0.hypot(dir.1);
    if length > 0.0 {
        (dir.0 / length, dir.1 / length)
    } else {
        (0.0, 0.0)
    }
}

/// The left unit normal of `points` at sample `k`: that of the direction the line takes at it, and at a corner the bisector
/// of the normals of the leg in and the leg out. An offset that follows one leg's normal only slides the corner along the
/// other leg, and a corner offset further than that leg allows doubles the line back on itself.
fn left_normal(points: &[Pt], k: usize) -> Pt {
    let out = direction_at(points, k);
    let leg_in = k
        .checked_sub(1)
        .and_then(|j| points.get(j))
        .zip(points.get(k))
        .map(|(a, b)| unit_of((b.0 - a.0, b.1 - a.1)))
        .filter(|d| d.0 != 0.0 || d.1 != 0.0);
    if let Some(leg_in) = leg_in
        && (out.0 != 0.0 || out.1 != 0.0)
    {
        let sum = (leg_in.0 + out.0, leg_in.1 + out.1);
        // a hairpin turns the legs against each other: the bisector has no length, and the line keeps its way out
        if sum.0.hypot(sum.1) > MIN_BISECTOR {
            let dir = unit_of(sum);
            return (-dir.1, dir.0);
        }
    }
    (-out.1, out.0)
}

/// How long the sum of two unit directions must be for their bisector to be a direction: a turn of 170 degrees or more has
/// none worth the name.
const MIN_BISECTOR: f64 = 0.17;

/// `v` as a unit vector, `(0, 0)` where it has no length.
fn unit_of(v: Pt) -> Pt {
    let length = v.0.hypot(v.1);
    if length > 0.0 {
        (v.0 / length, v.1 / length)
    } else {
        (0.0, 0.0)
    }
}

/// The distance between two points, in metres.
fn dist(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// `value` as a length of the model: a finite, non-negative number, and 0.0 for anything else.
fn length_m(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// The part of each member that is a variable, in metres from the start of its line: its samples that are neighbours and
/// those that are short of an obstacle, plus [`TAPER_M`] on each side of them (spec 5.2); `None` where the member has
/// neither, so that a member with nothing to keep clear of keeps its own line; a member that is `whole` has all of its line.
fn windows(
    members: &[Member],
    walks: &[Walked],
    pairs: &[(usize, usize, usize, usize)],
    against: &[Against],
) -> Vec<Option<(f64, f64)>> {
    let mut bounds: Vec<Option<(f64, f64)>> = vec![None; walks.len()];
    let marks: Vec<(usize, usize)> = pairs
        .iter()
        .flat_map(|&(a, k, b, m)| [(a, k), (b, m)])
        .chain(against.iter().map(|short| (short.member, short.sample)))
        .collect();
    for (member, sample) in marks {
        let (Some(walk), Some(slot)) = (walks.get(member), bounds.get_mut(member)) else {
            continue;
        };
        let Some(&along) = walk.along_m.get(sample) else {
            continue;
        };
        *slot = Some(match *slot {
            Some((lo, hi)) => (lo.min(along), hi.max(along)),
            None => (along, along),
        });
    }
    bounds
        .into_iter()
        .zip(members.iter().zip(walks))
        .map(|(bound, (member, walk))| {
            // a member that is free as a whole is a variable over its whole line
            if member.whole {
                return Some((0.0, walk.along_m.last().copied().unwrap_or(0.0)));
            }
            bound.map(|(lo, hi)| (lo - TAPER_M, hi + TAPER_M))
        })
        .collect()
}

/// The unknown of each sample's offset: one for every sample of a member's window and for the sample on each side of it, and
/// none for the rest of the line, which keeps its own place without a variable of its own, nor for a sample that moves with a
/// node (`rigid`): that one moves by the node's displacement.
fn unknown_of(
    walks: &[Walked],
    free: &[Vec<bool>],
    rigid: &[Vec<Option<i64>>],
) -> Vec<Vec<Option<usize>>> {
    let mut out: Vec<Vec<Option<usize>>> = Vec::with_capacity(walks.len());
    let mut cursor = 0;
    for ((walk, may), stiff) in walks.iter().zip(free).zip(rigid) {
        let mut ids: Vec<Option<usize>> = vec![None; walk.at.len()];
        if let Some(first) = may.iter().position(|here| *here) {
            let last = may.iter().rposition(|here| *here).unwrap_or(first);
            let lo = first.saturating_sub(1);
            let hi = (last + 1).min(walk.at.len().saturating_sub(1));
            for k in lo..=hi {
                // what moves with a node has no offset of its own
                if stiff.get(k).copied().flatten().is_some() {
                    continue;
                }
                if let Some(slot) = ids.get_mut(k) {
                    *slot = Some(cursor);
                    cursor += 1;
                }
            }
        }
        out.push(ids);
    }
    out
}

/// The most each sample's offset may move, in metres, by the unknown that names it: the member's own limit where the sample
/// may move and zero where it may not.
fn bounds_of(
    members: &[Member],
    walks: &[Walked],
    unknown: &[Vec<Option<usize>>],
    free: &[Vec<bool>],
) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for ((member, walk), (ids, may)) in members.iter().zip(walks).zip(unknown.iter().zip(free)) {
        for (k, id) in ids.iter().enumerate() {
            let Some(&id) = id.as_ref() else {
                continue;
            };
            let here = may.get(k).copied().unwrap_or(false);
            let bound = if here {
                member.limit_at(walk.along_m.get(k).copied().unwrap_or(0.0))
            } else {
                0.0
            };
            if out.len() <= id {
                out.resize(id + 1, 0.0);
            }
            if let Some(slot) = out.get_mut(id) {
                *slot = bound;
            }
        }
    }
    out
}

/// A node of the group: the arms that end at it, and the displacement it makes where it may move (spec 5.4).
#[derive(Debug)]
struct Node {
    /// The arms that end there: the index of the member into the members the solve was given, and which of its two ends (0
    /// for the start of its line, 1 for its end).
    arms: Vec<(usize, usize)>,
    /// Where it stands before the move: the end of its first arm.
    at: Pt,
    /// Whether it may move: every arm of it has a variable at its end, no [`super::Hold`] covers one of them, and all its
    /// arms are of one [`Kind`].
    posed: bool,
    /// The unknowns `(dx, dy)` of its displacement, where it is posed.
    moved: Option<(usize, usize)>,
}

/// The index of the sample at `end` of `walk`: 0 for the start of the line and its last sample for the end of it.
fn end_sample(walk: &Walked, end: usize) -> usize {
    if end == 0 {
        0
    } else {
        walk.at.len().saturating_sub(1)
    }
}

/// The nodes of the group by their OpenStreetMap id (spec 5.4): every place where two or more of the members' arms end at
/// one node.
///
/// A node is posed — one displacement, and the end of every arm of it goes with it — only where all its arms have a variable
/// at their end that may move and all of them are of one [`Kind`]. A node one of whose arms is held, a node where members of
/// different kinds meet (a level crossing, a ford or a culvert at one OpenStreetMap node) and a node with an arm that has no
/// variable at its end stays where it is, and the ends of all its arms are bounded to zero with it. A
/// [`crate::roadnet::NO_NODE`] end and a node only one arm ends at are no node: their sample moves like every other sample of
/// the line.
fn nodes_of(members: &[Member], walks: &[Walked], free: &[Vec<bool>]) -> BTreeMap<i64, Node> {
    let mut arms_of: BTreeMap<i64, Vec<(usize, usize)>> = BTreeMap::new();
    for (index, member) in members.iter().enumerate() {
        for (end, id) in member.nodes.iter().enumerate() {
            if *id == crate::roadnet::NO_NODE {
                continue;
            }
            arms_of.entry(*id).or_default().push((index, end));
        }
    }
    let mut out: BTreeMap<i64, Node> = BTreeMap::new();
    for (id, arms) in arms_of {
        if arms.len() < 2 {
            continue;
        }
        let mut kinds: BTreeSet<Kind> = BTreeSet::new();
        let mut posed = true;
        let mut at: Option<Pt> = None;
        for &(index, end) in &arms {
            let (Some(member), Some(walk), Some(may)) =
                (members.get(index), walks.get(index), free.get(index))
            else {
                posed = false;
                continue;
            };
            kinds.insert(member.kind);
            let sample = end_sample(walk, end);
            let here = may.get(sample).copied().unwrap_or(false) && !walk.held(member, sample);
            // what moves with the node must be free to: a hold over any of it keeps the node
            let stiff = reach_of(member, walk, end).into_iter().all(|k| {
                !walk.held(member, k)
                    && (is_turning_loop(member) || may.get(k).copied().unwrap_or(false))
            });
            posed = posed && here && stiff;
            if at.is_none() {
                at = walk.at.get(sample).copied();
            }
        }
        out.insert(
            id,
            Node {
                arms,
                at: at.unwrap_or((0.0, 0.0)),
                posed: posed && kinds.len() == 1,
                moved: None,
            },
        );
    }
    out
}

/// What moves with a node, by the node's displacement, and the unknowns that displacement is.
struct Moves<'a> {
    walks: &'a [Walked],
    unknown: &'a [Vec<Option<usize>>],
    /// The unknowns `(dx, dy)` of the node each sample moves with, where it moves with one.
    rigid: &'a [Vec<Option<(usize, usize)>>],
    /// The share of a node's slide along its arm that each free sample after the stretch takes, so that the arm is respaced
    /// and not overrun.
    slides: &'a [Vec<Vec<Slide>>],
    members: &'a [Member],
    free: &'a [Vec<bool>],
}

/// The share `weight` of the displacement of a node along the arm that a free sample moves by, along the arm.
#[derive(Debug, Clone, Copy)]
struct Slide {
    weight: f64,
    node: i64,
    ids: (usize, usize),
}

impl Moves<'_> {
    /// The terms of `scale · vec · move` for sample `sample` of member `member`: the offset along the sample's own normal
    /// where it has an offset, the node's displacement where it moves with a node, nothing where it does not move.
    fn terms(&self, member: usize, sample: usize, vec: Pt, scale: f64) -> Vec<(usize, f64)> {
        if let Some((dx, dy)) = self.rigid_at(member, sample) {
            return vec![(dx, scale * vec.0), (dy, scale * vec.1)];
        }
        let Some(id) = id_at(self.unknown, member, sample) else {
            return Vec::new();
        };
        let normal = self
            .walks
            .get(member)
            .and_then(|walk| walk.normal.get(sample))
            .copied()
            .unwrap_or((0.0, 0.0));
        let mut out = vec![(id, scale * (vec.0 * normal.0 + vec.1 * normal.1))];
        // the sample's share of the slide: `w (t · d) t`, read as `vec · move`
        let tangent = (normal.1, -normal.0);
        let read = vec.0 * tangent.0 + vec.1 * tangent.1;
        for slide in self.slides_at(member, sample) {
            out.push((slide.ids.0, scale * slide.weight * read * tangent.0));
            out.push((slide.ids.1, scale * slide.weight * read * tangent.1));
        }
        out
    }

    /// How far sample `sample` of `member` can get from where it stands, in metres, given the samples next to it that do not
    /// move: a line that leaves a fixed sample bends away from it no faster than its tightest bend allows, `δ² / 2R` at `δ`
    /// metres along it, and never past its own limit. Unbounded for a sample that moves with a node.
    fn reach_m(&self, member: usize, sample: usize) -> f64 {
        if self.rigid_at(member, sample).is_some() {
            return f64::INFINITY;
        }
        let (Some(walk), Some(may), Some(m)) = (
            self.walks.get(member),
            self.free.get(member),
            self.members.get(member),
        ) else {
            return 0.0;
        };
        let limit = length_m(m.max_move_m);
        let Some(&here) = walk.along_m.get(sample) else {
            return 0.0;
        };
        let pinned = walk
            .along_m
            .iter()
            .zip(may)
            .filter(|(_, free)| !**free)
            .map(|(along, _)| (along - here).abs())
            .fold(f64::INFINITY, f64::min);
        let radius = length_m(m.min_radius_m);
        if radius <= 0.0 || !pinned.is_finite() {
            return limit;
        }
        limit.min(pinned * pinned / (2.0 * radius))
    }

    /// The slides sample `sample` of `member` takes.
    fn slides_at(&self, member: usize, sample: usize) -> &[Slide] {
        self.slides
            .get(member)
            .and_then(|row| row.get(sample))
            .map_or(&[], Vec::as_slice)
    }

    /// The displacement unknowns of the node sample `sample` of `member` moves with.
    fn rigid_at(&self, member: usize, sample: usize) -> Option<(usize, usize)> {
        self.rigid
            .get(member)
            .and_then(|row| row.get(sample))
            .copied()
            .flatten()
    }
}

/// The slide of every free sample after a stretch that moves with a node: the node's displacement along the arm, which the
/// stretch takes whole, falls off linearly over the free samples after it to nothing at the first sample that does not move
/// freely (a fixed sample, the stretch of another node, the end of the member). A slide along a straight arm changes no
/// geometry, so the arm is respaced — the free samples keep their distance from the stretch — and is not overrun by it, which
/// would leave a jump the bend rows never saw.
fn slides_of(
    walks: &[Walked],
    free: &[Vec<bool>],
    rigid_node: &[Vec<Option<i64>>],
    nodes: &BTreeMap<i64, Node>,
) -> Vec<Vec<Vec<Slide>>> {
    let mut out: Vec<Vec<Vec<Slide>>> = walks
        .iter()
        .map(|walk| vec![Vec::new(); walk.at.len()])
        .collect();
    for node_id in nodes.keys() {
        let Some(node) = nodes.get(node_id) else {
            continue;
        };
        let Some(ids) = node.moved else {
            continue;
        };
        for &(index, end) in &node.arms {
            let (Some(walk), Some(may), Some(stiff)) =
                (walks.get(index), free.get(index), rigid_node.get(index))
            else {
                continue;
            };
            let last = walk.at.len().saturating_sub(1);
            let first = end_sample(walk, end);
            let towards = |k: usize| {
                if end == 0 {
                    k.checked_add(1)
                } else {
                    k.checked_sub(1)
                }
            };
            // the last sample of the stretch, then the free ones after it
            let mut stretch = first;
            while let Some(next) = towards(stretch)
                && next <= last
                && stiff.get(next).copied().flatten() == Some(*node_id)
            {
                stretch = next;
            }
            if stiff.get(stretch).copied().flatten() != Some(*node_id) {
                continue;
            }
            let mut stop = stretch;
            while let Some(next) = towards(stop)
                && next <= last
            {
                stop = next;
                let loose = may.get(next).copied().unwrap_or(false)
                    && stiff.get(next).copied().flatten().is_none();
                if !loose || next == 0 || next == last {
                    break;
                }
            }
            let (Some(&from), Some(&to)) = (walk.along_m.get(stretch), walk.along_m.get(stop))
            else {
                continue;
            };
            let span = (to - from).abs();
            if span <= 0.0 {
                continue;
            }
            let (lo, hi) = (stretch.min(stop), stretch.max(stop));
            for k in lo + 1..hi {
                let Some(&along) = walk.along_m.get(k) else {
                    continue;
                };
                let weight = (to - along).abs() / span;
                if let Some(slot) = out.get_mut(index).and_then(|row| row.get_mut(k)) {
                    slot.push(Slide {
                        weight,
                        node: *node_id,
                        ids,
                    });
                }
            }
        }
    }
    out
}

/// The terms of `terms` with the coefficients of one unknown added up, and those that come to nothing left out.
fn merged(terms: Vec<(usize, f64)>) -> Vec<(usize, f64)> {
    let mut sum: BTreeMap<usize, f64> = BTreeMap::new();
    for (id, weight) in terms {
        *sum.entry(id).or_insert(0.0) += weight;
    }
    sum.into_iter().filter(|(_, w)| w.abs() > 1e-12).collect()
}

/// The samples of `walk` that move with the node `end` of it is: those within [`crate::reroute::PLAN_JUNCTION_STRAIGHT_M`] of
/// the node along the drawn line and the sample that closes that stretch, so that the whole of it translates; every sample of
/// a turning loop.
fn reach_of(member: &Member, walk: &Walked, end: usize) -> Vec<usize> {
    if is_turning_loop(member) {
        return (0..walk.at.len()).collect();
    }
    let reach = crate::reroute::PLAN_JUNCTION_STRAIGHT_M;
    let last = walk.at.len().saturating_sub(1);
    let from = walk
        .along_m
        .get(end_sample(walk, end))
        .copied()
        .unwrap_or(0.0);
    let away = |k: usize| walk.along_m.get(k).map(|&along| (along - from).abs());
    // nearest the node first
    let order: Vec<usize> = if end == 0 {
        (0..=last).collect()
    } else {
        (0..=last).rev().collect()
    };
    let mut out: Vec<usize> = Vec::new();
    for k in order {
        out.push(k);
        if away(k).is_none_or(|a| a > reach) {
            break;
        }
    }
    out
}

/// The furthest a node may go: what the arm with the least move left may go. The first metres of every arm move with the
/// node, so a node that went further than one arm's limit would take that arm past it; where an earlier pass of the step
/// used up part of an arm's move, that arm is the one that bounds the node (task 16 B3d, N1). A node without arms stays.
fn node_limit(members: &[Member], node: &Node) -> f64 {
    node.arms
        .iter()
        .filter_map(|&(index, end)| Some((members.get(index)?, end)))
        .map(|(member, end)| member.limit_at(if end == 0 { 0.0 } else { f64::MAX }))
        .reduce(f64::min)
        .unwrap_or(0.0)
}

/// Settles which nodes move: the ends of every arm of a node that does not are bounded to zero, and a node whose only way out
/// is a short arm to such a node does not move either, since the arm has no sample of its own to bend with — an arm between a
/// fixed node and a moving one needs two samples of its own beyond what moves with the node (spec 5.4), or it would take a
/// dogleg. Fixing a node fixes the ends of its arms, which may fix the next, so it runs until nothing changes.
fn settle(
    members: &[Member],
    walks: &[Walked],
    free: &mut [Vec<bool>],
    nodes: &mut BTreeMap<i64, Node>,
) {
    loop {
        for node in nodes.values() {
            if node.posed {
                continue;
            }
            for &(index, end) in &node.arms {
                let (Some(walk), Some(may)) = (walks.get(index), free.get_mut(index)) else {
                    continue;
                };
                if let Some(here) = may.get_mut(end_sample(walk, end)) {
                    *here = false;
                }
            }
        }
        let mut fixed: Vec<i64> = Vec::new();
        for (index, member) in members.iter().enumerate() {
            let [a, b] = member.nodes;
            if a == b {
                continue;
            }
            let (Some(first), Some(second)) = (nodes.get(&a), nodes.get(&b)) else {
                continue;
            };
            if first.posed == second.posed {
                continue;
            }
            let (moving, end) = if first.posed { (a, 0) } else { (b, 1) };
            let (Some(walk), Some(may)) = (walks.get(index), free.get(index)) else {
                continue;
            };
            let stiff = reach_of(member, walk, end);
            let own = may
                .iter()
                .enumerate()
                .filter(|&(k, here)| *here && !stiff.contains(&k))
                .count();
            if own < 2 {
                fixed.push(moving);
            }
        }
        if fixed.is_empty() {
            break;
        }
        for id in fixed {
            if let Some(node) = nodes.get_mut(&id) {
                node.posed = false;
            }
        }
    }
}

/// The node every sample moves with, where it moves with one: within [`crate::reroute::PLAN_JUNCTION_STRAIGHT_M`] of a node
/// that moves along the drawn arm — the nearer node where two reach a sample — and every sample of a turning loop.
fn rigid_of(
    members: &[Member],
    walks: &[Walked],
    nodes: &BTreeMap<i64, Node>,
) -> Vec<Vec<Option<i64>>> {
    let posed = |id: i64| nodes.get(&id).is_some_and(|node| node.posed);
    members
        .iter()
        .zip(walks)
        .map(|(member, walk)| {
            let [a, b] = member.nodes;
            let mut out: Vec<Option<i64>> = vec![None; walk.at.len()];
            if is_turning_loop(member) {
                if posed(a) {
                    out.fill(Some(a));
                }
                return out;
            }
            let first = walk.along_m.first().copied().unwrap_or(0.0);
            let last = walk.along_m.last().copied().unwrap_or(0.0);
            // the nearer node takes a sample that two reach
            for (end, id) in [(0, a), (1, b)] {
                if id == crate::roadnet::NO_NODE || !posed(id) {
                    continue;
                }
                for k in reach_of(member, walk, end) {
                    let along = walk.along_m.get(k).copied().unwrap_or(0.0);
                    let here = if end == 0 {
                        along - first
                    } else {
                        last - along
                    };
                    let other = if end == 0 {
                        last - along
                    } else {
                        along - first
                    };
                    if let Some(slot) = out.get_mut(k)
                        && (slot.is_none() || here <= other)
                    {
                        *slot = Some(id);
                    }
                }
            }
            out
        })
        .collect()
}

/// The unknowns of the displacement of the node each sample moves with.
fn rigid_ids(
    rigid: &[Vec<Option<i64>>],
    nodes: &BTreeMap<i64, Node>,
) -> Vec<Vec<Option<(usize, usize)>>> {
    rigid
        .iter()
        .map(|row| {
            row.iter()
                .map(|id| id.and_then(|id| nodes.get(&id)).and_then(|node| node.moved))
                .collect()
        })
        .collect()
}

/// Whether the room a row asks is within reach of the offsets it names: what they reach with their own bounds, plus the room
/// its slack may give up.
///
/// A row that asks more can be met by no move, and a group whose lines stand as they are has to be solvable, so it is dropped
/// and the shortfall it names is reported in [`Solution::left`] instead of leaving the whole group unmoved. This is **necessary
/// and not sufficient**: it reads each row alone against the bounds of the unknowns, so it never drops a row that some move
/// could meet, but it does not see what couples the unknowns — the bend rows, the bounds of a node that its arms share — and a
/// row it keeps may still be one that no move meets together with them. Such a group falls back to its own lines, which
/// [`Solution::left`] then reports.
fn reachable(room: &Requirement, bound_of: &[f64]) -> bool {
    let reach: f64 = room
        .terms
        .iter()
        .map(|&(id, weight)| weight.abs() * bound_of.get(id).copied().unwrap_or(0.0))
        .sum();
    room.need + ROOM_SLACK_M - room.distance
        <= reach + room.cap.unwrap_or(room.need) + SHORT_TOLERANCE_M
}

/// The sides of the polygon that bounds the move of a node (spec 5.4, task 16 B3d): a regular polygon inscribed in the circle of
/// the node's limit, so that no move is longer than the limit (the 20 m a road may move sideways) and a move in any direction
/// may still go `cos(pi / NODE_BOUND_SIDES)` of it, 98 % with 16 sides; along the axes the whole of it. A box of the limit on
/// each axis let a node go 1.41 times the limit on a diagonal.
const NODE_BOUND_SIDES: u32 = 16;

/// Adds the rows and the cost of the nodes that move (spec 5.4): a node may not go further than its furthest-reaching arm,
/// and it takes the smallest move its room rows allow. What moves with it — the first
/// [`crate::reroute::PLAN_JUNCTION_STRAIGHT_M`] of every arm and every sample of a turning loop — is moved by the node's
/// displacement exactly and has no offset of its own, so its move costs what a move of that many metres of line costs,
/// `weight × share × |d|²`, and its room rows read `n · d`. The earthwork of spec 4.4 it takes is the one *across* the line,
/// `EARTH(m) × width × share × (n · d)²`, and no more: the part of the displacement along the arm only respaces the arm.
fn node_rows(
    problem: &mut Problem,
    members: &[Member],
    walks: &[Walked],
    ground: Option<&Ground<'_>>,
    rigid_node: &[Vec<Option<i64>>],
    nodes: &BTreeMap<i64, Node>,
) {
    for node in nodes.values() {
        let Some((dx, dy)) = node.moved else {
            continue;
        };
        // the length of the move is bounded, not each axis of it: the faces of a regular polygon inscribed in the circle of
        // the limit, two opposite faces a row (its corners lie on the circle, on the axes among them)
        let limit = node_limit(members, node);
        let sides = NODE_BOUND_SIDES;
        let face = limit * (std::f64::consts::PI / f64::from(sides)).cos();
        for k in 0..sides / 2 {
            let normal = std::f64::consts::PI * f64::from(2 * k + 1) / f64::from(sides);
            problem.rows.push(Row {
                terms: vec![(dx, normal.cos()), (dy, normal.sin())],
                lo: -face,
                hi: face,
            });
        }
        for moved in [dx, dy] {
            problem.add_square(NODE_COST, &[(moved, 1.0)], 0.0);
        }
    }
    for ((member, walk), row) in members.iter().zip(walks).zip(rigid_node) {
        for (k, id) in row.iter().enumerate() {
            let Some((dx, dy)) = id.and_then(|id| nodes.get(&id)).and_then(|node| node.moved)
            else {
                continue;
            };
            let share = share_m(walk, k);
            for moved in [dx, dy] {
                problem.add_square(member.weight * share, &[(moved, 1.0)], 0.0);
            }
            // the earth a sample that moves with a node takes is the cut or fill *across* the line, `EARTH(m) × width ×
            // share × (n · d)²`: it is moved by the node's displacement, of which the part along the arm only respaces the
            // arm and digs nothing (spec 4.4). The same projection the joint cost reads.
            let earth = earth_cost(member, walk, k, ground) * share;
            let normal = walk.normal.get(k).copied().unwrap_or((0.0, 0.0));
            if earth > 0.0 && normal.0.abs() + normal.1.abs() > 0.0 {
                problem.add_square(earth, &[(dx, normal.0), (dy, normal.1)], 0.0);
            }
        }
    }
}

/// Adds the cost that joins what moves with a node to the free samples after it: the offset of a free sample next to a
/// rigid one costs [`JOINT_COST`] times the square of its distance from the offset the rigid one's move gives it there,
/// `o − d · n`, so that an arm bends smoothly where the stretch that moves with its node ends.
fn joint_rows(problem: &mut Problem, moves: &Moves<'_>, free: &[Vec<bool>]) {
    for (index, walk) in moves.walks.iter().enumerate() {
        for k in 1..walk.at.len() {
            for (stiff, loose) in [(k - 1, k), (k, k - 1)] {
                let (Some((dx, dy)), Some(offset)) = (
                    moves.rigid_at(index, stiff),
                    id_at(moves.unknown, index, loose),
                ) else {
                    continue;
                };
                if !free
                    .get(index)
                    .and_then(|may| may.get(loose))
                    .copied()
                    .unwrap_or(false)
                {
                    continue;
                }
                let normal = walk.normal.get(loose).copied().unwrap_or((0.0, 0.0));
                problem.add_square(
                    JOINT_COST * share_m(walk, loose),
                    &[(offset, 1.0), (dx, -normal.0), (dy, -normal.1)],
                    0.0,
                );
            }
        }
    }
}

/// The rows of the short links ([`Params::short_links`]): the two ends of each move little against each other. An end whose
/// node does not move counts as moved by nothing.
fn link_rows(
    problem: &mut Problem,
    members: &[Member],
    walks: &[Walked],
    nodes: &BTreeMap<i64, Node>,
) {
    for (member, walk) in members.iter().zip(walks) {
        let [a, b] = member.nodes;
        let length = walk.along_m.last().copied().unwrap_or(0.0);
        if member.kind != Kind::Road || !member.free || a == b || length > SHORT_LINK_M {
            continue;
        }
        // both ends at a node of the group: a dead end is no junction that another line meets
        let (Some(first), Some(second)) = (nodes.get(&a), nodes.get(&b)) else {
            continue;
        };
        let most = SHORT_LINK_SWING * length;
        let terms = match (first.moved, second.moved) {
            (Some(one), Some(two)) => [
                vec![(one.0, 1.0), (two.0, -1.0)],
                vec![(one.1, 1.0), (two.1, -1.0)],
            ],
            (Some(one), None) | (None, Some(one)) => [vec![(one.0, 1.0)], vec![(one.1, 1.0)]],
            (None, None) => continue,
        };
        problem.rows.extend(terms.map(|terms| Row {
            terms,
            lo: -most,
            hi: most,
        }));
    }
}

/// Whether `member` is a turning loop: one stretch whose line starts and ends at the same node.
fn is_turning_loop(member: &Member) -> bool {
    let [first, last] = member.nodes;
    first != crate::roadnet::NO_NODE && first == last
}

/// A free sample that stands closer than its room to an obstacle's outline (spec 4.2, an obstacle has no line that bends):
/// what the free window is grown from, no more.
#[derive(Debug)]
struct Against {
    /// The index of the member, into the members the solve was given.
    member: usize,
    /// The index of the sample along it.
    sample: usize,
}

/// The samples that are closer than their room to an obstacle: the member's half width, its own margin and the obstacle's
/// margin, and no slope, because an obstacle has no surface to stand at a height (spec 4.2).
fn against(members: &[Member], walks: &[Walked], obstacles: &[Obstacle]) -> Vec<Against> {
    // the outlines are thrown away by their box before anything is measured: a group is solved for every sample of it, and
    // a lake that is nowhere near it is no sample's room
    let boxes: Vec<Option<(Pt, Pt)>> = obstacles
        .iter()
        .map(|o| super::measure::outline_bounds(&o.outline))
        .collect();
    let mut out: Vec<Against> = Vec::new();
    for (index, (member, walk)) in members.iter().zip(walks).enumerate() {
        // a lake is no room a stream keeps: it flows into it
        if member.kind == Kind::Water {
            continue;
        }
        for (k, &at) in walk.at.iter().enumerate() {
            // a held sample (a bridge, a ford) lies inside a river area by design: it opens no free window
            if walk.held(member, k) {
                continue;
            }
            let room = widest(member, walk, k);
            for (obstacle, bounds) in obstacles.iter().zip(&boxes) {
                let reach = room + length_m(obstacle.margin_m);
                if beyond(*bounds, at, reach) {
                    continue;
                }
                let Some((foot, distance)) = from_outline(&obstacle.outline, at) else {
                    continue;
                };
                let need = need_of(member, walk, k, foot, obstacle);
                if need - distance > SHORT_TOLERANCE_M {
                    out.push(Against {
                        member: index,
                        sample: k,
                    });
                    break;
                }
            }
        }
    }
    out
}

/// The room `member` needs at its sample `k` to the point `foot` of an obstacle's outline: its half width on that side, its
/// own margin and the obstacle's margin (spec 4.2 and 4.3).
fn need_of(member: &Member, walk: &Walked, k: usize, foot: Pt, obstacle: &Obstacle) -> f64 {
    let side = if normal_side(walk, k, foot) {
        Side::Left
    } else {
        Side::Right
    };
    let along = walk.along_m.get(k).copied().unwrap_or(0.0);
    length_m(member.half_at(along, side)) + length_m(member.margin_m) + length_m(obstacle.margin_m)
}

/// The widest room `member` can need at its sample `k` to anything that adds no margin of its own: the larger of its two
/// sides there plus its own margin, which bounds every obstacle's row from that sample.
fn widest(member: &Member, walk: &Walked, k: usize) -> f64 {
    let along = walk.along_m.get(k).copied().unwrap_or(0.0);
    let left = length_m(member.half_at(along, Side::Left));
    let right = length_m(member.half_at(along, Side::Right));
    left.max(right) + length_m(member.margin_m)
}

/// Whether `at` lies further than `reach` from a bounding box, in metres.
fn beyond(bounds: Option<(Pt, Pt)>, at: Pt, reach: f64) -> bool {
    bounds.is_some_and(|(min, max)| {
        let dx = (min.0 - at.0).max(at.0 - max.0).max(0.0);
        let dy = (min.1 - at.1).max(at.1 - max.1).max(0.0);
        dx.hypot(dy) > reach + SHORT_TOLERANCE_M
    })
}

/// Which side of the line sample `k` a point `to` lies on: `true` for its left. The normal is the left unit normal, so the
/// sign of `normal · (to − at)` is the sign of the measure's `left_of`.
fn normal_side(walk: &Walked, k: usize, to: Pt) -> bool {
    let (Some(&at), Some(&normal)) = (walk.at.get(k), walk.normal.get(k)) else {
        return false;
    };
    normal.0 * (to.0 - at.0) + normal.1 * (to.1 - at.1) > 0.0
}

/// The nearest point of an obstacle's outline to `at` and how far it stands from it, negative where `at` lies inside the
/// outline: the depth of a sample that is in the water, so that its row of room is the way out and not another metre deeper
/// in. `None` for an outline without a segment.
fn from_outline(outline: &[Pt], at: Pt) -> Option<(Pt, f64)> {
    let (foot, distance) = nearest(at, outline)?;
    let signed = if super::measure::inside_outline(outline, at) {
        -distance
    } else {
        distance
    };
    Some((foot, signed))
}

/// Whether `q` is the first or the last point of `line`.
fn at_an_end(line: &[Pt], q: Pt) -> bool {
    line.first()
        .zip(line.last())
        .is_some_and(|(first, last)| dist(*first, q) <= 1e-9 || dist(*last, q) <= 1e-9)
}

/// The unit vector from `from` to `to`, and `(0, 0)` where they are the same place.
fn unit(from: Pt, to: Pt) -> Pt {
    let d = dist(from, to);
    if d > 0.0 {
        ((to.0 - from.0) / d, (to.1 - from.1) / d)
    } else {
        (0.0, 0.0)
    }
}

/// One room the solve asks for: the row that says a sample of a member keeps `need` metres from something it stands
/// `distance` metres from, and the unknowns the row names with their coefficients (spec 5.3).
#[derive(Debug)]
struct Requirement {
    /// The room the row of the drawn heights asks, in metres: `need` where no row of `sloped` follows the heights.
    floor_m: f64,
    /// More rows of the same slack, for the room of the slope as the move changes it: the terms and the least of their
    /// left-hand side.
    sloped: Vec<(Vec<(usize, f64)>, f64)>,
    /// The unknowns of the row, without its slack: the offsets whose move changes the distance.
    terms: Vec<(usize, f64)>,
    /// How far the sample stands from what it keeps clear of, in metres.
    distance: f64,
    /// The room it needs there, in metres.
    need: f64,
    /// The length of line the row's sample stands for, in metres: what its slack costs, so that the cost of giving up room is
    /// per metre of line and not per row.
    share_m: f64,
    /// The most the offsets the row names can add to its left side, in metres, where the samples that carry it stand next to
    /// samples that do not move: a row asks no more than that, and what is left is its slack, reported and not bought with a
    /// bulge. `None` where some sample of it is free to go any way.
    pin_reach: Option<f64>,
    /// The furthest the row's slack may reach, in metres, where the row is not allowed to get worse than it was before the
    /// solve; `None` for a row between two members, which may give up its room (up to `need`).
    cap: Option<f64>,
}

/// The room of one neighbour pair, `None` where the pair's metre is covered already or no row can be posed for it.
///
/// The row is posed from the first member's sample, so that a metre of the pair is one row and its cost does not depend on how
/// the two sample grids fall: the samples of a member are one per [`super::STEP_M`] and each row is weighed by the length of
/// line its sample stands for, so a pair costs the same per metre whether the grids line up or not. The second member's own
/// sample gets a row only where the first cannot cover it — the foot of the first's sample on the second's line is an end of
/// that line, which is what a road's own ends look like from the track beside it, or the second's sample lies beyond the end
/// of the first's line, where no sample of the first reaches it. Otherwise the two sample sets would pose two rows for the
/// same metre wherever they are offset from each other.
///
/// A road that dead-ends inside the other member's room at an angle has no row at all: the foot of the pair on one line is
/// that line's end, and the other's sample's foot is the road's own end. Nothing can be asked of it here, so the room it
/// lacks there is reported by the measurement ([`Solution::left`]) and is for the junction's node (plan Task 9) and the
/// findings (plan Task 15) to settle.
fn neighbour_room(
    pair: (usize, usize, usize, usize),
    members: &[Member],
    moves: &Moves<'_>,
    ground: Option<&Ground<'_>>,
    covered: &mut BTreeSet<(usize, usize, usize)>,
) -> Option<Requirement> {
    let walks = moves.walks;
    let (first, first_sample, second, second_sample) = pair;
    let first_at = *walks.get(first)?.at.get(first_sample)?;
    let second_at = *walks.get(second)?.at.get(second_sample)?;
    let first_line = &members.get(first)?.line;
    let second_line = &members.get(second)?.line;
    let first_covers =
        nearest(first_at, second_line).is_some_and(|(foot, _)| !at_an_end(second_line, foot));
    // the second's sample is beyond the end of the first's line: the first's samples stop short of its metre
    let second_needs =
        nearest(second_at, first_line).is_some_and(|(foot, _)| at_an_end(first_line, foot));
    // the second's own sample gets the row where the first's cannot cover its metre, and where the first's foot on the second
    // is that line's end — a road's own ends, or a second line reaching past the end of the first
    if (!first_covers || second_needs)
        && covered.insert((second, second_sample, first))
        && let Some(room) = room_from(pair, false, members, moves, ground)
    {
        return Some(room);
    }
    if first_covers && covered.insert((first, first_sample, second)) {
        return room_from(pair, true, members, moves, ground);
    }
    None
}

/// The room row of one neighbour pair, measured from its first member to its second with `toward_second`, or from the second
/// to the first without it; `None` where it cannot be posed: the foot is an end of the other's line, the room is not a
/// number, or no sample the row names can move.
///
/// The sample of the other side named by the pair is only where its line is read from: the row reads that member where the
/// foot is, between the two samples there, so that a curve is not read as a staircase.
fn room_from(
    pair: (usize, usize, usize, usize),
    toward_second: bool,
    members: &[Member],
    moves: &Moves<'_>,
    ground: Option<&Ground<'_>>,
) -> Option<Requirement> {
    let walks = moves.walks;
    let (first, first_sample, second, second_sample) = pair;
    let (from_member, from_sample, to_member, to_sample) = if toward_second {
        (first, first_sample, second, second_sample)
    } else {
        (second, second_sample, first, first_sample)
    };
    let member_a = members.get(from_member)?;
    let member_b = members.get(to_member)?;
    let walk_a = walks.get(from_member)?;
    let walk_b = walks.get(to_member)?;
    let at = *walk_a.at.get(from_sample)?;
    let (foot, distance) = nearest(at, &member_b.line)?;
    if at_an_end(&member_b.line, foot) {
        return None;
    }
    let (low, high, blend) = samples_around(walk_b, to_sample, foot)?;
    let left = normal_side(walk_a, from_sample, foot);
    let along_a = *walk_a.along_m.get(from_sample)?;
    let along_b = along_m(walk_b, low, high, blend);
    let level = room(member_a, along_a, member_b, along_b, left, 0.0)
        .max(room(member_b, along_b, member_a, along_a, !left, 0.0));
    // beside a reach the height difference is a row of its own that follows the move ([`Sloped`]); water that is only
    // measured (the water stage off) keeps the drawn heights
    let follows = member_a.reach || member_b.reach;
    let need = match ground {
        Some(_) if follows => level,
        Some(ground) => {
            let dz = (ground.0)(at) - (ground.0)(foot);
            let sloped = room(member_a, along_a, member_b, along_b, left, dz)
                .max(room(member_b, along_b, member_a, along_a, !left, -dz));
            if sloped - distance > SHORT_TOLERANCE_M {
                sloped
            } else {
                level
            }
        }
        None => level,
    };
    if !need.is_finite() || !distance.is_finite() {
        return None;
    }
    let read = unit(at, foot);
    // two members that lie on each other leave no direction to read. The side is then the pair's own, not the row's: the
    // second member is read as lying beyond the first along the first's left normal, so that the two rows of one pair
    // separate them the same way round instead of pulling the same member both ways.
    let between = walks
        .get(first)
        .and_then(|walk| walk.normal.get(first_sample))
        .copied()
        .unwrap_or((0.0, 0.0));
    let tie = if toward_second {
        between
    } else {
        (-between.0, -between.1)
    };
    let towards = if distance < NO_DIRECTION_M || (read.0 == 0.0 && read.1 == 0.0) {
        tie
    } else {
        read
    };
    let mut terms = moves.terms(from_member, from_sample, towards, -1.0);
    for (index, weight) in [(low, 1.0 - blend), (high, blend)] {
        if weight <= 0.0 {
            continue;
        }
        terms.extend(moves.terms(to_member, index, towards, weight));
    }
    // two samples that move with one node move together: what they ask of each other comes to nothing
    let terms = merged(terms);
    if terms.is_empty() {
        return None;
    }
    let mut need = need;
    let mut sloped = Vec::new();
    if let (true, Some(ground)) = (follows, ground) {
        let pair = Sloped {
            members: (member_a, member_b),
            along: (along_a, along_b),
            left,
            level,
            from: (from_member, from_sample, at),
            to: (to_member, [(low, 1.0 - blend), (high, blend)], foot),
        };
        for (wide, row) in pair.rows(&terms, moves, ground) {
            need = need.max(wide);
            sloped.push((row, wide + ROOM_SLACK_M - distance));
        }
    }
    let sides = [
        (from_member, from_sample, 1.0),
        (to_member, low, 1.0 - blend),
        (to_member, high, blend),
    ];
    let reach = pin_reach(sides, towards, moves);
    Some(Requirement {
        floor_m: if sloped.is_empty() { need } else { level },
        sloped,
        terms,
        distance,
        need,
        share_m: share_m(walk_a, from_sample),
        pin_reach: reach.is_finite().then_some(reach),
        cap: None,
    })
}

/// The furthest the offsets of `sides` (member, sample, share) can change the distance along `towards`, in metres;
/// unbounded where one of them moves with a node.
fn pin_reach(sides: [(usize, usize, f64); 3], towards: Pt, moves: &Moves<'_>) -> f64 {
    let mut reach = 0.0_f64;
    for (member, sample, weight) in sides {
        if weight <= 0.0 {
            continue;
        }
        let normal = moves
            .walks
            .get(member)
            .and_then(|walk| walk.normal.get(sample))
            .copied()
            .unwrap_or((0.0, 0.0));
        let coefficient = weight * (towards.0 * normal.0 + towards.1 * normal.1).abs();
        reach += if coefficient > 0.0 {
            coefficient * moves.reach_m(member, sample)
        } else {
            0.0
        };
    }
    reach
}

/// A pair beside water whose room follows the height difference as it moves.
struct Sloped<'a> {
    members: (&'a Member, &'a Member),
    along: (f64, f64),
    /// Whether the second lies to the left of the first.
    left: bool,
    /// The room on level ground.
    level: f64,
    /// The member, sample and place the row is read from.
    from: (usize, usize, Pt),
    /// The member, the two samples around the foot with their shares, and the foot.
    to: (usize, [(usize, f64); 2], Pt),
}

impl Sloped<'_> {
    /// For each sign of the height difference the room it asks as drawn and the terms of its row: `separation` less what
    /// the room grows by as the two move up or down the ground.
    fn rows(
        &self,
        separation: &[(usize, f64)],
        moves: &Moves<'_>,
        ground: &Ground<'_>,
    ) -> Vec<(f64, Vec<(usize, f64)>)> {
        let (member_a, member_b) = self.members;
        let (along_a, along_b) = self.along;
        let (from_member, from_sample, at) = self.from;
        let (to_member, shares, foot) = self.to;
        let dz = (ground.0)(at) - (ground.0)(foot);
        let gradients = (gradient(ground, at), gradient(ground, foot));
        let mut out = Vec::new();
        // the two signs of the height difference, each with its own slope: together they are the room of its size
        for sign in [1.0, -1.0] {
            let per_m = room(member_a, along_a, member_b, along_b, self.left, sign).max(room(
                member_b, along_b, member_a, along_a, !self.left, -sign,
            )) - self.level;
            if per_m <= 0.0 || !per_m.is_finite() || !dz.is_finite() {
                continue;
            }
            let width = per_m * sign * dz;
            let mut row = separation.to_vec();
            // at the most the slope ever takes the room no longer grows with the move
            if width < super::SLOPE_ROOM_MAX_M {
                let grow = per_m * sign;
                row.extend(moves.terms(from_member, from_sample, gradients.0, -grow));
                for (index, weight) in shares {
                    if weight > 0.0 {
                        row.extend(moves.terms(to_member, index, gradients.1, grow * weight));
                    }
                }
            }
            out.push((self.level + width.min(super::SLOPE_ROOM_MAX_M), merged(row)));
        }
        out
    }
}

/// The unknown of the offset of sample `sample` of member `member`, if it has one.
fn id_at(unknown: &[Vec<Option<usize>>], member: usize, sample: usize) -> Option<usize> {
    unknown
        .get(member)
        .and_then(|ids| ids.get(sample))
        .copied()
        .flatten()
}

/// The two consecutive samples of `walk` that `foot` lies between and how far along them it is, read around `hint`.
fn samples_around(walk: &Walked, hint: usize, foot: Pt) -> Option<(usize, usize, f64)> {
    let last = walk.at.len().checked_sub(1)?;
    let mut best: Option<(f64, usize, usize, f64)> = None;
    for low in [hint.saturating_sub(1), hint.min(last)] {
        let Some(high) = low.checked_add(1).filter(|h| *h <= last) else {
            continue;
        };
        let (Some(&a), Some(&b)) = (walk.at.get(low), walk.at.get(high)) else {
            continue;
        };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        if length <= 0.0 {
            continue;
        }
        let t = (((foot.0 - a.0) * dx + (foot.1 - a.1) * dy) / (length * length)).clamp(0.0, 1.0);
        let off = (a.0 + t * dx - foot.0).hypot(a.1 + t * dy - foot.1);
        if best.is_none_or(|(have, _, _, _)| off < have) {
            best = Some((off, low, high, t));
        }
    }
    let (_, low, high, blend) = best?;
    Some((low, high, blend))
}

/// The length of line the sample `k` stands for, in metres: half the step to the sample before it plus half the step to the
/// one after it, so that the shares of a line add up to its length. A line of one sample has no step to halve, and the
/// sample then answers for a whole [`super::STEP_M`].
fn share_m(walk: &Walked, k: usize) -> f64 {
    let mut share = 0.0;
    if let (Some(&here), Some(&before)) = (
        walk.at.get(k),
        k.checked_sub(1).and_then(|prev| walk.at.get(prev)),
    ) {
        share += dist(here, before) / 2.0;
    }
    if let (Some(&here), Some(&after)) = (walk.at.get(k), walk.at.get(k + 1)) {
        share += dist(here, after) / 2.0;
    }
    if share > 0.0 { share } else { super::STEP_M }
}

/// What a move of a metre of line costs beyond the member's own [`Member::weight`] at sample `k`, per square metre (spec
/// 4.4): `EARTH(m) × width × g²`, the cut or fill the move takes with it, with the member's full width, the slope of the
/// ground across the line there and the earth weight of its kind ([`Kind::earth_weight`] — a channel's is the heavy one). Zero
/// without `ground`, where the ground between the members is level (spec 4.2) — so a group solved without it weighs exactly
/// what it weighed before this term (spec 5.3).
fn earth_cost(member: &Member, walk: &Walked, k: usize, ground: Option<&Ground<'_>>) -> f64 {
    let Some(ground) = ground else {
        return 0.0;
    };
    let slope = ground_slope(walk, k, ground);
    // a member's width is twice its half width: the cross-section it takes with it when it moves
    member.kind.earth_weight() * 2.0 * length_m(member.half_m) * slope * slope
}

/// How the ground rises at `at`, to the east and to the north, over [`GROUND_SAMPLE_M`] to each side; level where it is
/// not a number.
fn gradient(ground: &Ground<'_>, at: Pt) -> Pt {
    let along = |dx: f64, dy: f64| {
        let rise = (ground.0)((at.0 + dx, at.1 + dy)) - (ground.0)((at.0 - dx, at.1 - dy));
        let slope = rise / (2.0 * GROUND_SAMPLE_M);
        if slope.is_finite() { slope } else { 0.0 }
    };
    (along(GROUND_SAMPLE_M, 0.0), along(0.0, GROUND_SAMPLE_M))
}

/// The slope of the ground across the line at sample `k` (spec 4.4): the larger of the two one-sided slopes, which is how
/// far the ground rises or falls under a moved line whichever way it is moved.
///
/// The larger, and not the central difference, so that a member standing at the foot of a slope sees it: the central
/// difference across the crest of a hill is no slope at all, and a road would be pushed up the hill it sits against. A
/// slope that is not a number — the ground not a height there — is no slope, and 0.0.
fn ground_slope(walk: &Walked, k: usize, ground: &Ground<'_>) -> f64 {
    let (Some(&at), Some(&normal)) = (walk.at.get(k), walk.normal.get(k)) else {
        return 0.0;
    };
    let here = (ground.0)(at);
    let (out, back) = (
        (
            at.0 + GROUND_SAMPLE_M * normal.0,
            at.1 + GROUND_SAMPLE_M * normal.1,
        ),
        (
            at.0 - GROUND_SAMPLE_M * normal.0,
            at.1 - GROUND_SAMPLE_M * normal.1,
        ),
    );
    let left = ((ground.0)(out) - here).abs() / GROUND_SAMPLE_M;
    let right = (here - (ground.0)(back)).abs() / GROUND_SAMPLE_M;
    let slope = left.max(right);
    if slope.is_finite() { slope } else { 0.0 }
}

/// The length along `walk`'s line between its samples `low` and `high`, `blend` of the way along them.
fn along_m(walk: &Walked, low: usize, high: usize, blend: f64) -> f64 {
    let (Some(&from), Some(&to)) = (walk.along_m.get(low), walk.along_m.get(high)) else {
        return 0.0;
    };
    from + blend * (to - from)
}

/// The rooms a member's free samples ask of the obstacles (spec 4.2 and 4.3): a lake, a pond or a river drawn as an area
/// never moves, so the member that runs beside it makes the room.
///
/// A row is posed for every free sample within its own room plus the furthest it may move of the outline, and not only for
/// the samples that are short of it already: a member that is clear of a lake before the solve can otherwise be moved into
/// the room it may need one day, or across the outline itself, and nothing in the program would stop it.
fn obstacle_rooms(
    members: &[Member],
    free: &[Vec<bool>],
    moves: &Moves<'_>,
    obstacles: &[Obstacle],
) -> Vec<Requirement> {
    let walks = moves.walks;
    let boxes: Vec<Option<(Pt, Pt)>> = obstacles
        .iter()
        .map(|o| super::measure::outline_bounds(&o.outline))
        .collect();
    let mut out: Vec<Requirement> = Vec::new();
    for ((index, (member, walk)), may) in members.iter().zip(walks).enumerate().zip(free) {
        if member.kind == Kind::Water {
            continue;
        }
        let max_move = length_m(member.max_move_m);
        for (k, &here) in may.iter().enumerate() {
            // what moves with a node moves whether or not its window reaches it
            if !here && moves.rigid_at(index, k).is_none() {
                continue;
            }
            let Some(&at) = walk.at.get(k) else {
                continue;
            };
            if moves.rigid_at(index, k).is_none() && id_at(moves.unknown, index, k).is_none() {
                continue;
            }
            let room = widest(member, walk, k);
            for (obstacle, bounds) in obstacles.iter().zip(&boxes) {
                if beyond(*bounds, at, room + length_m(obstacle.margin_m) + max_move) {
                    continue;
                }
                let Some((foot, distance)) = from_outline(&obstacle.outline, at) else {
                    continue;
                };
                let need = need_of(member, walk, k, foot, obstacle);
                if distance > need + max_move + SHORT_TOLERANCE_M {
                    continue;
                }
                let normal = walk.normal.get(k).copied().unwrap_or((0.0, 0.0));
                let read = unit(at, foot);
                let towards = if distance.abs() < NO_DIRECTION_M || (read.0 == 0.0 && read.1 == 0.0)
                {
                    (-normal.0, -normal.1)
                } else {
                    read
                };
                // outside the outline a move towards it loses room; inside it, where the distance is the depth, a move
                // towards the outline point is the way out of the water
                let sign = if distance < 0.0 { 1.0 } else { -1.0 };
                out.push(Requirement {
                    floor_m: need,
                    sloped: Vec::new(),
                    terms: moves.terms(index, k, towards, sign),
                    distance,
                    need,
                    share_m: share_m(walk, k),
                    pin_reach: None,
                    // an obstacle never moves (spec 4.3), so no move of a member may make its shortfall deeper than it is
                    // already: the row may give up the room it stands short of today and not a centimetre more. The cap is
                    // not held to the room itself — a sample inside the water, or one within ROOM_SLACK_M of the outline,
                    // would otherwise have to move for the row to be met, and a group must always be solvable where the
                    // lines stand
                    cap: Some((need + ROOM_SLACK_M - distance).max(0.0)),
                });
            }
        }
    }
    out
}

/// Adds the rows of one room: the room row itself, the bounds of its slack, and the slack's cost.
fn push_room_row(problem: &mut Problem, slack: usize, room: &Requirement) {
    // a row that no unknown can meet is no row: nothing could make the room there and it would only leave the program
    // unsolvable
    if room.terms.iter().all(|(_, weight)| *weight == 0.0) {
        return;
    }
    let mut terms = room.terms.clone();
    terms.push((slack, 1.0));
    // a row asks no more than the offsets it names can give: what a fixed sample next to them takes stays as slack
    let wanted = room.floor_m + ROOM_SLACK_M - room.distance;
    let asked = |wanted: f64| room.pin_reach.map_or(wanted, |reach| wanted.min(reach));
    problem.rows.push(Row {
        terms,
        lo: asked(wanted),
        hi: f64::INFINITY,
    });
    for (terms, wanted) in &room.sloped {
        let mut terms = terms.clone();
        terms.push((slack, 1.0));
        problem.rows.push(Row {
            terms,
            lo: asked(*wanted),
            hi: f64::INFINITY,
        });
    }
    // the slack is bounded by the room itself: what keeps a member on its side, and no crossing appears or disappears. A row
    // that may not get worse than it was carries its own bound, which for a sample already inside an obstacle is deeper than
    // the room and for one that stands within ROOM_SLACK_M of it a little wider — the room of the model is what a row gives
    // up, and a metre of it is not worth a group that cannot be solved
    problem.rows.push(Row {
        terms: vec![(slack, 1.0)],
        lo: 0.0,
        hi: room.cap.unwrap_or(room.need),
    });
    // a slack is a length of line that lacks its room, and its cost is per metre of it: a pair that gets a row from each
    // sample and a pair that gets one weigh the same, however the two sample grids fall
    problem.add_square(SLACK_COST * room.share_m, &[(slack, 1.0)], 0.0);
}

/// The tightest bend a row holds a sample to, in metres: a drawn corner with no radius at all (two coincident or
/// back-to-back vertices) is held to this and not to a division by zero.
const MIN_BEND_M: f64 = 0.05;

/// Adds the bend rows of every member (spec 5.3): the discrete curvature of the moved line stays within the member's tightest
/// bend, and a corner drawn tighter than that to the bend it was drawn with. A railway may use [`Params::rail_radius_factor`] times that arc.
///
/// With `s1` and `s2` the steps to the sample before and after, the curvature of `p₋, p, p₊` read along the normal `n` of the
/// middle sample is `s2·n·(p₋ − p) + s1·n·(p₊ − p)`, the second difference scaled so that it is `s1·s2·(s1+s2)/2` times the
/// curvature at any spacing; an offset of the middle sample enters the same way. The row is therefore
/// `s2·o₋ − (s1+s2)·o + s1·o₊` within `±s1·s2·(s1+s2)/(2R)` of the line's own curvature, which at even steps is the plain
/// second difference within `s²/R`. Uneven steps — every real line, wherever two vertices of a way are not a whole number of
/// [`super::STEP_M`] apart — would otherwise leave a row the line itself cannot keep.
///
/// A row whose three samples are all fixed is no row at all, and a row whose bounds the line itself already sits at is
/// widened to take the line as it is: a bend the corridor is not asked to change must never make the group unmeetable.
///
/// A turning loop is held to [`crate::roadnet::ROUNDABOUT_KEEP_M`] as well as to its own arcs: the ring pass has decided
/// before the step whether it is a ring at all, so a loop this step made tighter than that floor would be one nothing would
/// have kept.
fn bend_rows(problem: &mut Problem, members: &[Member], moves: &Moves<'_>, params: Params) {
    for (index, (member, walk)) in members.iter().zip(moves.walks).enumerate() {
        let factor = if member.kind == Kind::Rail {
            params.rail_radius_factor
        } else {
            1.0
        };
        let mut radius = length_m(member.min_radius_m) * length_m(factor);
        // a turning loop starts and ends at one node, so `collapse_small_rings` is what decides whether it is a ring at all
        // (spec 5.2): whatever it was kept on, the bend rows hold it to the roundabout floor as well, and a loop made tighter
        // here would be one the ring pass had already dropped
        if is_turning_loop(member) {
            radius = radius.max(crate::roadnet::ROUNDABOUT_KEEP_M);
        }
        if radius <= 0.0 {
            continue;
        }
        for k in 1..walk.at.len().saturating_sub(1) {
            let (Some(&before), Some(&here), Some(&after)) =
                (walk.at.get(k - 1), walk.at.get(k), walk.at.get(k + 1))
            else {
                continue;
            };
            // a line is held to its bend, and where it was drawn tighter than that, to the bend it was drawn with: an offset of
            // the inside of a corner further than the corner's own radius turns the line back on itself (a swallowtail), and
            // that is a fold no road or railway has
            let radius = radius.min(radius_at(before, here, after)).max(MIN_BEND_M);
            let s1 = dist(before, here);
            let s2 = dist(after, here);
            if s1 <= 0.0 || s2 <= 0.0 {
                continue;
            }
            // a stretch that moves as one piece with its node keeps every curvature it has: no row inside it
            let pieces: Vec<Option<(usize, usize)>> = [k - 1, k, k + 1]
                .iter()
                .map(|&sample| moves.rigid_at(index, sample))
                .collect();
            if let Some(Some(first)) = pieces.first()
                && pieces.iter().all(|piece| *piece == Some(*first))
            {
                continue;
            }
            let normal = walk.normal.get(k).copied().unwrap_or((0.0, 0.0));
            let mut terms: Vec<(usize, f64)> = Vec::new();
            for (sample, weight) in [(k - 1, s2), (k, -(s1 + s2)), (k + 1, s1)] {
                if moves.rigid_at(index, sample).is_some() {
                    terms.extend(moves.terms(index, sample, normal, weight));
                } else if let Some(id) = id_at(moves.unknown, index, sample) {
                    terms.push((id, weight));
                }
            }
            let terms = merged(terms);
            if terms.is_empty() {
                continue;
            }
            let own = s2 * (normal.0 * (before.0 - here.0) + normal.1 * (before.1 - here.1))
                + s1 * (normal.0 * (after.0 - here.0) + normal.1 * (after.1 - here.1));
            let allowed = s1 * s2 * (s1 + s2) / (2.0 * radius);
            problem.rows.push(Row {
                terms,
                lo: (-allowed - own).min(0.0),
                hi: (allowed - own).max(0.0),
            });
        }
    }
}

/// How steeply the offsets of the two legs of a corner may grow towards its inside, as a share of the steepest that does not
/// turn the line back on itself: at the full share the offset legs meet at a cusp, at half of it the line keeps an opening.
const CORNER_RAMP: f64 = 0.5;

/// How far along the line from a drawn tight corner, on each side, its legs reach for [`corner_rows`], in metres: past this a
/// sample is no part of the corner, whatever the corner's turn.
const CORNER_LEG_M: f64 = 20.0;

/// The cosine of the least turn that is a corner for [`corner_rows`]: 30 degrees.
const MIN_CORNER_DOT: f64 = 0.866;

/// Adds the rows that keep a corner the line was drawn with, tighter than the member's bend, from folding (plan Task 16, part
/// B3a).
///
/// Offset the two legs of a corner with the interior angle `θ` by `oa` and `ob` towards its inside, and the offset legs meet
/// `(ob + oa·cos θ) / sin θ` from the corner along the first leg and `(oa + ob·cos θ) / sin θ` along the second. A sample
/// nearer to the corner than that is on the wrong side of the meeting point, and the line doubles back there. So for every
/// pair of samples `a` on the line before the corner and `b` on the line after it, each within [`CORNER_LEG_M`] of it, the
/// meeting point is held to [`CORNER_RAMP`] of the distance from the corner to the sample, plus one step. Only the two legs of
/// a corner are held, and only the sum that makes the fold: a corner moved sideways as a whole moves one leg to its inside
/// and the other to its outside, which the rows leave alone. The bend rows read the second difference along one normal,
/// which is right for small moves and says nothing about a move of metres at a corner of a few metres' radius.
fn corner_rows(problem: &mut Problem, members: &[Member], moves: &Moves<'_>, params: Params) {
    for (index, (member, walk)) in members.iter().zip(moves.walks).enumerate() {
        let factor = if member.kind == Kind::Rail {
            params.rail_radius_factor
        } else {
            1.0
        };
        // a turning loop is all corner, and the bend rows hold it to the roundabout floor
        if is_turning_loop(member) {
            continue;
        }
        let radius = length_m(member.min_radius_m) * length_m(factor);
        if radius <= 0.0 {
            continue;
        }
        for k in 1..walk.at.len().saturating_sub(1) {
            let (Some(&before), Some(&here), Some(&after)) =
                (walk.at.get(k - 1), walk.at.get(k), walk.at.get(k + 1))
            else {
                continue;
            };
            if radius_at(before, here, after) >= radius {
                continue;
            }
            let come = unit_of((here.0 - before.0, here.1 - before.1));
            let go = unit_of((after.0 - here.0, after.1 - here.1));
            let cross = come.0 * go.1 - come.1 * go.0;
            // the interior angle of the corner: the turn is `φ`, the opening `180° − φ`
            let sin = cross.abs();
            let cos = -(come.0 * go.0 + come.1 * go.1);
            // a bend of many small turns is the bend rows' (the offset of a smooth arc folds only past its radius)
            if sin <= f64::MIN_POSITIVE || cos < -MIN_CORNER_DOT {
                continue;
            }
            // a left turn has its inside on the left, where an offset is positive
            let inside = if cross > 0.0 { 1.0 } else { -1.0 };
            let Some(&here_along) = walk.along_m.get(k) else {
                continue;
            };
            let leg = |range: std::ops::Range<usize>| -> Vec<(usize, f64)> {
                range
                    .filter_map(|j| {
                        let along = walk.along_m.get(j).copied()?;
                        let d = (along - here_along).abs();
                        let id = id_at(moves.unknown, index, j)?;
                        (d <= CORNER_LEG_M).then_some((id, d))
                    })
                    .collect()
            };
            let first = leg(0..k + 1);
            let second = leg(k..walk.at.len());
            for &(id_a, d_a) in &first {
                for &(id_b, d_b) in &second {
                    if id_a == id_b {
                        // the corner's own sample is both legs: its offset meets both bounds at once
                        let along_a = CORNER_RAMP * sin * (d_a + super::STEP_M);
                        problem.rows.push(Row {
                            terms: vec![(id_a, inside * (1.0 + cos))],
                            lo: f64::NEG_INFINITY,
                            hi: along_a,
                        });
                        continue;
                    }
                    // the meeting point along the first leg, and along the second
                    problem.rows.push(Row {
                        terms: vec![(id_b, inside), (id_a, inside * cos)],
                        lo: f64::NEG_INFINITY,
                        hi: CORNER_RAMP * sin * (d_a + super::STEP_M),
                    });
                    problem.rows.push(Row {
                        terms: vec![(id_a, inside), (id_b, inside * cos)],
                        lo: f64::NEG_INFINITY,
                        hi: CORNER_RAMP * sin * (d_b + super::STEP_M),
                    });
                }
            }
        }
    }
}

/// One bend row across each node, for each pair of its arms (spec 5.3): the discrete curvature of the line
/// that runs in along one arm and out along the other stays within the tighter of the two arms' bends wherever the drawn line
/// was within it, as [`bend_rows`] holds a line inside one member. What moves with the node translates, so the row matters
/// where a neighbour of the node is not of its piece — an arm too short to have samples of its own. Like those, the bounds
/// take the drawn line as it is, and no row can make a group unmeetable.
///
/// The second list is of the nodes that stay. There the arms move and the node does not: the two halves of a road that both
/// give way to the same side leave the node as the two sides of a V, and the row holds them back ([`unfolded`]). It is for
/// roads that run on through the node ([`RUNS_ON_COS`]) only: a side road may turn as it needs, at a crossing of two roads
/// the one held back would bend the other, a track keeps its own limits ([`slope_rows`]), and a stream may turn at a node.
fn node_bend_rows(
    members: &[Member],
    moves: &Moves<'_>,
    nodes: &BTreeMap<i64, Node>,
) -> (Vec<Row>, Vec<AtRest>) {
    let (mut moving, mut at_rest) = (Vec::new(), Vec::new());
    for node in nodes.values() {
        for (i, &(first, first_end)) in node.arms.iter().enumerate() {
            for &(second, second_end) in node.arms.iter().skip(i + 1) {
                let (Some(a), Some(b)) = (members.get(first), members.get(second)) else {
                    continue;
                };
                if node.moved.is_none() && !(a.kind == Kind::Road && b.kind == Kind::Road) {
                    continue;
                }
                let radius = length_m(a.min_radius_m).max(length_m(b.min_radius_m));
                if radius <= 0.0 {
                    continue;
                }
                let (Some(before_at), Some(after_at)) = (
                    inner_sample(moves.walks, first, first_end),
                    inner_sample(moves.walks, second, second_end),
                ) else {
                    continue;
                };
                let (Some(&before), Some(&after)) = (
                    moves.walks.get(first).and_then(|w| w.at.get(before_at)),
                    moves.walks.get(second).and_then(|w| w.at.get(after_at)),
                ) else {
                    continue;
                };
                let here = node.at;
                let radius = radius.min(radius_at(before, here, after)).max(MIN_BEND_M);
                let s1 = dist(before, here);
                let s2 = dist(after, here);
                if s1 <= 0.0 || s2 <= 0.0 {
                    continue;
                }
                let onward = (here.0 - before.0) * (after.0 - here.0)
                    + (here.1 - before.1) * (after.1 - here.1);
                if node.moved.is_none() && (node.arms.len() > 3 || onward < RUNS_ON_COS * s1 * s2) {
                    continue;
                }
                let normal = left_normal(&[before, here, after], 1);
                let mut terms = moves.terms(first, before_at, normal, s2);
                if let Some((dx, dy)) = node.moved {
                    terms.push((dx, -(s1 + s2) * normal.0));
                    terms.push((dy, -(s1 + s2) * normal.1));
                }
                terms.extend(moves.terms(second, after_at, normal, s1));
                let terms = merged(terms);
                if terms.is_empty() {
                    continue;
                }
                let own = s2 * (normal.0 * (before.0 - here.0) + normal.1 * (before.1 - here.1))
                    + s1 * (normal.0 * (after.0 - here.0) + normal.1 * (after.1 - here.1));
                let allowed = s1 * s2 * (s1 + s2) / (2.0 * radius);
                let row = Row {
                    terms,
                    lo: (-allowed - own).min(0.0),
                    hi: (allowed - own).max(0.0),
                };
                if node.moved.is_some() {
                    moving.push(row);
                } else {
                    // the bend of two legs that turn by an angle, in the measure of the row
                    let fold = 2.0 * s1 * s2 * RUNS_ON_HALF_TAN;
                    at_rest.push(AtRest { row, own, fold });
                }
            }
        }
    }
    (moving, at_rest)
}

/// The sample next to the node at `end` of a member's line, on the line's inside.
fn inner_sample(walks: &[Walked], member: usize, end: usize) -> Option<usize> {
    let walk = walks.get(member)?;
    if end == 0 {
        (walk.at.len() > 1).then_some(1)
    } else {
        walk.at.len().checked_sub(2)
    }
}

/// Adds the rows spec 5.3 gives a freed railway: its offset moves no more than [`Params::rail_slope_per_m`] per metre along
/// the line, so that a move of it is a long shift and not a step — the curve it makes may not be the train's to take.
fn slope_rows(
    problem: &mut Problem,
    members: &[Member],
    walks: &[Walked],
    unknown: &[Vec<Option<usize>>],
    params: Params,
) {
    let per_m = params.rail_slope_per_m;
    if !(params.rails_free && per_m.is_finite() && per_m > 0.0) {
        return;
    }
    for (index, ((member, walk), _)) in members.iter().zip(walks).zip(unknown).enumerate() {
        if member.kind != Kind::Rail {
            continue;
        }
        for k in 1..walk.at.len() {
            let (Some(&a), Some(&b)) = (walk.at.get(k - 1), walk.at.get(k)) else {
                continue;
            };
            let step = dist(a, b);
            if step <= 0.0 {
                continue;
            }
            let (Some(before), Some(here)) =
                (id_at(unknown, index, k - 1), id_at(unknown, index, k))
            else {
                continue;
            };
            let limit = per_m * step;
            problem.rows.push(Row {
                terms: vec![(before, 1.0), (here, -1.0)],
                lo: -limit,
                hi: limit,
            });
        }
    }
}

/// The solution for a group that was not moved at all: every member keeps its line, and what it lacks is what it lacked.
fn left_as_they_are(
    members: &[Member],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
) -> Solution {
    Solution {
        lines: members.iter().map(|member| member.line.clone()).collect(),
        nodes: BTreeMap::new(),
        moved_m: vec![0.0; members.len()],
        left: conflicts(members, obstacles, ground),
        solved: false,
        unknowns: 0,
    }
}

/// What [`place_nodes`] returns: the new position of every node that moved, the displacement of every posed node, and the
/// position each member's arms end at, with the end of the line each is.
type Placed = (BTreeMap<i64, Pt>, BTreeMap<i64, Pt>, Vec<Vec<(usize, Pt)>>);

/// Where every node that moved went, by how much (zero where it moved by less than [`NO_MOVE_M`]), and which arm's end takes
/// it: the position each arm of a node that was posed ends at.
fn place_nodes(members: usize, nodes: &BTreeMap<i64, Node>, x: &[f64]) -> Placed {
    let mut placed: BTreeMap<i64, Pt> = BTreeMap::new();
    let mut shift_of: BTreeMap<i64, Pt> = BTreeMap::new();
    let mut ends_of: Vec<Vec<(usize, Pt)>> = vec![Vec::new(); members];
    for (id, node) in nodes {
        let Some((moved_x, moved_y)) = node.moved else {
            continue;
        };
        let (Some(&dx), Some(&dy)) = (x.get(moved_x), x.get(moved_y)) else {
            continue;
        };
        let d = if dx.is_finite()
            && dy.is_finite()
            && dist(node.at, (node.at.0 + dx, node.at.1 + dy)) >= NO_MOVE_M
        {
            (dx, dy)
        } else {
            (0.0, 0.0)
        };
        let at = (node.at.0 + d.0, node.at.1 + d.1);
        if d != (0.0, 0.0) {
            placed.insert(*id, at);
        }
        shift_of.insert(*id, d);
        for &(index, end) in &node.arms {
            if let Some(slot) = ends_of.get_mut(index) {
                slot.push((end, at));
            }
        }
    }
    (placed, shift_of, ends_of)
}

/// What the solve made of the offsets it was given: each member's line moved by its samples' offsets, the samples that move
/// with a node by the node's displacement exactly, the lines cut at their nodes, the furthest move, the new position of every
/// node that moved, and where the moved lines are still short.
///
/// Every arm of a node ends at one point: the node's new position where it moved, and where it stood where the node moved by
/// less than [`NO_MOVE_M`] (the arms are then still cut at it, since a member that moved elsewhere ends exactly there).
#[expect(
    clippy::too_many_arguments,
    reason = "the members and their walks, the moves and what moves with a node, the free samples, the nodes, the solved offsets and what the moved lines are measured against: one set of the solve's own inputs, none of them a thing of its own"
)]
fn finish(
    members: &[Member],
    walks: &[Walked],
    moves: &Moves<'_>,
    rigid_node: &[Vec<Option<i64>>],
    free: &[Vec<bool>],
    nodes: &BTreeMap<i64, Node>,
    x: &[f64],
    obstacles: &[Obstacle],
    ground: Option<&Ground<'_>>,
) -> Solution {
    let (placed, shift_of, ends_of) = place_nodes(members.len(), nodes, x);
    let mut lines: Vec<Vec<Pt>> = Vec::with_capacity(members.len());
    let mut moved_m: Vec<f64> = Vec::with_capacity(members.len());
    for (index, ((member, walk), (ids, may))) in members
        .iter()
        .zip(walks)
        .zip(moves.unknown.iter().zip(free))
        .enumerate()
    {
        let stiff: &[Option<i64>] = rigid_node.get(index).map_or(&[], Vec::as_slice);
        if ids.iter().all(Option::is_none) && stiff.iter().all(Option::is_none) {
            lines.push(member.line.clone());
            moved_m.push(0.0);
            continue;
        }
        // the move of each sample: the node's displacement where it moves with a node, its offset along its normal where it
        // has one
        let shift: Vec<Pt> = ids
            .iter()
            .zip(walk.normal.iter().zip(may))
            .enumerate()
            .map(|(k, (id, (normal, here)))| {
                if let Some(d) = stiff
                    .get(k)
                    .copied()
                    .flatten()
                    .and_then(|node| shift_of.get(&node))
                {
                    return *d;
                }
                let Some(id) = id else {
                    return (0.0, 0.0);
                };
                let value = x.get(*id).copied().unwrap_or(0.0);
                // a sample that may not move is exactly zero, whatever the solver's tolerance left there
                if !(*here && value.is_finite()) {
                    return (0.0, 0.0);
                }
                let tangent = (normal.1, -normal.0);
                moves.slides_at(index, k).iter().fold(
                    (value * normal.0, value * normal.1),
                    |sum, slide| {
                        let d = shift_of.get(&slide.node).copied().unwrap_or((0.0, 0.0));
                        let along = slide.weight * (d.0 * tangent.0 + d.1 * tangent.1);
                        (sum.0 + along * tangent.0, sum.1 + along * tangent.1)
                    },
                )
            })
            .collect();
        let furthest = shift
            .iter()
            .fold(0.0_f64, |furthest, o| furthest.max(o.0.hypot(o.1)));
        if furthest < NO_MOVE_M {
            lines.push(member.line.clone());
            moved_m.push(0.0);
            continue;
        }
        let mut points: Vec<Pt> = walk
            .at
            .iter()
            .zip(&shift)
            .map(|(at, o)| (at.0 + o.0, at.1 + o.1))
            .collect();
        let ends: &[(usize, Pt)] = ends_of.get(index).map_or(&[], Vec::as_slice);
        let mut gone: BTreeSet<usize> = BTreeSet::new();
        for &(end, at) in ends {
            gone.extend(cut_at(&mut points, walk, stiff, end, at));
        }
        let points: Vec<Pt> = points
            .into_iter()
            .enumerate()
            .filter(|(k, _)| !gone.contains(k))
            .map(|(_, p)| p)
            .collect();
        lines.push(simplify_line(&points, SIMPLIFY_M));
        moved_m.push(furthest);
    }
    let as_moved: Vec<Member> = members
        .iter()
        .zip(&lines)
        .map(|(member, line)| Member {
            line: line.clone(),
            ..member.clone()
        })
        .collect();
    Solution {
        left: conflicts(&as_moved, obstacles, ground),
        lines,
        nodes: placed,
        moved_m,
        solved: true,
        unknowns: 0,
    }
}

/// Cuts the moved line of `walk` at the node whose `end` it is, which stands at `at` (spec 5.4).
///
/// The samples that move with the node (`rigid`) went by the node's displacement, so the node is where the line ends. A
/// node that slides along its arm makes the arm longer or shorter: the free samples after the stretch that the slide carried
/// to or past the end of the stretch go (their indices are returned), so that the arm leaves it straight on and does not fold
/// back, and the line ends exactly at the node — not within [`SIMPLIFY_M`] of it, which is what the simplification alone would
/// leave.
fn cut_at(
    points: &mut [Pt],
    walk: &Walked,
    rigid: &[Option<i64>],
    end: usize,
    at: Pt,
) -> Vec<usize> {
    let last = points.len().saturating_sub(1);
    let sample = end_sample(walk, end).min(last);
    let normal = walk.normal.get(sample).copied().unwrap_or((0.0, 0.0));
    // the way the line leaves the node into the arm
    let direction = (normal.1, -normal.0);
    let into = if end == 0 {
        direction
    } else {
        (-direction.0, -direction.1)
    };
    if let Some(p) = points.get_mut(sample) {
        *p = at;
    }
    if into == (0.0, 0.0) {
        return Vec::new();
    }
    let me = rigid.get(sample).copied().flatten();
    let step = |k: usize| if end == 0 { k + 1 } else { k.wrapping_sub(1) };
    // how far into the arm the stretch that moves with the node reaches, along the way the arm leaves it
    let along = |p: Pt| (p.0 - at.0) * into.0 + (p.1 - at.1) * into.1;
    let mut k = step(sample);
    let mut reach = 0.0_f64;
    while me.is_some() && k <= last && rigid.get(k).copied().flatten() == me {
        reach = reach.max(points.get(k).map_or(0.0, |p| along(*p)));
        k = step(k);
    }
    // the free samples the slide took into the stretch or past it
    let mut drop: Vec<usize> = Vec::new();
    while k <= last
        && k != 0
        && k != last
        && rigid.get(k).copied().flatten().is_none()
        && points
            .get(k)
            .is_some_and(|p| along(*p) <= reach + AT_NODE_M)
    {
        drop.push(k);
        k = step(k);
    }
    drop
}
