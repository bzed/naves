// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor: the roads, railways and channels that run side by side, and the room between them (spec 4).
//!
//! A **member** is a line that takes part in the corridor: a stretch of the road graph, a stretch of the railway as the fit
//! chose it, or a reach of a waterway. It carries everything the later steps need to move it or to say why they cannot: its
//! half width (with [`Extra`]s where it is wider on one side, a platform), the flat strip it keeps beside itself, the slope it
//! sets towards a neighbour, its weight against the others, how far it may go and how tight its bends may become, and the
//! [`Hold`]s along it that do not move.
//!
//! [`room`] is the least distance between the centre lines of two members that run side by side, [`Channel::of`] is a waterway's
//! cross-section and [`Obstacle`] is something with an outline that never moves (a lake, a pond, a river drawn as an area).
//!
//! [`conflicts`] is where and how much the room between them is short (spec 5.2 and 5.5), [`neighbours`] the sample pairs the
//! solve builds its room rows from, and [`crossings`] how often two lines cross.
//!
//! The values are the spec's, section 4.1 to 4.3, at map metres at game size (never scaled). They are the design's and are tuned
//! on the example map (plan Task 16); [`crate::railclear::RAIL_ROAD_CLEARANCE_M`] is the one that existed before and is unchanged,
//! so that the numbers of the rail work stay comparable.

mod bank;
mod breakdown;
mod drop;
mod measure;
mod solve;

use serde::{Deserialize, Serialize};

pub use crate::railclear::STEP_M;
pub use bank::{
    BANK_TIE_CONFLICT, BankExcess, BankTie, RAIL_HANG_TOLD_M, TIE_SNAP_M, TIE_STEP_M, TieEnd,
    WATER_HANG_TOLD_M, WATER_UNDER_TOLD_M, WaterBand, bank_ties, road_sided, slope_strips, snap_to,
    tie_conflict_message, water_bands, water_bank_ties,
};
pub use breakdown::{MOVED_M, RunClass, classify_runs};
pub use drop::{drop_in_beds, droppable_stretch};
pub use measure::{
    Broke, END_CONTACT_M, Fold, Ground, NEARER_M, Run, conflicts, crossings, folds,
    mark_crossing_zones, neighbours, obstacles_near, water_breaks, water_intrusions,
};
pub use solve::{
    CorridorError, Params, ROOM_SLACK_M, SHORT_LINK_M, SHORT_LINK_SWING, Solution, TAPER_M, solve,
};

/// A point of a line, in map metres.
pub type Pt = (f64, f64);

/// What a member is (spec 4.1).
///
/// `Serialize`/`Deserialize` like [`WaterClass`], so that a member's kind can be written down where the build reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Kind {
    /// A stretch of the road graph.
    Road,
    /// A stretch of the railway as the fit chose it.
    Rail,
    /// A reach of the waterway network.
    Water,
}

impl Kind {
    /// The weight of the ground this kind's move takes with it (spec 4.4): [`EARTH`] for a water member, whose channel has to
    /// be dug wherever it goes, and [`ROAD_EARTH`] for a road or a railway, whose profile follows the ground.
    #[must_use]
    pub fn earth_weight(self) -> f64 {
        match self {
            Kind::Road | Kind::Rail => ROAD_EARTH,
            Kind::Water => EARTH,
        }
    }
}

/// What a waterway is drawn as in OpenStreetMap, which is what its cross-section follows (spec 4.3): a stream tagged
/// `intermittent`, a ditch or a drain is a [`WaterClass::Creek`].
///
/// `Ord` and `Hash` because the water plan keeps it in [`crate::features::FeatureKind`] and keys a `BTreeMap` by it, and
/// `Serialize`/`Deserialize` because it is stored with that feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum WaterClass {
    /// A river: the widest and deepest channel.
    River,
    /// A stream: a brook that runs all year.
    Stream,
    /// A creek: a stream marked `intermittent`, a ditch, a drain.
    Creek,
}

impl WaterClass {
    /// The bed width, the depth below the bank and the bank's rise over run of this class (spec 4.3), before an
    /// OpenStreetMap `width` replaces the bed.
    fn figures(self) -> (f64, f64, f64) {
        match self {
            WaterClass::River => (15.0, 2.0, 1.0 / 1.5),
            WaterClass::Stream => (3.0, 0.6, 1.0),
            WaterClass::Creek => (1.5, 0.4, 1.0),
        }
    }

    /// Its weight in the corridor (spec 4.1): a river gives way an eighth as far as a road does, a stream half as far, a
    /// creek as far.
    fn weight(self) -> f64 {
        match self {
            WaterClass::River => RIVER_WEIGHT,
            WaterClass::Stream => STREAM_WEIGHT,
            WaterClass::Creek => CREEK_WEIGHT,
        }
    }

    /// The furthest this class's reach may be moved, in metres (spec 4.1).
    fn max_move_m(self) -> f64 {
        match self {
            WaterClass::River => RIVER_MAX_MOVE_M,
            WaterClass::Stream | WaterClass::Creek => STREAM_MAX_MOVE_M,
        }
    }
}

/// The cross-section of a waterway (spec 4.3): a level bed, the depth of the banks above it and the slope they rise at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Channel {
    /// The width of the level bed at its bottom, in metres.
    pub bed_m: f64,
    /// How far the bed lies below the top of the banks, in metres.
    pub depth_m: f64,
    /// The rise over run of the banks.
    pub bank_slope: f64,
}

impl Channel {
    /// The channel of a waterway of `class`; `width_m` is the OpenStreetMap `width` tag where the waterway has one, and
    /// replaces the bed width of the class (spec 4.3).
    ///
    /// A width that is no width (zero, negative, not a number, infinite) and one above [`MAX_BED_M`] are not believed: the
    /// class's own bed stays.
    #[must_use]
    pub fn of(class: WaterClass, width_m: Option<f64>) -> Channel {
        let (bed, depth_m, bank_slope) = class.figures();
        let bed_m = match width_m {
            Some(width) if believed_bed(width) => width,
            _ => bed,
        };
        Channel {
            bed_m,
            depth_m,
            bank_slope,
        }
    }

