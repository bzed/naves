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
//! room. A water member gives none here: a road beside water has its ties from [`water_bank_ties`], made with the bank
//! tops of the water stage, and a track is never tied to water (its heights are constants, other lines give way).
//!
//! **No tie where a bridge or a tunnel carries one member of the pair over or under the other** (plan Task 16, rulings of
//! fix rounds 1 to 3): a deck is built where it is and its clearance row asks the deck over the line below, so a tie that
//! pulls it to the line's height is no bank at all. What makes a pair grade separated is the bridge's **own** line — the deck
//! itself and, at each of its end nodes, the one arm that carries on straightest through it (its **continuation**, as far as
//! the 25 m approach reaches) — and the bridge named by the hold's `by` crossing the tie's partner. The line below has the
//! same split as the bridge: the stretch the bridge crosses plus, at an end node within the crossing's reach, the arm that
//! carries it on (ruling of fix round 3, review R2-1), because OpenStreetMap splits the line under a deck as readily as the
//! deck itself. A bridge of one of them over a stream, a side arm at a bridge's end node and a **level** crossing keep their
//! ties, because a road there has to come to the track's height anyway.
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
use crate::water::beds::WATER_TIE_ABOVE_M;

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
    /// Whether the constant end of the tie is the **water**'s bank top rather than a line's height (water plan Task 5,
    /// corridor plan Task 19). A road or a track the solve cannot hold at or above it stands in water, so its excess is
    /// the water's finding and the message says so ([`BankExcess::water`]).
    pub water: bool,
    /// Whether the tie gives way to every limit of the road: the band of a road beside water (plan Task 19), which is never
    /// worth a grade or a bend. A tie that is not soft holds as firm as a level crossing's.
    pub soft: bool,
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
    /// Whether the tie holds the line above the water's bank top ([`BankTie::water`]): the line then stands in water, and
    /// the finding is the water's, not the corridor's.
    pub water: bool,
    /// Whether it is the soft band of a road beside water ([`BankTie::soft`]).
    pub soft: bool,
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
    // the members by id and by node, so that a hold's `by` and the line below a bridge are both found
    let lines = Lines::of(members);
    // the places two lines cross, worked out once per pair
    let mut crossings: BTreeMap<(usize, usize), Vec<Pt>> = BTreeMap::new();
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
        let first_end = End {
            member: i,
            at: here.at,
            along_m: here.along_m,
        };
        let second_end = End {
            member: j,
            at: there.at,
            along_m: there.along_m,
        };
        if lines.carried_over(&mut crossings, first_end, second_end)
            || lines.carried_over(&mut crossings, second_end, first_end)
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
            water: false,
            soft: false,
        });
    }
    out
}

/// How far a track may lie under the bank top beside it before the build tells it, in metres. A road is told only where
/// it lies under the water's surface (plan Task 19).
pub const WATER_UNDER_TOLD_M: f64 = 0.25;
/// How far a road may stand over what the slope to the bank takes before the build tells it, in metres: a road that hangs
/// a little over its bank is no defect.
pub const WATER_HANG_TOLD_M: f64 = 2.0;
/// As [`WATER_HANG_TOLD_M`], for a track.
pub const RAIL_HANG_TOLD_M: f64 = 1.0;

/// A line beside water at one of its samples ([`water_bands`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterBand {
    /// The member, as an index of the members handed in.
    pub member: usize,
    /// The sample's place on the member's line.
    pub at: Pt,
    /// How far along the member's line the sample lies, in metres.
    pub along_m: f64,
    /// The highest bank top of the reaches beside it: the line is not to lie below it.
    pub floor: f64,
    /// The highest the line may stand: the lowest bank top plus what the bank's slope takes over the gap, never below
    /// [`WaterBand::floor`].
    pub ceiling: f64,
}

