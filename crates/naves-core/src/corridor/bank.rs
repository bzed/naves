// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The earthwork between two members (spec 6): the ties that bring their heights together where the slope between them
//! has no room, and the strips that shape the ground from one edge to the other.
//!
//! [`bank_ties`] is spec 6.2. Two members that run side by side may differ in height by no more than the slope between
//! them takes — the fill slope of the higher side down to the lower edge, the cut slope of the lower side up to the
//! higher one, over the gap their edges leave once the two margins are taken out. Where the room is short, the ground
//! cannot take the difference and the heights come together instead. **A railway's height is never pulled toward a
//! road** (the maintainer's decision, in both height solves): the rail is solved first, without any road tie, and a
//! rail–road tie is then posed road-sided ([`road_sided`]): the road's height against the rail's, which is a constant.
//! Only the road's side has unknowns; where it cannot meet the tie, the slack stays and the build says so. A rail–road
//! pair is held by the rail's slopes; a pair of which no member has a slope has no tie, as `slope_room` gives it no
//! room, and a water member has none until the water stage gives bank tops (Tasks 17 and 19).
//!
//! **No tie where a bridge or a tunnel carries one member of the pair over or under the other** (plan Task 16, rulings of
//! fix rounds 1 and 2): a deck is built where it is and its clearance row asks the deck over the line below, so a tie that
//! pulls it to the line's height is no bank at all. What makes a pair grade separated is the bridge's **own** line — the deck
//! itself and, at each of its end nodes, the one arm that carries on straightest through it (its **continuation**, as far as
//! the 25 m approach reaches) — and the bridge named by the hold's `by` crossing the tie's partner. A bridge of one of them
//! over a stream, a side arm at a bridge's end node and a **level** crossing keep their ties, because a road there has to
//! come to the track's height anyway.
//!
//! OpenStreetMap almost always draws a bridge as a way of its own between two ways that carry on, so the tie at the T1 sites
//! of the diagnosis stands on an **approach** stretch that never crosses the other line: the crossing is the bridge's
//! (`hold.by`), and it is the bridge that decides (fix round 2, review N1).
//!
//! [`slope_strips`] is spec 6.3 (ruling R52), for any pair: the ground between the two edges as strips side by side,
//! each no wider than a metre and no more than a quarter of a metre from the next, ranked below both members, so that
//! the terrain between them is one slope and neither of them is cut away.

use std::collections::BTreeMap;

use crate::corridor::{Cause, Hold, Kind, Member, Pt, Side};
use crate::profile::RoadStrip;
use crate::railclear::{CLEARANCE_REACH_M, Neighbour, nearest};
use crate::roadnet::lines_cross_at;

use super::measure::{Sample, Walk, left_of};
use super::solve::HOLD_EPS_M;

/// What a tie holds its second end to: another member's height, or a constant (a bank top, Task 19).
#[derive(Debug, Clone, PartialEq)]
pub enum TieEnd {
    /// The height of the line of this member, where the tie ends on it.
    Member(String),
    /// A height that is given, in metres.
    Fixed(f64),
}

/// Two members side by side whose heights may differ by no more than the slope between them allows:
/// `−below_m ≤ z_a − z_b ≤ above_m`.
#[derive(Debug, Clone, PartialEq)]
pub struct BankTie {
    /// Where the tie's first end sits, on the line of `a`.
    pub at_a: Pt,
    /// The id of the first member: the rail of a rail–road pair, else the member with the lower index.
    pub a: String,
    /// Where the tie's second end sits, on the line of `b`; unused for [`TieEnd::Fixed`].
    pub at_b: Pt,
    /// What the second end is held to.
    pub b: TieEnd,
    /// How far `z_a` may lie below `z_b`, in metres: the cut slope of the lower side over the gap.
    pub below_m: f64,
    /// How far `z_a` may lie above `z_b`, in metres: the fill slope of the higher side over the gap.
    pub above_m: f64,
}

/// A [`BankTie`] the height solve could not keep: the two heights differ by more than the slope between them takes.
#[derive(Debug, Clone, PartialEq)]
pub struct BankExcess {
    /// Where the tie is: the point of its first end.
    pub at: Pt,
    /// The id of the first member.
    pub a: String,
    /// The id of the second member, empty where the tie ends on a constant.
    pub b: String,
    /// Where the second end is: on the track for a tie that holds a road to the height of the rail beside it.
    pub at_b: Pt,
    /// How far the difference `z_a − z_b` is over its band, in metres: positive where `a` stands too high, negative
    /// where it stands too low.
    pub over_m: f64,
}