    /// The width of the channel at the top of its banks, in metres: the bed plus both banks (spec 4.3).
    ///
    /// Banks that are no slope (zero, negative, not a number) leave the bed, so that a broken channel still has a width.
    #[must_use]
    pub fn top_m(&self) -> f64 {
        let bed = length_m(self.bed_m);
        if self.bank_slope.is_finite() && self.bank_slope > 0.0 {
            bed + 2.0 * length_m(self.depth_m) / self.bank_slope
        } else {
            bed
        }
    }
}

/// Whether the corridor step runs in a build: roads give way to the railway beside them (spec 1, the maintainer's
/// decision of 2026-12-13). A build without the rail stage, or without two members that run side by side, is what it was
/// before the step; the switch is a constant, not a project setting.
pub const CORRIDOR_ENABLED: bool = true;

/// A minor road that the corridor step cut out beside a railway or a channel (spec 5.5, the maintainer's decision): a
/// path, a track or a service road that still lay with its surface in a railway's bed or in a channel over a run of
/// [`crate::netclean::SIDEPATH_MIN_RUN_M`].
///
/// The fields are all of a report entry; nothing is dropped until the dropping exists (plan Task 15), so the list is
/// empty in the build that has the step first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dropped {
    /// The id of the stretch that was cut out, which it keeps (its line is the rest of it).
    pub id: String,
    /// The id of the member it lay in: the railway's stretch or the channel's reach.
    pub beside: String,
    /// Where the run starts along the dropped stretch, in metres from its start.
    pub from: f64,
    /// Where it ends, in metres from the start.
    pub to: f64,
    /// The length of the run, in metres.
    pub length_m: f64,
}

/// The widest bed a waterway's `width` tag is believed to name, in metres: a width above it is a broken tag, not a river
/// 200 m across (spec 4.3 keeps the figures of a channel at game size and unscaled, so a wider one is no channel the map
/// builds). The class's own bed stays instead.
pub const MAX_BED_M: f64 = 200.0;

/// A droppable stretch that the corridor step did **not** cut out of a railway's bed or a channel although it lies in it
/// (spec 5.5): cutting it out would have split the road network, or it is the only access there. The run it lies on is
/// reported as a `corridor_exception` with [`KeptInBed::why`] as its cause ([`exceptions`]).
#[derive(Debug, Clone, PartialEq)]
pub struct KeptInBed {
    /// The id of the stretch that stays.
    pub id: String,
    /// The id of the member whose bed it lies in: the railway's stretch or the channel's reach.
    pub beside: String,
    /// Where the run it lies on is worst, in map metres.
    pub at: Pt,
    /// Why it stays instead of being cut out.
    pub why: Cause,
}

/// A run of the step that still lacks its room and whose cause the step knows (spec 5.5): a `corridor_exception`.
///
/// A run with a cause is **not** also a `road_rail_conflict`; a run whose cause the step cannot name stays one, and that is
/// a defect ([`exceptions`] returns those apart).
#[derive(Debug, Clone, PartialEq)]
pub struct Exception {
    /// The run that lacks room, as [`conflicts`] found it on the lines the step made.
    pub run: Run,
    /// Why the room was not made.
    pub cause: Cause,
    /// The id of what holds it: a way, a lot, a station, the other line of a squeeze, the map's edge.
    pub held_by: String,
    /// Where the part covered starts, in map metres, on the line of the member `run.a`: what a clearance run measured on
    /// another stretch of the same way is cut with (`CorridorReport::overlaps` in `naves-export`).
    pub from_at: Pt,
    /// Where the part covered ends, in map metres.
    pub to_at: Pt,
}

impl Exception {
    /// The cause in words, for the message of a finding.
    #[must_use]
    pub fn cause_in_words(&self) -> &'static str {
        match self.cause {
            Cause::Bridge => "a bridge is built there",
            Cause::Tunnel => "a tunnel is built there",
            Cause::Crossing => "a level crossing is held there",
            Cause::KeptByTag => "the line is kept as it is drawn",
            Cause::Lot => "a lot's shape holds it",
            Cause::Roundabout => "a roundabout or a turning loop holds it",
            Cause::MapEdge => "it leaves the map there",
            Cause::BetweenTwo => "it lies between two lines with no room on either side",
            Cause::AtLimit => "it has been moved as far as its limit allows",
            Cause::WouldSplitNetwork => "cutting it out would split the road network",
            Cause::OnlyAccess => "it is the only access there",
            Cause::RailFitBreaks => "the railway's fit cannot follow the line it would be moved to",
            Cause::Platform => "a platform of a station needs the room",
            Cause::Water => "the room could only be made in a water area",
            Cause::WaterArea => "a lake or a river drawn as an area lies beside it and never moves",
            Cause::WaterStructure => {
                "a waterfall, a weir, a dam, a lock gate, a ford or a culvert holds the water there"
            }
            Cause::Knot => "the line would tie into a knot if it moved further",
            Cause::Detour => "moving it further would make a detour longer than what it removes",
            Cause::OtherWater => "moving it further would take it into another river or stream",
            Cause::OffMap => "moving it further would take it off the map",
            Cause::SelfCrossing => "moving it further would make its line cross itself",
            Cause::Trackbed => "an abandoned railway's path lies there and stays where it is drawn",
        }
    }

    /// What the reader can do about it, for the message of a finding.
    #[must_use]
    pub fn what_to_do(&self) -> String {
        match self.cause {
            Cause::KeptByTag => "to let the step move it, clear `naves:keep=yes` for that way in the editor or in the \
                                 project's `edits/ways.toml` (it is no OpenStreetMap tag), or move the road in the editor"
                .to_owned(),
            Cause::WouldSplitNetwork | Cause::OnlyAccess => {
                "cutting it out would split the road network: move the road in the editor, or give it a second access \
                 first"
                    .to_owned()
            }
            _ => format!(
                "move the road in the editor, or take away what holds it ({})",
                self.held_by
            ),
        }
    }

    /// The message of the `corridor_exception` finding: both members, the place, the length, the shortfall, the cause in
    /// words, the id of what holds it and what to do about it (spec 5.5).
    ///
    /// `ids` names the members the run's indices point at, in their order: the kind and the id of each.
    #[must_use]
    pub fn message(&self, ids: &[(Kind, String)]) -> String {
        let name = |index: usize| -> String {
            ids.get(index).map_or_else(String::new, |(kind, id)| {
                format!("{} {id}", kind_word(*kind))
            })
        };
        format!(
            "{} and {} are {:.1} m short of their room over {:.0} m at ({:.1}, {:.1}), and {}: what holds it is {}. {}",
            name(self.run.a),
            name(self.run.b),
            self.run.short_m,
            self.run.length_m,
            self.run.at.0,
            self.run.at.1,
            self.cause_in_words(),
            self.held_by,
            self.what_to_do()
        )
    }
}