/// Where the members of `members` of the kind `kind` run beside a reach ([`super::neighbours`]): for each sample of one
/// that has a neighbour of water, the band its height should keep to. `bank_top` gives a reach's bank top by its id and
/// the way along it in metres. A road sample under a [`Cause::Bridge`] hold, the approach of a deck, has an open upper
/// bound, since the deck stands where its clearance wants it. Trackbeds and culverts are no partners. The bands are in
/// the order of the members and their samples.
#[must_use]
pub fn water_bands(
    members: &[Member],
    kind: Kind,
    bank_top: &dyn Fn(&str, f64) -> Option<f64>,
) -> Vec<WaterBand> {
    let walks: Vec<Walk> = members
        .iter()
        .map(|member| Walk::of(&member.line))
        .collect();
    let mut bands: BTreeMap<(usize, usize), WaterBand> = BTreeMap::new();
    for (i, k, j, m) in super::neighbours(members) {
        let (line, sample, water, there) = match (members.get(i), members.get(j)) {
            (Some(a), Some(b)) if a.kind == kind && b.kind == Kind::Water => (i, k, j, m),
            (Some(a), Some(b)) if a.kind == Kind::Water && b.kind == kind => (j, m, i, k),
            _ => continue,
        };
        let (Some(member), Some(reach)) = (members.get(line), members.get(water)) else {
            continue;
        };
        if member.trackbed || reach.culvert {
            continue;
        }
        let (Some(here), Some(over)) = (
            walks.get(line).and_then(|w| w.samples.get(sample)),
            walks.get(water).and_then(|w| w.samples.get(there)),
        ) else {
            continue;
        };
        let (Some(top), Some(slope)) = (
            bank_top(&reach.id, over.along_m).filter(|top| top.is_finite()),
            reach.fill_slope.filter(|slope| slope.is_finite()),
        ) else {
            continue;
        };
        let approach = member.holds.iter().any(|hold| {
            hold.cause == Cause::Bridge
                && hold.from_m - HOLD_EPS_M <= here.along_m
                && here.along_m <= hold.to_m + HOLD_EPS_M
        });
        let ceiling = if approach {
            top + WATER_TIE_ABOVE_M
        } else {
            top + (slope * gap_between(member, here, reach, over)).max(0.0)
        };
        let band = bands.entry((line, sample)).or_insert(WaterBand {
            member: line,
            at: here.at,
            along_m: here.along_m,
            floor: top,
            ceiling,
        });
        band.floor = band.floor.max(top);
        band.ceiling = band.ceiling.min(ceiling);
    }
    bands
        .into_values()
        .map(|mut band| {
            band.ceiling = band.ceiling.max(band.floor);
            band
        })
        .collect()
}