/// What a `road_rail_conflict` finding says where a road beside a track cannot come to the track's height (spec 6.2):
/// the tie's slack is the earthwork the site would need and the road's own limits do not let it take.
pub const BANK_TIE_CONFLICT: &str = "the road cannot come to the track's height";

/// The finding of a tie the height solve gave up: where it is, which two lines it holds together, and by how much it
/// was over what the slope between them takes.
#[must_use]
pub fn tie_conflict_message(excess: &BankExcess) -> String {
    // a tie to a constant is a road held to the height of the track beside it
    let other = if excess.b.is_empty() {
        format!("the track at ({:.0}, {:.0})", excess.at_b.0, excess.at_b.1)
    } else {
        format!("the line {}", excess.b)
    };
    format!(
        "the line {} and {other} are {:.2} m apart in height at ({:.0}, {:.0}), more than the slope between them \
         allows: {BANK_TIE_CONFLICT}",
        excess.a,
        excess.over_m.abs(),
        excess.at.0,
        excess.at.1
    )
}

/// The way between two ties of one pair of members along the first of them, in metres: a tie every 8 m holds the height
/// of a bench along its whole run.
pub const TIE_STEP_M: f64 = 8.0;

/// The ties of the placed lines: one per neighbour pair every [`TIE_STEP_M`] metres. `a` is the rail of a rail–road
/// pair, else the member with the lower index. `above_m` is the fill slope of the higher side times the gap between the
/// two edges once their margins are taken out, `below_m` the cut slope of the lower side times the same; both at least
/// 0. A rail–road pair uses the rail's fill and cut slopes. The slopes are the ones `slope_room` takes (`a`'s fill
/// slope or else `b`'s cut slope for the higher side, `a`'s cut slope or else `b`'s fill slope for the lower): a pair
/// that has none (two roads) has no tie, and a pair with a water member has none either, since a channel's bed is not
/// its bank top.
///
/// The pairs are the ones the corridor's measurement finds ([`super::neighbours`]), so a crossing, a meet and two
/// stretches of track give no tie. Nothing here depends on a solved height: a tie is made from the lines as they are
/// placed, and each height solve finds the point of its own chain that the tie's end stands for.
#[must_use]
pub fn bank_ties(members: &[Member]) -> Vec<BankTie> {
    let walks: Vec<Walk> = members
        .iter()
        .map(|member| Walk::of(&member.line))
        .collect();
    let mut out: Vec<BankTie> = Vec::new();
    let mut placed: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    // the member each id names, so that a hold's `by` is resolved to the line of the bridge it names
    let by_id: BTreeMap<&str, usize> = members
        .iter()
        .enumerate()
        .map(|(index, member)| (member.id.as_str(), index))
        .collect();
    // whether the bridge named by a hold crosses the partner of a tie, worked out once per (bridge, partner)
    let mut carried: BTreeMap<(usize, usize), bool> = BTreeMap::new();
    for (i, k, j, m) in super::neighbours(members) {
        let (Some(first), Some(second)) = (members.get(i), members.get(j)) else {
            continue;
        };
        // no bank top to tie to before the water stage (spec 6.2, Tasks 17 and 19): a channel's tie would be to its bed
        if first.kind == Kind::Water || second.kind == Kind::Water {
            continue;
        }
        let (Some(walk_first), Some(walk_second)) = (walks.get(i), walks.get(j)) else {
            continue;
        };
        let (Some(here), Some(there)) = (walk_first.samples.get(k), walk_second.samples.get(m))
        else {
            continue;
        };
        // where a bridge or a tunnel carries one of the two over or under the other, the clearance of that crossing sets
        // the heights and no tie pulls the deck to the line below it (plan Task 16)
        if carried_over(members, &by_id, &mut carried, i, here.along_m, j)
            || carried_over(members, &by_id, &mut carried, j, there.along_m, i)
        {
            continue;
        }
        // one tie every TIE_STEP_M along the pair, the first one kept
        if placed
            .get(&(i, j))
            .is_some_and(|before| here.along_m - before < TIE_STEP_M)
        {
            continue;
        }
        placed.insert((i, j), here.along_m);
        // the rail of a rail-road pair comes first, so that its slopes are the pair's
        let (a, at_a, b, at_b) = if first.kind == Kind::Road && second.kind == Kind::Rail {
            (second, there, first, here)
        } else {
            (first, here, second, there)
        };
        // the slopes `slope_room` takes; a pair with no slope has no room to give, and no tie
        let (Some(fill), Some(cut)) = (
            a.fill_slope.or(b.cut_slope).filter(|s| s.is_finite()),
            a.cut_slope.or(b.fill_slope).filter(|s| s.is_finite()),
        ) else {
            continue;
        };
        let gap = gap_between(a, at_a, b, at_b);
        out.push(BankTie {
            at_a: at_a.at,
            a: a.id.clone(),
            at_b: at_b.at,
            b: TieEnd::Member(b.id.clone()),
            below_m: (cut * gap).max(0.0),
            above_m: (fill * gap).max(0.0),
        });
    }
    out
}