/// What a kind is called in a message: a road, a railway stretch or a channel.
fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Road => "road",
        Kind::Rail => "railway stretch",
        Kind::Water => "channel",
    }
}

/// The runs of `left` that still lack room, each with the cause the step can name, and the ones it cannot (spec 5.5).
///
/// The causes come from what the step knows: `kept` (a droppable line that stays because cutting it out would split the
/// network, or because it is the only access), `refused` (a move the step did not use: the index of the run in `left`,
/// its cause and the id of what it would have moved — a railway fit that breaks the track, a platform, a crossing whose
/// members the step held), and the [`Hold`]s of the two members themselves, at the place of the run.
///
/// **A cause explains the part of the run it covers and no more** (plan Task 16): a hold's own extent — a bridge's deck
/// with its approach, the ten metres each side of a crossing, a way kept whole — is intersected with the run, a refusal
/// and a kept line in the bed cover the whole run, and a squeeze as far as the run of the other side reaches. What is
/// left of the run is a run no cause explains, so that a 146 m run whose crossing is held over 20 m of it is a 20 m
/// `corridor_exception` and 126 m of `road_rail_conflict`. Where several causes cover parts of the run, each part carries
/// the least of its causes, and parts that meet with the same cause are one.
///
/// A member that is short of two others, one on each side of it, is [`Cause::BetweenTwo`]: it has no room to move into
/// either way, and `held_by` is the id of the member on the other side, so that the message names all three.
///
/// A `Cause::Crossing` refusal is the cause of its run only where the member of it was held and stayed: the stage that ran
/// the step drops the refusals of members it moved and kept afterwards (ruling R1), because a rail that pass 2 moved is no
/// exception for the crossing it was held at.
///
/// A run for which none of this holds is no exception: it is a defect the step cannot explain, and it stays a
/// `road_rail_conflict`. A run whose only reason is a tie the height solve gave up carries no cause here (ruling R5).
#[must_use]
pub fn exceptions(
    members: &[Member],
    left: &[Run],
    kept: &[KeptInBed],
    refused: &[(usize, Cause, String)],
) -> (Vec<Exception>, Vec<Run>) {
    explain_runs(members, left, kept, refused, &[], true)
}

/// [`exceptions`] for a stage that found the causes of the runs itself: `parts` are causes that hold a part of one run
/// only, as the run's index in `left`, from where to where in the metres of the line the run is measured along, the cause
/// and the id of what holds it.
///
/// The members' own [`Hold`]s are **not** read: they are told in the metres of the line a member was drawn on, and the runs
/// are measured on the moved one. The stage names them in `parts`, where it found them.
#[must_use]
pub fn exceptions_with(
    members: &[Member],
    left: &[Run],
    kept: &[KeptInBed],
    refused: &[(usize, Cause, String)],
    parts: &[(usize, f64, f64, Cause, String)],
) -> (Vec<Exception>, Vec<Run>) {
    explain_runs(members, left, kept, refused, parts, false)
}