/// The water ties of the roads that run beside water (plan Task 19), together with `floors`, the ties the water stage
/// makes itself where a road crosses a reach or runs inside a channel.
///
/// `members` are the roads and the reaches of the water (no railway: a track's heights are constants, the maintainer's
/// rule, so a member that is no road gets no tie). For every neighbour pair of a road and a reach
/// the road is held to the band of [`water_bands`] at that place: at or above the highest bank top beside it (`bank_top`,
/// by the reach's id and the way along it in metres) and at most the bank's slope over the gap above the lowest. A sample
/// `ford` answers for is in a ford and has its own ties. The pair's ties are given one every [`TIE_STEP_M`] metres along
/// the road, and are **soft** ([`BankTie::soft`]): they give way to every limit of the road, and what is left is told.
///
/// Every tie of `floors` is returned too, firm as it is, so a place may have both: where the nearest pair's tie of its road
/// lies within [`TIE_STEP_M`] of a floor tie, that one's floor is raised to the floor tie's, so the two never disagree.
#[must_use]
pub fn water_bank_ties(
    members: &[Member],
    bank_top: &dyn Fn(&str, f64) -> Option<f64>,
    ford: &dyn Fn(Pt) -> bool,
    floors: Vec<BankTie>,
) -> Vec<BankTie> {
    // one tie every TIE_STEP_M along each road, the first one kept
    let mut placed: BTreeMap<usize, f64> = BTreeMap::new();
    let mut out: Vec<BankTie> = Vec::new();
    // the ties by their road, for the floor ties to find the one of their place
    let mut of_road: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for band in water_bands(members, Kind::Road, bank_top) {
        let road = band.member;
        let Some(member) = members.get(road) else {
            continue;
        };
        if ford(band.at)
            || placed
                .get(&road)
                .is_some_and(|before| band.along_m - before < TIE_STEP_M)
        {
            continue;
        }
        placed.insert(road, band.along_m);
        of_road
            .entry(member.id.as_str())
            .or_default()
            .push(out.len());
        out.push(BankTie {
            at_a: band.at,
            a: member.id.clone(),
            at_b: band.at,
            b: TieEnd::Fixed(band.floor),
            below_m: 0.0,
            above_m: band.ceiling - band.floor,
            water: true,
            soft: true,
        });
    }
    let apart = |a: Pt, b: Pt| (a.0 - b.0).hypot(a.1 - b.1);
    for floor in floors {
        // the ties of a ford hold the road to its bed: they are no floor under an open band and stay
        let TieEnd::Fixed(top) = floor.b else {
            out.push(floor);
            continue;
        };
        let near = (floor.above_m > 0.0)
            .then(|| of_road.get(floor.a.as_str()))
            .flatten()
            .and_then(|ties| {
                ties.iter()
                    .filter_map(|&n| {
                        out.get(n)
                            .map(|tie| (apart(tie.at_a, floor.at_a), n))
                            .filter(|(far, _)| *far <= TIE_STEP_M)
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
            });
        if let Some(tie) = near.and_then(|(_, n)| out.get_mut(n))
            && let TieEnd::Fixed(own) = tie.b
            && top > own
        {
            tie.above_m = (own + tie.above_m - top).max(0.0);
            tie.b = TieEnd::Fixed(top);
        }
        out.push(floor);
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
                        water: tie.water,
                        soft: tie.soft,
                    }),
                    (false, true) => Some(BankTie {
                        at_a: tie.at_a,
                        a: tie.a.clone(),
                        at_b: tie.at_b,
                        b: TieEnd::Fixed(rail_height(b, tie.at_b)?),
                        below_m: tie.below_m,
                        above_m: tie.above_m,
                        water: tie.water,
                        soft: tie.soft,
                    }),
                    (true, true) => None,
                },
            }
        })
        .collect()
}

/// One end of a tie as the rule over a crossing sees it: the member it stands on, where, and how far along that member.
#[derive(Debug, Clone, Copy)]
struct End {
    /// The member the end sits on.
    member: usize,
    /// Where it sits.
    at: Pt,
    /// How far along the member it sits, in metres.
    along_m: f64,
}

/// How far a crossing reaches along the line the bridge crosses and along the arm that carries that line on, in metres: the
/// 25 m that lead up to a bridge ([`crate::reroute::PLAN_BRIDGE_HOLD_M`]), which is the furthest an end node beside a
/// crossing may lie from it and still be the same crossing (plan Task 16, ruling of fix round 3).
const CROSSING_REACH_M: f64 = crate::reroute::PLAN_BRIDGE_HOLD_M;

/// The members of a build, indexed the way the rule over a bridge's crossing needs them: by the id a hold names, and by the
/// node a line ends at.
struct Lines<'a> {
    /// The members themselves, in the order of the build.
    members: &'a [Member],
    /// The member an id names: what a hold's `by` resolves to.
    by_id: BTreeMap<&'a str, usize>,
    /// The members that end at a node.
    at_node: BTreeMap<i64, Vec<usize>>,
}

impl<'a> Lines<'a> {
    /// `members` indexed by id and by node.
    fn of(members: &'a [Member]) -> Lines<'a> {
        let mut at_node: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (index, member) in members.iter().enumerate() {
            for &node in &member.nodes {
                if node != crate::roadnet::NO_NODE {
                    at_node.entry(node).or_default().push(index);
                }
            }
        }
        Lines {
            members,
            by_id: members
                .iter()
                .enumerate()
                .map(|(index, member)| (member.id.as_str(), index))
                .collect(),
            at_node,
        }
    }

    /// The member of `index`, if the build has one.
    fn get(&self, index: usize) -> Option<&'a Member> {
        self.members.get(index)
    }