/// How far a tie's end may lie from the joint it is snapped to, in metres: half of [`TIE_STEP_M`]. A tie holds the
/// height of a bench along its run, one every 8 m, so a joint further than that stands for another place on the run
/// (or for another stretch: the part of a stretch after a bridge span has an id of its own). Both height solves drop an
/// end that has no joint this near.
pub const TIE_SNAP_M: f64 = TIE_STEP_M / 2.0;

/// The candidate nearest to `at` within [`TIE_SNAP_M`] (the first of two equally near), the snapping of a tie end that
/// both height solves share.
pub fn snap_to<T>(at: Pt, candidates: impl IntoIterator<Item = (Pt, T)>) -> Option<(Pt, T)> {
    let mut best: Option<(f64, Pt, T)> = None;
    for (point, tag) in candidates {
        let apart = (point.0 - at.0).hypot(point.1 - at.1);
        if apart <= TIE_SNAP_M && best.as_ref().is_none_or(|(least, _, _)| apart < *least) {
            best = Some((apart, point, tag));
        }
    }
    best.map(|(_, point, tag)| (point, tag))
}

/// The ties as the two height solves take them (the maintainer's decision: a railway's height is never pulled toward
/// a road): a tie of a railway and a road becomes the road's height against the track's, a constant.
///
/// `is_rail` says whether the member of an id is a railway; `rail_height` is the solved height of the track of an id at a
/// point, taken from the rail solved first, without the road (`None` where it has none). The rail's end of a tie
/// (`at_a`, the rail's side) gives the constant; `above_m` and `below_m` swap, since `z_road − z_rail` has the opposite
/// sign of `z_rail − z_road`. A tie of two railways, and one of a railway that has no height, is dropped: no tie may
/// have a railway for an unknown. Ties of two roads, and the ties that end on a constant already, stay as they are.
#[must_use]
pub fn road_sided(
    banks: &[BankTie],
    is_rail: &dyn Fn(&str) -> bool,
    rail_height: &dyn Fn(&str, Pt) -> Option<f64>,
) -> Vec<BankTie> {
    banks
        .iter()
        .filter_map(|tie| {
            let a_rail = is_rail(&tie.a);
            match &tie.b {
                TieEnd::Fixed(_) => (!a_rail).then(|| tie.clone()),
                TieEnd::Member(b) => match (a_rail, is_rail(b)) {
                    (false, false) => Some(tie.clone()),
                    (true, false) => Some(BankTie {
                        at_a: tie.at_b,
                        a: b.clone(),
                        at_b: tie.at_a,
                        b: TieEnd::Fixed(rail_height(&tie.a, tie.at_a)?),
                        below_m: tie.above_m,
                        above_m: tie.below_m,
                    }),
                    (false, true) => Some(BankTie {
                        at_a: tie.at_a,
                        a: tie.a.clone(),
                        at_b: tie.at_b,
                        b: TieEnd::Fixed(rail_height(b, tie.at_b)?),
                        below_m: tie.below_m,
                        above_m: tie.above_m,
                    }),
                    (true, true) => None,
                },
            }
        })
        .collect()
}