/// [`exceptions`] and [`exceptions_with`]; `holds` says whether the members' own holds are causes here.
fn explain_runs(
    members: &[Member],
    left: &[Run],
    kept: &[KeptInBed],
    refused: &[(usize, Cause, String)],
    parts: &[(usize, f64, f64, Cause, String)],
    holds: bool,
) -> (Vec<Exception>, Vec<Run>) {
    let mut found: Vec<Exception> = Vec::new();
    let mut unexplained: Vec<Run> = Vec::new();
    for (index, run) in left.iter().enumerate() {
        let (Some(a), Some(b)) = (members.get(run.a), members.get(run.b)) else {
            unexplained.push(run.clone());
            continue;
        };
        // the part of the run a cause holds, along the line of `a`: from where to where, what cause and what holds it
        let mut causes: Vec<measure::Covered> = Vec::new();
        // what only the stage that ran the step knows: the stage has already dropped the refusals of members that moved
        // and were kept (ruling R1). A move the step did not use holds the whole run
        for (_, cause, by) in refused.iter().filter(|(at, ..)| *at == index) {
            causes.push((run.from_m, run.to_m, *cause, by.clone()));
        }
        for (_, from, to, cause, by) in parts.iter().filter(|(at, ..)| *at == index) {
            causes.push((*from, *to, *cause, by.clone()));
        }
        // a droppable line that stays in the bed of the other: its whole length, as the run's own
        for keep in kept {
            if keep.id == a.id || keep.id == b.id {
                causes.push((run.from_m, run.to_m, keep.why, keep.beside.clone()));
            }
        }
        // the holds of either member, over the part of the run each covers
        for hold in a.holds.iter().filter(|_| holds) {
            if let Some((from, to)) = run.overlap(hold.from_m, hold.to_m) {
                causes.push((from, to, hold.cause, hold.by.clone()));
            }
        }
        for hold in b.holds.iter().filter(|_| holds) {
            if let Some((from, to)) = run.overlap_read_on(a, b, hold.from_m, hold.to_m) {
                causes.push((from, to, hold.cause, hold.by.clone()));
            }
        }
        // a trackbed stays where it is drawn: a road short of its room beside it is told with the trackbed as the holder, over the
        // whole run (it has no hold of its own: a member held whole joins no group)
        for member in [a, b].into_iter().filter(|member| member.trackbed) {
            causes.push((run.from_m, run.to_m, Cause::Trackbed, member.id.clone()));
        }
        // squeezed between two members, one on each side: as far as its own run and the run of the other side overlap, and
        // no further — a partner that lies beside the run without overlapping it covers nothing of it (fix round 1)
        // the other run's extent is measured along its own member (`other.a`), not along `b` of this one: it is read onto
        // the line of `a` at the place nearest each of its ends, and where the two runs are measured along the same member
        // the metres are the same (fix round 1)
        for (other, id) in squeezed(members, left, run) {
            let Some(source) = members.get(other.a) else {
                continue;
            };
            let overlap = if other.a == run.a {
                run.overlap(other.from_m, other.to_m)
            } else {
                run.overlap_read_on(a, source, other.from_m, other.to_m)
            };
            if let Some((from, to)) = overlap {
                causes.push((from, to, Cause::BetweenTwo, id));
            }
        }
        let (lo, hi) = (run.from_m.min(run.to_m), run.from_m.max(run.to_m));
        for (from, to, cause) in run.split(&causes) {
            let mut part = run.clone();
            part.from_m = from;
            part.to_m = to;
            // a part that covers the run keeps its figures to the last digit: it is the run's own length and shortfall
            if !((from - lo).abs() <= 1e-9 && (to - hi).abs() <= 1e-9) {
                part.length_m = to - from;
                part.summed_m2 = if run.length_m > 0.0 {
                    run.summed_m2 * (to - from) / run.length_m
                } else {
                    0.0
                };
            }
            // the worst place of the run stands for the part it lies in; a part beyond it is worst in its middle
            let along = crate::rail::along_line(&a.line, run.at);
            if !(from <= along && along <= to) {
                part.at = crate::rail::point_along(&a.line, f64::midpoint(from, to));
            }
            match cause {
                Some((cause, held_by)) => found.push(Exception {
                    from_at: crate::rail::point_along(&a.line, from),
                    to_at: crate::rail::point_along(&a.line, to),
                    run: part,
                    cause,
                    held_by,
                }),
                None => unexplained.push(part),
            }
        }
    }
    found.sort_by(|x, y| {
        x.run
            .a
            .cmp(&y.run.a)
            .then(x.run.b.cmp(&y.run.b))
            .then(x.run.at.0.total_cmp(&y.run.at.0))
            .then(x.run.at.1.total_cmp(&y.run.at.1))
    });
    (found, unexplained)
}