    /// Whether the member `mine` is carried over or under its partner `partner` at the tie's place (plan Task 16, rulings
    /// of fix rounds 1 to 3).
    ///
    /// It is, where one of these holds of `mine` covers the tie's sample:
    ///
    /// - a [`Cause::Bridge`] or [`Cause::Tunnel`] hold whose `by` names **this** member (it is the bridge itself), or
    /// - such a hold whose `by` names another member, and `mine` is the arm that carries on straightest through one of that
    ///   bridge's end nodes ([`Lines::continuations`]) — the bridge's own line, not any arm that happens to end there,
    ///
    /// **and** the bridge the hold names crosses **the crossed line**, which is the partner's own line plus, where the
    /// partner carries on a line the bridge crosses from an end node within [`CROSSING_REACH_M`] of the crossing, the
    /// partner up to that reach of it. OpenStreetMap draws a bridge as a way of its own, and splits the line under it just
    /// as readily, so neither the tie at the bridge's approach nor the tie against the far half of the line below crosses
    /// anything itself — the bridge does (review N1 of fix round 2, review R2-1 of fix round 3).
    ///
    /// A hold that names this member itself, or no member of the build (a report's hold, a fixture's), is the member's own
    /// bridge, and then the pair has to cross **on the deck the hold covers**: a bridge of one of the lines over a stream,
    /// and a hold that stops short of the crossing, carry nothing over the other line and the tie stays. A side arm at a
    /// bridge's end node and a level crossing keep their ties for the same reason.
    fn carried_over(
        &self,
        crossings: &mut BTreeMap<(usize, usize), Vec<Pt>>,
        mine: End,
        partner: End,
    ) -> bool {
        let Some(member) = self.get(mine.member) else {
            return false;
        };
        for hold in member
            .holds
            .iter()
            .filter(|hold| matches!(hold.cause, Cause::Bridge | Cause::Tunnel))
            .filter(|hold| {
                hold.from_m - HOLD_EPS_M <= mine.along_m && mine.along_m <= hold.to_m + HOLD_EPS_M
            })
        {
            // the bridge: the member the hold names, or this member itself where it names no other — a deck that is drawn
            // as a stretch of its own, and a report's hold
            let (bridge, deck) = match self.by_id.get(hold.by.as_str()).copied() {
                Some(index) if index != mine.member => (index, None),
                _ => (mine.member, Some(hold)),
            };
            // a hold that names another member: this one has to be the arm that carries the bridge on through one of its
            // end nodes
            if bridge != mine.member && self.continuations(mine.member, bridge).is_empty() {
                continue;
            }
            let Some(the_bridge) = self.get(bridge) else {
                continue;
            };
            if self.crosses_the_line(crossings, the_bridge, bridge, partner, deck) {
                return true;
            }
        }
        false
    }

    /// Whether the bridge `the_bridge` (of index `bridge`) crosses the line that carries the partner at the tie's place:
    /// the partner's own line, or the arm the partner carries on from an end node beside the crossing.
    fn crosses_the_line(
        &self,
        crossings: &mut BTreeMap<(usize, usize), Vec<Pt>>,
        the_bridge: &Member,
        bridge: usize,
        partner: End,
        deck: Option<&Hold>,
    ) -> bool {
        // the partner's own line, where the bridge crosses it
        if self
            .crossings(crossings, bridge, partner.member)
            .iter()
            .any(|&at| on_the_deck(the_bridge, at, deck))
        {
            return true;
        }
        // the partner carries on a line the bridge crosses just beside it: the crossing reaches into the arm
        for other in self.sharing_a_node(partner.member) {
            if other == partner.member || other == bridge {
                continue;
            }
            let places: Vec<Pt> = self
                .crossings(crossings, bridge, other)
                .into_iter()
                .filter(|&at| on_the_deck(the_bridge, at, deck))
                .collect();
            if places.is_empty() {
                continue;
            }
            for node in self.continuations(partner.member, other) {
                let near = places
                    .iter()
                    .any(|&at| reached(node, at) && reached(partner.at, at));
                if near {
                    return true;
                }
            }
        }
        false
    }