/// Whether the member `mine` is carried over or under its partner `partner` at the tie's place (plan Task 16, rulings of
/// fix rounds 1 and 2).
///
/// It is, where one of these holds of `mine` covers the tie's sample:
///
/// - a [`Cause::Bridge`] or [`Cause::Tunnel`] hold whose `by` names **this** member (it is the bridge itself), or
/// - such a hold whose `by` names another member, and `mine` is the arm that carries on straightest through one of that
///   bridge's end nodes ([`continues`]) — the bridge's own line, not any arm that happens to end there,
///
/// **and** the bridge the hold names crosses the partner: the line of the bridge, not the tie's own pair, is what passes
/// over or under it. OpenStreetMap draws a bridge as a way of its own, so the tie at its approach almost never crosses the
/// other line itself — the bridge does (review N1 of fix round 2).
///
/// A hold that names this member itself, or no member of the build (a report's hold, a fixture's), is the member's own
/// bridge, and then the pair has to cross **on the deck the hold covers**: a bridge of one of the lines over a stream, and
/// a hold that stops short of the crossing, carry nothing over the other line and the tie stays. A side arm at a bridge's
/// end node and a level crossing keep their ties for the same reason.
fn carried_over(
    members: &[Member],
    by_id: &BTreeMap<&str, usize>,
    carried: &mut BTreeMap<(usize, usize), bool>,
    mine: usize,
    along_m: f64,
    partner: usize,
) -> bool {
    let (Some(member), Some(other)) = (members.get(mine), members.get(partner)) else {
        return false;
    };
    for hold in member
        .holds
        .iter()
        .filter(|hold| matches!(hold.cause, Cause::Bridge | Cause::Tunnel))
        .filter(|hold| hold.from_m - HOLD_EPS_M <= along_m && along_m <= hold.to_m + HOLD_EPS_M)
    {
        match by_id.get(hold.by.as_str()).copied() {
            // a hold that names another member: that line is the bridge, and this member has to be the arm that carries
            // on through one of its end nodes
            Some(bridge) if bridge != mine => {
                let crosses = *carried.entry((bridge, partner)).or_insert_with(|| {
                    members.get(bridge).is_some_and(|carrier| {
                        !lines_cross_at(&carrier.line, &other.line).is_empty()
                    })
                });
                if crosses && continues(members, mine, bridge) {
                    return true;
                }
            }
            // the member's own bridge, named by itself or by a name the build does not have: the pair has to cross on the
            // deck the hold covers, and a hold that stops short of the crossing carries nothing
            _ => {
                if crosses_within(member, other, hold) {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether the lines of `mine` and `partner` cross at a place on `mine` that the bridge `hold` covers: the deck that carries
/// one over the other there. A hold that stops short of the crossing carries nothing over the other line.
fn crosses_within(mine: &Member, partner: &Member, hold: &Hold) -> bool {
    lines_cross_at(&mine.line, &partner.line).iter().any(|at| {
        let along = crate::rail::along_line(&mine.line, *at);
        hold.from_m - HOLD_EPS_M <= along && along <= hold.to_m + HOLD_EPS_M
    })
}

/// Whether the member `arm` is the arm that carries on straightest through the member `bridge`, at one of the bridge's end
/// nodes (plan Task 16, ruling of fix round 2): the arm has to end at that node, and no other arm there may turn less.
///
/// That is what "the approaches of its own way" means for a bridge that OpenStreetMap draws as a way of its own: the line
/// that continues through it. A side arm at the same node — a junction at the bridge's foot — turns more and is no
/// continuation, so the ties of its own approach stay.
fn continues(members: &[Member], arm: usize, bridge: usize) -> bool {
    let (Some(the_arm), Some(the_bridge)) = (members.get(arm), members.get(bridge)) else {
        return false;
    };
    for node in the_bridge.nodes {
        if node == crate::roadnet::NO_NODE || !the_arm.nodes.contains(&node) {
            continue;
        }
        let (Some(out_of_bridge), Some(out_of_arm)) = (
            outward(&the_bridge.line, the_bridge.nodes[0] == node),
            outward(&the_arm.line, the_arm.nodes[0] == node),
        ) else {
            continue;
        };
        let mine = turn(out_of_bridge, out_of_arm);
        // every other arm at that node, the bridge and this arm left out
        let straighter = members
            .iter()
            .enumerate()
            .filter(|(index, other)| {
                *index != arm && *index != bridge && other.nodes.contains(&node)
            })
            .filter_map(|(_, other)| {
                outward(&other.line, other.nodes[0] == node).map(|out| turn(out_of_bridge, out))
            })
            .any(|theirs| theirs + 1e-9 < mine);
        if !straighter {
            return true;
        }
    }
    false
}

/// The direction `line` leaves the node `node` in, as a unit vector pointing away from it: the direction of its first
/// segment where the node is its start, of its last one where the node is its end. `None` for a line of fewer than two
/// points or one that does not end at `node`.
fn outward(line: &[Pt], from_start: bool) -> Option<(f64, f64)> {
    let (from, to) = if from_start {
        let [from, to] = *line.windows(2).next()? else {
            return None;
        };
        (from, to)
    } else {
        let [from, to] = *line.windows(2).last()? else {
            return None;
        };
        (to, from)
    };
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    (length > 0.0).then(|| (dx / length, dy / length))
}

/// How far two directions are from being one straight line through the node they leave, in radians: 0 where they leave it
/// in opposite directions (the line carries straight on), π where they leave it the same way (a dead end doubled back).
fn turn(there: (f64, f64), back: (f64, f64)) -> f64 {
    let cross = there.0 * back.1 - there.1 * back.0;
    let dot = there.0 * back.0 + there.1 * back.1;
    std::f64::consts::PI - cross.atan2(dot).abs()
}

/// The distance between the edges of `a` at `at_a` and `b` at `at_b`, less the two margins: how much ground the slope
/// between them has to take, in metres. Never negative: two members whose verges overlap have no slope between them.
fn gap_between(a: &Member, at_a: &Sample, b: &Member, at_b: &Sample) -> f64 {
    let (side_a, side_b) = if left_of(at_a.dir, at_a.at, at_b.at) {
        (Side::Left, Side::Right)
    } else {
        (Side::Right, Side::Left)
    };
    let apart = (at_a.at.0 - at_b.at.0).hypot(at_a.at.1 - at_b.at.1);
    let edges = apart - a.half_at(at_a.along_m, side_a) - b.half_at(at_b.along_m, side_b);
    (edges - a.margin_m - b.margin_m).max(0.0)
}

/// The widest a run of the ground between two members is cut into, in metres: one strip of [`slope_strips`] for each.
const EARTHWORK_STRIP_M: f64 = 1.0;

/// The most a strip of [`slope_strips`] stands above or below the next one, in metres: below the conform's conflict
/// tolerance, so that two strips that touch are no clash.
const EARTHWORK_STEP_M: f64 = 0.25;

/// The most the line from one member to the other may lean from the first's normal for the second to run beside it
/// (sine of 25 degrees): near a crossing the second's nearest point lies along the first, and the ground there is the
/// crossing's.
const BESIDE_SINE: f64 = 0.42;

/// The ground between `a`'s line and the members of `b_lines` that run beside it, as strips the terrain is shaped to
/// (ruling R52, spec 6.3, for any pair of members). `a` is the solved line of the member the ground is measured from
/// (its points with their heights), `a_half` half its width, `b_lines` the members beside it and `b_height` the solved
/// height of the member `i` at a point of its line, `None` where it has none.
///
/// Where a member's edge lies between `a_half` and [`CLEARANCE_REACH_M`] from `a`'s line, square to it, the ground from
/// the one edge to the other becomes one slope from `a`'s height to the other's: strips side by side along the run,
/// each at the height of its place on that slope, no wider than a metre and no more than a quarter of a metre above the
/// next. They lie inside neither member, so neither is cut away (the conform gives a place inside a strip's width to
/// that strip, before any shoulder ring); their rank is the lowest. The slope is within the cut or fill limit of the
/// two where they have their room; where they have not, what is short is reported by the build.
#[must_use]
pub fn slope_strips(
    a: &[(f64, f64, f64)],
    a_half: f64,
    b_lines: &[Neighbour],
    b_height: &dyn Fn(usize, Pt) -> Option<f64>,
) -> Vec<RoadStrip> {
    let samples = profile_samples(a);
    let beside: Vec<Option<Beside>> = (0..samples.len())
        .map(|j| beside_at(&samples, j, a_half, b_lines, b_height))
        .collect();
    let mut out = Vec::new();
    let mut k = 0;
    while k < beside.len() {
        let Some(road) = beside.get(k).copied().flatten().map(|b| b.member) else {
            k += 1;
            continue;
        };
        let end = (k..beside.len())
            .find(|&j| {
                beside
                    .get(j)
                    .copied()
                    .flatten()
                    .is_none_or(|b| b.member != road)
            })
            .unwrap_or(beside.len());
        let run: Vec<((f64, f64, f64), Beside)> = (k..end)
            .filter_map(|j| Some((*samples.get(j)?, beside.get(j).copied().flatten()?)))
            .collect();
        k = end;
        if run.len() >= 2 {
            out.extend(run_strips(&run, a_half));
        }
    }
    out
}

/// A sample of `a`'s line with a member of `b_lines` beside it ([`slope_strips`]).
#[derive(Debug, Clone, Copy)]
struct Beside {
    /// The index of the member in `b_lines`.
    member: usize,
    /// The way from `a`'s line to the other's (a unit vector).
    dir: Pt,
    /// The distance from `a`'s centre to the other's edge, in metres.
    edge: f64,
    /// The height of `a`'s profile.
    own: f64,
    /// The height of the other member.
    surface: f64,
}

/// `a` with a point every 2 m at most, the heights between its points interpolated.
fn profile_samples(a: &[(f64, f64, f64)]) -> Vec<(f64, f64, f64)> {
    let mut samples: Vec<(f64, f64, f64)> = Vec::new();
    for w in a.windows(2) {
        let [from, to] = w else { continue };
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        let n = (length / 2.0).ceil().clamp(1.0, 1.0e5);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a step count clamped to a sane range above"
        )]
        let n = n as u32;
        for k in 0..n {
            let t = f64::from(k) / f64::from(n);
            samples.push((
                from.0 + t * (to.0 - from.0),
                from.1 + t * (to.1 - from.1),
                from.2 + t * (to.2 - from.2),
            ));
        }
    }
    if let Some(last) = a.last() {
        samples.push(*last);
    }
    samples
}

/// The member of `b_lines` nearest beside sample `j` of `samples`: its edge between `a_half` and [`CLEARANCE_REACH_M`]
/// from `a`'s line, square to it within [`BESIDE_SINE`], with a solved height.
fn beside_at(
    samples: &[(f64, f64, f64)],
    j: usize,
    a_half: f64,
    b_lines: &[Neighbour],
    b_height: &dyn Fn(usize, Pt) -> Option<f64>,
) -> Option<Beside> {
    let p = samples.get(j)?;
    let before = samples.get(j.saturating_sub(1))?;
    let after = samples.get((j + 1).min(samples.len().saturating_sub(1)))?;
    let (ax, ay) = (after.0 - before.0, after.1 - before.1);
    let along = ax.hypot(ay);
    if along <= 1e-9 {
        return None;
    }
    let mut best: Option<Beside> = None;
    for (i, line) in b_lines.iter().enumerate() {
        let Some((q, d)) = nearest((p.0, p.1), &line.line) else {
            continue;
        };
        let edge = d - line.half_width;
        if d <= 1e-9 || edge <= a_half + 0.5 || edge > CLEARANCE_REACH_M {
            continue;
        }
        let dir = ((q.0 - p.0) / d, (q.1 - p.1) / d);
        if ((dir.0 * ax + dir.1 * ay) / along).abs() > BESIDE_SINE
            || best.is_some_and(|b| b.edge <= edge)
        {
            continue;
        }
        if let Some(surface) = b_height(i, q) {
            best = Some(Beside {
                member: i,
                dir,
                edge,
                own: p.2,
                surface,
            });
        }
    }
    best
}

/// The strips of one run of samples beside one member ([`slope_strips`]).
fn run_strips(run: &[((f64, f64, f64), Beside)], a_half: f64) -> Vec<RoadStrip> {
    let gap_min = run
        .iter()
        .map(|r| r.1.edge - a_half)
        .fold(f64::INFINITY, f64::min);
    let gap_max = run.iter().map(|r| r.1.edge - a_half).fold(0.0, f64::max);
    let rise_max = run
        .iter()
        .map(|r| (r.1.surface - r.1.own).abs())
        .fold(0.0, f64::max);
    let count = (gap_max / EARTHWORK_STRIP_M)
        .ceil()
        .max((rise_max / EARTHWORK_STEP_M).ceil())
        .clamp(1.0, 64.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a strip count clamped to 1..=64 above"
    )]
    let count = count as u32;
    let width = f64::from(count);
    let half_width = (gap_min / width / 2.0 - 0.01).max(0.05);
    (0..count)
        .map(|n| {
            let f = (f64::from(n) + 0.5) / width;
            let joints: Vec<(f64, f64, f64)> = run
                .iter()
                .map(|(p, b)| {
                    let off = a_half + f * (b.edge - a_half);
                    (
                        p.0 + b.dir.0 * off,
                        p.1 + b.dir.1 * off,
                        b.own + f * (b.surface - b.own),
                    )
                })
                .collect();
            RoadStrip {
                slots: vec![0; joints.len().saturating_sub(1)],
                joints,
                bridge: Vec::new(),
                junction: Vec::new(),
                side_slope: Vec::new(),
                half_width,
                rank: 0,
            }
        })
        .collect()
}