/// The runs, with the id of the member on the other side, of a member that is short of two others, one on each side of it:
/// the road between a railway and a river has no room to move into either way.
///
/// Both runs must be the same member's, the two lines it lacks room to must lie on opposite sides of it (see
/// [`facing_side`]): two roads beside one track are no squeeze. The other run has to lie **beside** this one as well: the
/// nearest distance between the two runs' extents on the shared member has to be within the reach the measurement pairs a
/// sample with ([`measure::NEIGHBOUR_REACH_M`] beyond the room of the two lines there), so that a road that is short of a
/// stream 300 m along is not taken for the other side of a squeeze here, while two long runs that lie along each other
/// are, however far apart their worst places are (fix round 1). Every run that is near is a partner, each with its own
/// extent along the line, so that the cause it names covers the part of the run it reaches (plan Task 16, B3b: a road
/// beside two streams, or one stream cut in two, is held over the reach of both).
fn squeezed<'a>(members: &[Member], left: &'a [Run], run: &Run) -> Vec<(&'a Run, String)> {
    let mut found: Vec<(&'a Run, String)> = Vec::new();
    for other in left {
        if other.a == run.a && other.b == run.b {
            continue;
        }
        // the member the two runs share, the line the run is short of, and the one the other run is short of
        let shared = [(run.a, run.b), (run.b, run.a)]
            .into_iter()
            .find_map(|(mine, partner)| {
                let there = if other.a == mine {
                    Some(other.b)
                } else if other.b == mine {
                    Some(other.a)
                } else {
                    None
                };
                there.filter(|&q| q != partner).map(|q| (mine, partner, q))
            });
        let Some((mine, partner, theirs)) = shared else {
            continue;
        };
        let (Some(shared), Some(near), Some(far)) =
            (members.get(mine), members.get(partner), members.get(theirs))
        else {
            continue;
        };
        let (Some(side), Some(other_side)) = (
            facing_side(&shared.line, &near.line, run.at),
            facing_side(&shared.line, &far.line, run.at),
        ) else {
            continue;
        };
        if side == other_side {
            continue;
        }
        // the other run has to lie beside this one: no further away than a neighbour sample is found
        let here = crate::rail::along_line(&shared.line, run.at);
        let there = crate::rail::along_line(&far.line, other.at);
        let room_m = room(shared, here, far, there, other_side == Side::Left, 0.0).max(room(
            far,
            there,
            shared,
            here,
            other_side != Side::Left,
            0.0,
        ));
        // the two runs' extents on the shared member: their nearest distance, 0 where they overlap
        let (Some((mine_from, mine_to)), Some((theirs_from, theirs_to))) = (
            extent_on(run, mine, members),
            extent_on(other, mine, members),
        ) else {
            continue;
        };
        let apart = (theirs_from - mine_to).max(mine_from - theirs_to).max(0.0);
        if apart > room_m + measure::NEIGHBOUR_REACH_M {
            continue;
        }
        found.push((other, far.id.clone()));
    }
    found
}

/// The extent of `run` along the line of the member `shared`, in metres from that line's start: the run's own where it is
/// measured along that member, and its two ends put on that member's line where it is measured along the other.
fn extent_on(run: &Run, shared: usize, members: &[Member]) -> Option<(f64, f64)> {
    let (from_m, to_m) = (run.from_m.min(run.to_m), run.from_m.max(run.to_m));
    if run.a == shared {
        return Some((from_m, to_m));
    }
    if run.b != shared {
        return None;
    }
    let (measured_along, line) = (members.get(run.a)?, members.get(run.b)?);
    let first = crate::rail::along_line(
        &line.line,
        crate::rail::point_along(&measured_along.line, from_m),
    );
    let second = crate::rail::along_line(
        &line.line,
        crate::rail::point_along(&measured_along.line, to_m),
    );
    Some((first.min(second), first.max(second)))
}

/// Which side of `line` the line `other` lies on, at the place of `line` nearest `at`, seen from `line`'s own start: the
/// side the corridor measures a pair on. `None` where `other` lies on the line itself, or where a line has no direction.
fn facing_side(line: &[Pt], other: &[Pt], at: Pt) -> Option<Side> {
    if line.len() < 2 || other.len() < 2 {
        return None;
    }
    let along = crate::rail::along_line(line, at);
    let origin = crate::rail::point_along(line, along);
    let toward = crate::rail::point_along(other, crate::rail::along_line(other, at));
    let heading = crate::rail::line_heading_at(line, at);
    let dir = (heading.sin(), heading.cos());
    // the sign of `dir x (toward - origin)`: positive for the left-hand side
    let cross = dir.0 * (toward.1 - origin.1) - dir.1 * (toward.0 - origin.0);
    if cross > SQUEEZE_M {
        Some(Side::Left)
    } else if cross < -SQUEEZE_M {
        Some(Side::Right)
    } else {
        None
    }
}

/// How far off the line of a member another must lie to be on a side of it, in metres.
const SQUEEZE_M: f64 = 0.01;

/// How far a road stretch the corridor step moved may lie from the original ground before the build says so, in metres
/// (spec 5.5, `corridor_earthwork_large`): a cut or fill above it is where a move was the wrong answer.
pub const EARTHWORK_REPORT_M: f64 = 6.0;

/// The flat strip a road keeps beside its carriageway, in metres (spec 4.1): its verge.
pub const ROAD_MARGIN_M: f64 = 1.5;

/// The flat strip a railway keeps beside its bed, in metres (spec 4.1): its drainage ditch and shoulder.
pub const RAIL_MARGIN_M: f64 = 2.0;

/// The flat strip a channel keeps beside the top of its banks, in metres (spec 4.1): its bank berm.
pub const WATER_MARGIN_M: f64 = 1.0;

/// The weight of a road per metre of its width (spec 4.1, the table's `width / 6`): a 6 m road weighs 1.0 and gives way as
/// far as a creek.
pub const ROAD_WEIGHT_PER_M: f64 = 1.0 / 6.0;

/// The weight of a railway (spec 4.1). It is the stiffest member, so it moves last and only as a whole (spec 4.4).
pub const RAIL_WEIGHT: f64 = 16.0;

/// The weight of a river (spec 4.1): it moves an eighth as far as a road of the same shortfall (spec 4.4).
pub const RIVER_WEIGHT: f64 = 8.0;

/// The weight of a stream (spec 4.1): half a road's (spec 4.4).
pub const STREAM_WEIGHT: f64 = 2.0;

/// The weight of a creek, of a ditch and of a drain (spec 4.1): a road's, so on a flat valley floor a ditch and a road move
/// about equally (spec 4.4).
pub const CREEK_WEIGHT: f64 = 1.0;

/// The furthest a road is moved off its line, in metres (spec 4.1, the maintainer's call).
pub const ROAD_MAX_MOVE_M: f64 = 20.0;

/// The furthest a railway line is moved off its line, in metres (spec 4.1). It is the [`crate::railclear::MAX_PUSH_M`] the
/// rail stage already works with, on which the reach for the points of a moved line depends
/// ([`crate::railgraph::MOVED_REACH_M`]); further and the fit cannot follow the line.
pub const RAIL_MAX_MOVE_M: f64 = crate::railclear::MAX_PUSH_M;

/// The furthest a stream or a creek is moved off its reach, in metres (spec 4.1).
pub const STREAM_MAX_MOVE_M: f64 = 10.0;

/// The furthest a creek is moved off its reach, in metres (spec 4.1): the same as a stream's.
pub const CREEK_MAX_MOVE_M: f64 = STREAM_MAX_MOVE_M;

/// The furthest a river is moved off its reach, in metres (spec 4.1): less than a road, because a river gives way an eighth
/// as far (spec 4.4).
pub const RIVER_MAX_MOVE_M: f64 = 6.0;

/// The most the room between two members grows for the height difference of their surfaces, in metres (spec 4.2), for a pair
/// that is no railway and road: beyond it the ground between them is shaped to one slope where that is cheap and the heights are
/// brought together where it is not (spec 6). A railway–road pair is asked what the build measures ([`room`]).
pub const SLOPE_ROOM_MAX_M: f64 = 6.0;

/// How far a pair's room may reach beyond the level-ground clearance, in metres, where the build's own measure
/// ([`crate::railclear::edge_room`]) asks the most: its reach over the clearance. What a neighbour search looks beyond a
/// member's own width ([`SLOPE_ROOM_MAX_M`] for the other pairs).
pub const SLOPE_ROOM_REACH_M: f64 =
    crate::railclear::CLEARANCE_REACH_M - crate::railclear::RAIL_ROAD_CLEARANCE_M;

/// The weight of the ground a move takes with it, for a **water** member (spec 4.4): the cost of moving a sample of a member
/// sideways by `o` is `weight × o² + EARTH(m) × width × (g × o)²`, where `g` is the slope of the ground across the line and
/// [`Kind::earth_weight`] picks the constant for the kind.
///
/// A channel has to be dug wherever it goes, and it has to keep falling: moved up a valley side, its cut gets as deep as the
/// ground rises. 20 makes that outweigh the channel's own weight from about a 15 % slope on, so a waterway that would climb
/// stays where it is and the road beside it gives way (spec 4.4).
pub const EARTH: f64 = 20.0;

/// The weight of the ground a move takes with it, for a **road** or a **railway**, extras included (spec 4.4): what it sets
/// down or cuts away is a fraction of its width while its profile follows the ground, so the term is small against the
/// member's own weight. It is here so that a road is not pushed up a rock face when the other member can move (spec 4.4), not
/// to keep roads off every side slope: on a 30 % slope a 6 m road weighs `1 + 6 × 0.09 = 1.54`.
pub const ROAD_EARTH: f64 = 1.0;

/// Which side of a line, seen from its start along its points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The left-hand side, seen from the start along the points.
    Left,
    /// The right-hand side, seen from the start along the points.
    Right,
}