    /// The members that end at one of the nodes of the member `index`.
    fn sharing_a_node(&self, index: usize) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        let Some(member) = self.get(index) else {
            return out;
        };
        for &node in &member.nodes {
            let at_node = self.at_node.get(&node).map_or(&[][..], Vec::as_slice);
            for &other in at_node {
                if other != index && !out.contains(&other) {
                    out.push(other);
                }
            }
        }
        out
    }

    /// The places where the lines of `a` and `b` cross, worked out once per pair.
    fn crossings(
        &self,
        cache: &mut BTreeMap<(usize, usize), Vec<Pt>>,
        a: usize,
        b: usize,
    ) -> Vec<Pt> {
        if let Some(found) = cache.get(&(a, b)) {
            return found.clone();
        }
        let found = match (self.get(a), self.get(b)) {
            (Some(one), Some(other)) => lines_cross_at(&one.line, &other.line),
            _ => Vec::new(),
        };
        cache.insert((a, b), found.clone());
        found
    }

    /// The end nodes of `arm` at which it carries the line of `line` on: it ends there and no other arm at that node turns
    /// less (plan Task 16, rulings of fix rounds 2 and 3).
    ///
    /// That is what "the approaches of its own way" means for a line that OpenStreetMap draws as a way of its own: the line
    /// that continues through it, on either side of the bridge. A side arm at the same node — a junction at its foot — turns
    /// more and is no continuation, so the ties of its own approach stay.
    fn continuations(&self, arm: usize, line: usize) -> Vec<Pt> {
        let (Some(the_arm), Some(the_line)) = (self.get(arm), self.get(line)) else {
            return Vec::new();
        };
        let mut out: Vec<Pt> = Vec::new();
        for node in the_line.nodes {
            if node == crate::roadnet::NO_NODE || !the_arm.nodes.contains(&node) {
                continue;
            }
            let (Some(out_of_line), Some(out_of_arm)) = (
                outward(&the_line.line, the_line.nodes[0] == node),
                outward(&the_arm.line, the_arm.nodes[0] == node),
            ) else {
                continue;
            };
            let mine = turn(out_of_line, out_of_arm);
            // every other arm at that node, the line and this arm left out
            let straighter = self
                .members
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != arm && *index != line)
                .filter(|(_, other)| other.nodes.contains(&node))
                .filter_map(|(_, other)| {
                    outward(&other.line, other.nodes[0] == node).map(|out| turn(out_of_line, out))
                })
                .any(|theirs| theirs + 1e-9 < mine);
            if !straighter {
                let end = if the_line.nodes[0] == node {
                    the_line.line.first()
                } else {
                    the_line.line.last()
                };
                if let Some(point) = end {
                    out.push(*point);
                }
            }
        }
        out
    }
}

/// Whether the place `at` lies on the deck of the bridge `deck` covers, or anywhere where there is no deck: a hold that
/// stops short of the crossing carries nothing over the other line.
fn on_the_deck(carrier: &Member, at: Pt, deck: Option<&Hold>) -> bool {
    deck.is_none_or(|hold| {
        let along = crate::rail::along_line(&carrier.line, at);
        hold.from_m - HOLD_EPS_M <= along && along <= hold.to_m + HOLD_EPS_M
    })
}

/// Whether `at` lies within [`CROSSING_REACH_M`] of `near`: the reach a crossing has along the line it crosses.
fn reached(near: Pt, at: Pt) -> bool {
    (near.0 - at.0).hypot(near.1 - at.1) <= CROSSING_REACH_M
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