/// More half width on one side over a part of a line (spec 4.1, rulings R43 and R54): the platform of a station, which
/// widens the track's side over its length only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extra {
    /// Where it starts, in metres from the start of the line.
    pub from_m: f64,
    /// Where it ends, in metres from the start of the line.
    pub to_m: f64,
    /// The side it lies on.
    pub side: Side,
    /// The half width it adds, in metres.
    pub half_m: f64,
}

/// Why a part of a line does not move, or why a run of it lacks room (spec 5.5). The corridor step reports it as the cause of
/// a `corridor_exception` finding, so the list is fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// A bridge: its ends are held ([`crate::reroute::PLAN_BRIDGE_HOLD_M`] each).
    Bridge,
    /// A tunnel: its ends are held ([`crate::reroute::PLAN_BRIDGE_HOLD_M`] each).
    Tunnel,
    /// A level crossing or a crossing of the kinds: its ends are held ([`crate::reroute::PLAN_CROSSING_END_M`] each).
    Crossing,
    /// Tagged `naves:keep=yes`: the line stays as drawn.
    KeptByTag,
    /// A lot's street: the lot's shape holds it.
    Lot,
    /// A roundabout or a turning loop: its arc and its connections hold it.
    Roundabout,
    /// The map's edge, where the line is cut: nothing may move that changes where it leaves the map.
    MapEdge,
    /// Held from both sides at once: no room is left to move into.
    BetweenTwo,
    /// Moved as far as its [`Member::max_move_m`] allows and still short.
    AtLimit,
    /// Moving it would cut a connection other than the one the corridor is making room for.
    WouldSplitNetwork,
    /// The only access of something: a road that a village, a lot or a farm has no other way in from.
    ///
    /// **Not produced yet** (the maintainer's ruling, plan Task 15 fix round 1): the corridor step has no data about the
    /// building entries of a road — [`crate::corridor::drop_in_beds`] sees the graph, the members and their runs, nothing
    /// that names a building or a lot's door — so it cannot tell an only access from any other line. A droppable road
    /// that would leave something without access is cut out like any other until a stage that has that data (the lots
    /// are known to the lot stage, not here) passes it in. The variant stays so that the wordings, the messages and the
    /// report do not change when it is produced.
    OnlyAccess,
    /// No line the railway fit can take: the move breaks the tightest arc or the grade change of the set.
    RailFitBreaks,
    /// The platform of a station ([`Extra`]): the room it needs cannot be made on its side.
    Platform,
    /// A water area drawn as an area, which never moves: the line would have to go into it to give way.
    Water,
    /// The water beside it is a lake, a pond or a river drawn as an area, which never moves: a run short there has no room
    /// to move into, and a reach inside a river area stays where it is drawn (spec 4.3).
    WaterArea,
    /// A waterfall, a weir, a dam, a lock gate, a ford or a culvert holds the water there.
    WaterStructure,
    /// The line would tie into a knot no piece follows if it moved further there.
    Knot,
    /// Moving the road further there would be longer than what the move removes: a detour.
    Detour,
    /// Moving the water further there would take it into another river or stream.
    OtherWater,
    /// Moving the water further there would take it off the map.
    OffMap,
    /// Moving the water further there would make its line cross itself.
    SelfCrossing,
    /// An abandoned trackbed, a path that stays where it is drawn: the road beside it has no room to move into. It comes
    /// last (`Ord`: the least cause names a part), so that a more useful cause of the road, such as `naves:keep=yes`, is
    /// named first; it covers the whole run, so no part is left without a cause.
    Trackbed,
}

/// A part along a line that does not move, in metres from its start, with its cause and the id of what holds it (an
/// OpenStreetMap way, a lot, a station).
#[derive(Debug, Clone, PartialEq)]
pub struct Hold {
    /// Where it starts, in metres from the start of the line.
    pub from_m: f64,
    /// Where it ends, in metres from the start of the line.
    pub to_m: f64,
    /// Why it does not move.
    pub cause: Cause,
    /// The id of what holds it.
    pub by: String,
}

/// A line that takes part in the corridor, with what moving it costs and what stops it (spec 4.1).
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent facts of a member: free, droppable, whole and trackbed"
)]
pub struct Member {
    /// Its id: the OpenStreetMap way or the reach it comes from.
    pub id: String,
    /// What it is.
    pub kind: Kind,
    /// Its line, in map metres.
    pub line: Vec<Pt>,
    /// The OpenStreetMap nodes at its two ends, [`crate::roadnet::NO_NODE`] where it has none: a node it shares with another
    /// member holds it.
    pub nodes: [i64; 2],
    /// Half its width at its narrowest, in metres: half the road's width, half the bed of the track, half the top width of
    /// the channel.
    pub half_m: f64,
    /// The parts where it is wider on one side (a platform).
    pub extras: Vec<Extra>,
    /// The flat strip it keeps beside itself, in metres (its verge, its ditch and shoulder, its berm).
    pub margin_m: f64,
    /// The rise over run of its cut, towards a neighbour that lies higher; `None`: the neighbour's own slope.
    pub cut_slope: Option<f64>,
    /// The rise over run of its fill, towards a neighbour that lies lower; `None`: the neighbour's own slope.
    pub fill_slope: Option<f64>,
    /// What a metre of its move costs, against the others: the road's width / 6, the railway's 16, the river's 8, the
    /// stream's 2, the creek's 1.
    pub weight: f64,
    /// The furthest it may be moved off its line, in metres.
    pub max_move_m: f64,
    /// The tightest arc its bends may take after a move, in metres.
    pub min_radius_m: f64,
    /// The parts along it that do not move.
    pub holds: Vec<Hold>,
    /// `false`: measured only, never moved (a river drawn as an area, a line the plan holds).
    pub free: bool,
    /// Whether the corridor step may drop it instead of moving it (a path, a track, a service road).
    pub droppable: bool,
    /// Whether the whole line is a variable, not only the part near a neighbour: a railway freed as a whole (spec 5.3), where
    /// the stretches of its chain move together. It is only free where the pass lets a railway move at all.
    pub whole: bool,
    /// An abandoned trackbed: a path on the old line, held where it is drawn ([`Member::trackbed`]). It is a road in the
    /// room it asks for and a held line in everything else, and no tie of the height solves is made for it.
    pub trackbed: bool,
    /// A reach of the flow network of the water stage: two of them ask no room of each other ([`asks_room`]).
    pub reach: bool,
    /// A reach that runs in a culvert: no water is at the surface, so it asks no room and takes none. It is a fixed line that
    /// the crossings are watched against.
    pub culvert: bool,
    /// The furthest this member may move by the length along its line, as `(along_m, most_m)` in ascending order: the
    /// nearest entry bounds a sample, and never beyond [`Member::max_move_m`]. Empty: only the member's limit.
    pub limits: Vec<(f64, f64)>,
    /// The crossing zones that the lines around this member share with it ([`mark_crossing_zones`]).
    pub crossing_zones: Vec<CrossingZone>,
}

/// A place where this member is no neighbour of `partner` because one of them goes on from a crossing through a node
/// ([`mark_crossing_zones`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CrossingZone {
    /// The crossing, in map metres.
    pub at: Pt,
    /// The id of the other member of the pair.
    pub partner: String,
    /// How far from the crossing the two are no neighbours, in metres.
    pub reach_m: f64,
}

impl Member {
    /// A road of `width_m`, with the family's tightest arc as `min_radius_m`.
    ///
    /// A road sets no slope of its own towards a neighbour: the ground beside it falls or rises at the neighbour's slope,
    /// because the road's own profile follows the ground (spec 4.1).
    #[must_use]
    pub fn road(
        id: &str,
        line: Vec<Pt>,
        nodes: [i64; 2],
        width_m: f64,
        min_radius_m: f64,
    ) -> Member {
        let width = length_m(width_m);
        Member {
            id: id.to_owned(),
            kind: Kind::Road,
            line,
            nodes,
            half_m: width / 2.0,
            extras: Vec::new(),
            margin_m: ROAD_MARGIN_M,
            cut_slope: None,
            fill_slope: None,
            weight: width * ROAD_WEIGHT_PER_M,
            max_move_m: ROAD_MAX_MOVE_M,
            min_radius_m,
            holds: Vec::new(),
            free: true,
            droppable: false,
            whole: false,
            trackbed: false,
            reach: false,
            culvert: false,
            limits: Vec::new(),
            crossing_zones: Vec::new(),
        }
    }

    /// The abandoned trackbed of a railway, laid as a path of `width_m` on the old line (spec 5.2, the maintainer's decision of
    /// 2026-12-19 that replaced ruling R25).
    ///
    /// It asks for the room of a path as a neighbour: it is a [`Kind::Road`] member of that width with a road's margin, so that
    /// the room rows keep a road on its side of it ([`room`] of two roads) and the distance between the two cannot go below
    /// zero. It never moves and is never dropped: it is not [`Member::free`] and not [`Member::droppable`].
    #[must_use]
    pub fn trackbed(id: &str, line: Vec<Pt>, nodes: [i64; 2], width_m: f64) -> Member {
        Member {
            free: false,
            trackbed: true,
            ..Member::road(id, line, nodes, width_m, f64::INFINITY)
        }
    }

    /// A railway line with a bed `bed_m` wide, with the set's tightest arc as `min_radius_m`.
    ///
    /// Its cut is [`crate::rail::RAIL_CUT_SLOPE`] (1:1.5) and its fill [`crate::rail::RAIL_FILL_SLOPE`] (1:2) (spec 4.1): the
    /// ballast stands on the ground and the ground is cut away under it.
    #[must_use]
    pub fn rail(id: &str, line: Vec<Pt>, nodes: [i64; 2], bed_m: f64, min_radius_m: f64) -> Member {
        Member {
            id: id.to_owned(),
            kind: Kind::Rail,
            line,
            nodes,
            half_m: length_m(bed_m) / 2.0,
            extras: Vec::new(),
            margin_m: RAIL_MARGIN_M,
            cut_slope: Some(crate::rail::RAIL_CUT_SLOPE),
            fill_slope: Some(crate::rail::RAIL_FILL_SLOPE),
            weight: RAIL_WEIGHT,
            max_move_m: RAIL_MAX_MOVE_M,
            min_radius_m,
            holds: Vec::new(),
            free: true,
            droppable: false,
            whole: false,
            trackbed: false,
            reach: false,
            culvert: false,
            limits: Vec::new(),
            crossing_zones: Vec::new(),
        }
    }

    /// A reach of a waterway of `class` with `channel` as its cross-section (spec 4.3).
    ///
    /// Its half width is half the channel's top width, its margin the bank berm, its slopes the banks' own, its tightest arc
    /// twice its top width, and its weight and furthest move those of its class (spec 4.3).
    #[must_use]
    pub fn water(
        id: &str,
        line: Vec<Pt>,
        nodes: [i64; 2],
        channel: Channel,
        class: WaterClass,
    ) -> Member {
        let top = channel.top_m();
        Member {
            id: id.to_owned(),
            kind: Kind::Water,
            line,
            nodes,
            half_m: top / 2.0,
            extras: Vec::new(),
            margin_m: WATER_MARGIN_M,
            cut_slope: Some(channel.bank_slope),
            fill_slope: Some(channel.bank_slope),
            weight: class.weight(),
            max_move_m: class.max_move_m(),
            min_radius_m: 2.0 * top,
            holds: Vec::new(),
            free: true,
            droppable: false,
            whole: false,
            trackbed: false,
            reach: false,
            culvert: false,
            limits: Vec::new(),
            crossing_zones: Vec::new(),
        }
    }

    /// The furthest a sample `along_m` metres from the start of the line may move, in metres ([`Member::limits`]).
    #[must_use]
    pub fn limit_at(&self, along_m: f64) -> f64 {
        let most = length_m(self.max_move_m);
        let k = self.limits.partition_point(|(along, _)| *along < along_m);
        [k.checked_sub(1), Some(k)]
            .into_iter()
            .flatten()
            .filter_map(|k| self.limits.get(k))
            .min_by(|a, b| (a.0 - along_m).abs().total_cmp(&(b.0 - along_m).abs()))
            .map_or(most, |&(_, limit)| most.min(length_m(limit)))
    }

    /// Half the width of this member at `along_m` from the start of its line, on `side`: its own half width plus every
    /// [`Extra`] that lies on that side and covers that length.
    #[must_use]
    pub fn half_at(&self, along_m: f64, side: Side) -> f64 {
        let added: f64 = self
            .extras
            .iter()
            .filter(|extra| extra.side == side && extra.from_m <= along_m && along_m <= extra.to_m)
            .map(|extra| length_m(extra.half_m))
            .sum();
        length_m(self.half_m) + added
    }
}

/// Something with an outline that never moves and that members keep `margin_m` from (spec 4.3): a lake, a pond, a river
/// that OpenStreetMap draws as an area.
#[derive(Debug, Clone, PartialEq)]
pub struct Obstacle {
    /// Its id: the OpenStreetMap way or relation it comes from.
    pub id: String,
    /// Its outline, closed or not, in map metres.
    pub outline: Vec<Pt>,
    /// How close a member's centre line may come to the outline, in metres.
    pub margin_m: f64,
}

/// The least distance between the centre lines of `a` (at `along_a`) and `b` (at `along_b`) that run side by side (spec 4.2):
/// the two half widths and the two margins, plus the width the slope between them takes where their surfaces stand at
/// different heights.
///
/// `b_is_left_of_a` says which side of `a` the neighbour `b` lies on, and so which side of each member faces the other.
/// `dz` is `z(a) − z(b)`, the height difference of their surfaces, 0 on level ground. Where `a` is higher the ground
/// between them is `a`'s fill ([`Member::fill_slope`]), where it is lower `a`'s cut ([`Member::cut_slope`]); a `None`
/// takes the other member's (`b`'s cut when `a` is higher, `b`'s fill when lower). The width that slope takes is capped
/// at [`SLOPE_ROOM_MAX_M`], except for a railway and a road, for which the room is the build's own measure
/// ([`crate::railclear::edge_room`]).
///
/// The slope is `a`'s first, so the result depends on the order of the two members where their slopes differ: a caller
/// that needs one figure for a pair takes the larger of `room(a, …, b, …)` and `room(b, …, a, …)`.
///
/// No input makes it panic or return a number that is not finite: a `dz` that is not a number is level ground, a slope that
/// is none adds nothing.
#[must_use]
pub fn room(
    a: &Member,
    along_a: f64,
    b: &Member,
    along_b: f64,
    b_is_left_of_a: bool,
    dz: f64,
) -> f64 {
    if !asks_room(a, b) {
        return 0.0;
    }
    let (side_a, side_b) = if b_is_left_of_a {
        (Side::Left, Side::Right)
    } else {
        (Side::Right, Side::Left)
    };
    let (half_a, half_b) = (a.half_at(along_a, side_a), b.half_at(along_b, side_b));
    let margins = length_m(a.margin_m) + length_m(b.margin_m);
    let width = slope_width(a, b, dz);
    // a railway and a road: the distance from the track's centre to the road's edge that the build measures
    // ([`crate::railclear::edge_room`], one function for both; B3b, R1), whichever of the two comes first; the road's half
    // width comes on top
    let (rail, rail_half, road_half) = match (a.kind, b.kind) {
        (Kind::Rail, Kind::Road) => (Some(a), half_a, half_b),
        (Kind::Road, Kind::Rail) => (Some(b), half_b, half_a),
        _ => (None, 0.0, 0.0),
    };
    match rail {
        Some(rail) => {
            crate::railclear::edge_room(length_m(rail.half_m), width, rail_half + margins)
                + road_half
        }
        None => half_a + margins + half_b + width.min(SLOPE_ROOM_MAX_M),
    }
}

/// Whether two members ask each other for room (spec 5.2): an abandoned trackbed asks it of roads and of nothing else, and
/// nothing but a road asks it of a trackbed. The build keeps no clearance between a track, a waterway or another trackbed
/// and a trackbed, so the step makes none (the maintainer's ruling of 2026-12-20); their crossings are held as before.
#[must_use]
pub fn asks_room(a: &Member, b: &Member) -> bool {
    // water asks water for no room (their crossings are held, and a move may not bring two into each other:
    // [`water_breaks`]), and a culvert takes none
    if a.culvert || b.culvert || (a.reach && b.reach) {
        return false;
    }
    match (a.trackbed, b.trackbed) {
        (false, false) => true,
        (true, false) => b.kind == Kind::Road,
        (false, true) => a.kind == Kind::Road,
        (true, true) => false,
    }
}

/// The width of the ground between two neighbours takes where their surfaces stand `dz` apart, in metres (spec 4.2): the
/// height difference over the slope that sets it.
fn slope_width(a: &Member, b: &Member, dz: f64) -> f64 {
    if !dz.is_finite() {
        return 0.0;
    }
    let slope = if dz > 0.0 {
        a.fill_slope.or(b.cut_slope)
    } else if dz < 0.0 {
        a.cut_slope.or(b.fill_slope)
    } else {
        None
    };
    match slope {
        Some(slope) if slope.is_finite() && slope > 0.0 => dz.abs() / slope,
        _ => 0.0,
    }
}

/// `value` as a length of the model: a finite, non-negative number, and 0.0 for anything else (a not-a-number, a negative, an
/// infinity from a broken tag), so that odd input never reaches the arithmetic of the corridor.
fn length_m(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// Whether the `width` tag of a waterway names a bed the model believes (spec 4.3): a positive, finite number up to
/// [`MAX_BED_M`].
fn believed_bed(width: f64) -> bool {
    width.is_finite() && width > 0.0 && width <= MAX_BED_M
}
