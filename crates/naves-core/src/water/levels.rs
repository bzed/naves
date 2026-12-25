// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water levels of a map (spec 2026-11-28, 5.4): the water surface along every reach of the flow network, the bank
//! top above it, and the level of every lake.
//!
//! **One model with the corridor** (ruling F2, corridor design 4.3). The fit is made on the **bank top**, and the water
//! follows from it: the surface of a reach is its bank top less [`BANK_FREEBOARD_M`], and its bed is the bank top less
//! `Channel::depth_m`. A river is therefore planned with 1.7 m of water and a stream with 0.45 m, and a creek with none
//! at all, by its class — which is why it has no surface. What is laid of a river lies 0.6 m lower
//! ([`RIVER_DRAWN_M`](crate::water::pieces::RIVER_DRAWN_M)): it carries about 1.1 m, and whoever reads these levels sees
//! it that much higher than it is seen in the game. The bank top is what the corridor plan's bank ties hold roads and
//! tracks to, [`Levels::bank_top`].
//!
//! **A level never rises going downstream.** The reaches and the lakes are solved in one topological order, from the
//! sources to the mouths, and every reach gets the profile that is the **running minimum of its own ground** (fix round
//! 1, ruling 3): sampled every [`SAMPLE_M`] metres from the level it starts at, no knot stands higher than its own
//! ground nor higher than the knot before it. The samples are the terrain's own: a running median over them was tried
//! and taken out again, because it let the water stand above ground the terrain does report, and on real data it left
//! the deep cuts where they were (fix round 3, ruling R2). Crests are cut, never filled, and the drops of a profile are
//! the ground's own drops. What a knot is held to is the lower of the ground at the centre line and the ground at the
//! lower of the reach's two bank tops plus the freeboard, so that the water stands no higher than the ground on its lower
//! side; a small stream ([`crate::water::beds::is_small`]) lies [`STREAM_SUNK_M`] deeper than that ground. A
//! reach on a cross slope therefore comes down the slope instead of a wall going up beside it (fix round 1, ruling I5),
//! which only ever lowers a level. That does not lower the lake it flows into. The
//! pieces the water is laid with (water plan Task 6) follow the profile within the pitch of their class
//! ([`RIVER_RAPID_PITCH_DEG`], [`STREAM_MAX_PITCH_DEG`]) and leave a steeper bed dry; the solve does not shape the
//! profile to them, and a tagged step — a waterfall, a weir, a dam, a lock gate, a ford — changes nothing about the
//! profile (ruling 4).
//!
//! **What a reach starts at** (ruling 2) is the lowest level of the reaches that arrive where it starts: the lower of
//! two branches wins at the rejoin of a braid, and a confluence takes the lower of the water that arrives there. What
//! arrives is read by node as well as by the reach a waterway was drawn into, so both branches of a fork start at the
//! level that comes in — a fork is no mouth (fix round 3, ruling R4). A reach with nothing arriving at its start is a
//! source and starts at its own ground. A reach that leaves a lake starts at the lake's level plus the freeboard,
//! whatever arrives there, so the water of an outflow never stands above its lake (review finding I2).
//!
//! **A lake is solved after the reaches that flow into it** (ruling N1), because what arrives there is part of its
//! level: it takes the **lowest surface that arrives at its shore** where that lies below its shore, the height a tenth
//! ([`SHORE_LOW_SHARE`]) of the terrain lies under along the parts of its outline that lie on the map, and it may take no level more than [`LAKE_LOWER_MAX_M`] below
//! that height — a terrain model is a surface model, and a wooded shore pushes it up. A reach that still ends
//! under the lake's surface after that — more than [`BACKWATER_REPORT_M`] of it, surface against surface — is reported
//! ([`Rule::WaterwayUphill`]) with the water it is short, and the finding claims nothing about why: a lake released out
//! of a loop never tried to meet it (ruling R6). A reach that both leaves a lake and returns to it is the lake's own
//! water: it measures nothing, and it starts at the level the lake took. A race that takes two reaches through a lake, or
//! two lakes that feed each other, is a loop the network does not cut: when the ordering pass stalls, the lake **on**
//! that loop with the smallest id is released — at the lower of its shore and the water already solved
//! that arrives at it, so a released lake still meets what comes in — and the pass carries on, so that everything below
//! the loop is still solved in flow order (ruling R1). A lake backs every reach that ends in it up to its level
//! ([`BANK_FREEBOARD_M`] above it), which is the one place the water of a reach may stand above the ground under it —
//! the other is the first knot of a reach that leaves a lake, where the water of that lake forms the reach's own start;
//! both are reported.
//!
//! **What is written down** (ruling 7): where the bank top of a reach lies deeper than [`BED_CUT_REPORT_M`] below the
//! ground it lies on — the deepest place and how deep — the water of it is in a cutting there, [`Levels::bed_cut`]. A
//! reach the terrain model has no height along is carried flat at the level it starts at, and reported.
//!
//! **The network the solve runs on** is the one [`crate::water::network::FlowNetwork::with_lines`] hands back: the
//! terrain is sampled along the line the corridor step moved the reach to, so a reach moved up a valley side follows the
//! ground it was moved to instead of standing above its own mouth. A reach the network cut
//! ([`crate::water::network::Reach::cut`]) is an end: nothing flows on from it, and it is solved like any other reach.
//!
//! No input makes it panic: a reach of no length is one knot, a terrain model with cells of no height fills those from
//! their neighbours, a reach whose every sample is missing is carried flat, and the work is linear in the length of the
//! reaches — bounded by [`MAX_SAMPLES`] knots each — with one pass over the reaches and the lakes to order them. The
//! result is the same for the same input.

use std::collections::{BTreeMap, BTreeSet};

use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::roadnet::NO_NODE;
use crate::validate::{Rule, Violation};
use crate::water::BANK_FREEBOARD_M;
use crate::water::beds::STREAM_SUNK_M;
use crate::water::network::{FlowNetwork, NodeRef, Reach};
use crate::water::stands::Caps;

/// How often the terrain is sampled along a reach, in metres: fine enough to find a scarp, coarse enough for a whole
/// map's water to stay a few hundred thousand samples (water plan Task 4).
pub const SAMPLE_M: f64 = 2.0;

/// How many knots a reach gets at most. A reach longer than [`SAMPLE_M`] × this is sampled further apart, so that a line
/// that is no line cannot buy unbounded work (the map of an 8 km terrain is far below it).
pub const MAX_SAMPLES: usize = 40_000;

/// The steepest a river's water surface runs where it can be helped, in degrees: Chernarus tilts its `river_24` pieces up to
/// 8.3° (section 9.1 of `docs/formats/rail-water-objects.md`). Where the ground falls faster the water comes down ahead of the
/// drop ([`crate::water::pieces::lowered_surface`]).
pub const RIVER_EASY_PITCH_DEG: f64 = 8.0;

/// The steepest a river's water surface is taken down ahead of a drop at, in degrees: where 8° would take it down too far.
pub const RIVER_MAX_PITCH_DEG: f64 = 15.0;

/// The steepest a river's water surface may run, in degrees: a rapid, where the water cannot come down ahead of the drop. A
/// river that stops dry between two waters looks worse than one steep piece. A profile that falls faster gets no water.
pub const RIVER_RAPID_PITCH_DEG: f64 = 30.0;

/// The steepest a stream's water surface may run, in degrees: Chernarus tilts its `stream_14` pieces up to 39° on the
/// steepest stretch and up to about 15° in a steep reach, so a stream follows its profile up to 35° and a steeper bed
/// gets no water (section 9.1, ruling 6). A creek lays the same pieces and keeps the same pitch.
pub const STREAM_MAX_PITCH_DEG: f64 = 35.0;

/// How far the water of a reach may give way before the solve says so, in metres (fix round 1, ruling 6): a lake backs a
/// reach up over the ground it fills, and a dip shallower than this is not worth a finding. The same metre is the most a
/// reach may end under the surface of the lake it flows into in silence (fix round 3, ruling R6).
pub const BACKWATER_REPORT_M: f64 = 0.5;

/// How deep the bank top of a reach must lie below the ground it lies on before the solve writes the place down, in
/// metres: below this a pool behind a sill and the noise of the terrain model are one (fix round 1, ruling 7).
pub const BED_CUT_REPORT_M: f64 = 0.1;

/// The part of a lake's outline whose ground lies below its water, before what arrives there is read: a tenth.
///
/// The water of a pond on a slope stands as high as its low side and not half way up the other: at the median of the
/// outline it would hang over the ground below it. The lowest place of all would be a ditch or a hole in the terrain model.
pub const SHORE_LOW_SHARE: f64 = 0.1;

/// How far below its shore a lake's level may be taken, in metres (ruling N1).
///
/// The shore is measured on the elevation data, which is a surface model: a shore with trees on it stands above the
/// water, and so does a bridge or a house drawn over the shore. The water that arrives at a lake is the better measure
/// of where its surface is, but only by so much: a lake is not a basin that empties itself for a stream that comes in
/// fifteen metres under its shore.
pub const LAKE_LOWER_MAX_M: f64 = 2.0;

/// A reach whose bank top lies below the ground it lies on.
#[derive(Debug, Clone, PartialEq)]
pub struct BedCut {
    /// The reach it is about.
    pub reach: String,
    /// How far along the reach it is deepest, in metres from where the water enters it.
    pub along_m: f64,
    /// How deep the bank top lies below the ground there, in metres.
    pub depth_m: f64,
}

/// The water surface and the bank top of every reach of a map, and the level of every lake.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Levels {
    /// The water surface of every reach that carries water, by its id, as knots in (metres from where the water enters
    /// the reach, metres of height) pairs in ascending order. A creek carries no surface and has no entry here.
    pub reach_surface: BTreeMap<String, Vec<(f64, f64)>>,
    /// The bank top of every reach the solve has a level for, creeks included, by its id, as knots in the same form. It
    /// is the profile the corridor plan's bank ties hold roads and tracks to.
    pub reach_bank_top: BTreeMap<String, Vec<(f64, f64)>>,
    /// The level of every lake that has one, by its id: a lake, a pond or a reservoir. The area of a river has no level of
    /// its own, and a lake the terrain model gives no height along its outline gets none either.
    pub lake_level: BTreeMap<String, f64>,
    /// The reaches whose bank top lies below the ground they lie on, by ascending reach id: the deepest place of each
    /// of them and how deep. The water of such a reach is in a cutting there.
    pub bed_cut: Vec<BedCut>,
    /// The stretches of a reach where a lake holds its water up, by the id of the reach, as (from, to) in metres from where
    /// the water enters it: the backwater of the lake it flows into, and the first stretch of an outflow, whose water is the
    /// lake's. There the water stands over its own ground and the banks are built for it without the limit of
    /// [`crate::water::beds::BANK_BUILD_MAX_M`] (review finding N8).
    pub backed: BTreeMap<String, Vec<(f64, f64)>>,
}

impl Levels {
    /// Whether a lake holds the water of the reach `reach` up at `along_m` metres from where the water enters it.
    #[must_use]
    pub fn is_backed_up(&self, reach: &str, along_m: f64) -> bool {
        self.backed.get(reach).is_some_and(|spans| {
            spans
                .iter()
                .any(|&(from, to)| along_m >= from && along_m <= to)
        })
    }

    /// The bank top of the reach `reach` at `along_m` metres from where the water enters it, in metres: the surface of
    /// the reach plus [`BANK_FREEBOARD_M`], and for a creek, which carries no surface, the top of its banks.
    ///
    /// `None` for a reach the solve does not know and for a position that is not a number. A position before the reach's
    /// start or past its end is read at that end.
    #[must_use]
    pub fn bank_top(&self, reach: &str, along_m: f64) -> Option<f64> {
        if !along_m.is_finite() {
            return None;
        }
        let knots = self.reach_bank_top.get(reach)?;
        let (&first, &last) = (knots.first()?, knots.last()?);
        if along_m <= first.0 {
            return Some(first.1);
        }
        if along_m >= last.0 {
            return Some(last.1);
        }
        // the knot the position falls on, and the one it falls before
        let after = knots.partition_point(|&(along, _)| along <= along_m);
        let (before, next) = (
            knots.get(after.saturating_sub(1))?,
            knots.get(after).unwrap_or(&last),
        );
        let span = next.0 - before.0;
        if !span.is_finite() || span <= 0.0 {
            return Some(next.1);
        }
        let t = (along_m - before.0) / span;
        Some(before.1 + (next.1 - before.1) * t)
    }
}

/// The bank top of `reach` over `base` as the solve would make it for a water that starts at the level `start`, as knots
/// in (metres along the reach, height) pairs: the profile before any lake backs it up. `None` for a reach of no samples.
pub(crate) fn profile_along(
    reach: &Reach,
    base: &Heightmap,
    start: f64,
) -> Option<Vec<(f64, f64)>> {
    let mut fit = Fit::of(reach, base)?;
    fit.solve(start);
    Some(fit.knots())
}

/// The water surface and the bank top along every reach of `net`, and the level of every lake, over the terrain `base`,
/// with what the solve had to give way on: [`Rule::WaterwayUphill`].
///
/// The network is the one the corridor step hands back (they are the lines the terrain is sampled along), and the terrain
/// is the map the water lies on. Every reach the solve has a level for gets a bank top; the reaches that carry water get
/// a surface as well.
#[must_use]
pub fn water_levels(net: &FlowNetwork, base: &Heightmap) -> (Levels, Vec<Violation>) {
    water_levels_under(net, base, &Caps::default())
}

/// [`water_levels`] with the water kept under the roads that are built: no bank top stands over `caps` where they say, and
/// no lake over its own, nor under its floor. It is the same solve, so the water still never rises on its way, and what lies downstream of a
/// lowered place starts from there; a map with no cap gets the levels of [`water_levels`].
///
/// `caps` are made from the levels of the same `net` on the same `base`, whose knots they name. The start of an outflow is
/// its lake's level, which has a cap of its own.
#[must_use]
pub fn water_levels_under(
    net: &FlowNetwork,
    base: &Heightmap,
    caps: &Caps,
) -> (Levels, Vec<Violation>) {
    let shores = lake_shores(net, base);
    let mut levels = Levels::default();
    let mut found: Vec<Violation> = Vec::new();
    let mut fits: Vec<Option<Fit>> = net
        .reaches
        .iter()
        .map(|reach| {
            let mut fit = Fit::of(reach, base)?;
            if let Some(caps) = caps.reaches.get(&reach.id) {
                fit.caps.clone_from(caps);
            }
            Some(fit)
        })
        .collect();
    let arriving = arriving_at(net);
    let into = into_lakes(net);
    let start_lake = start_lakes(net, &shores);
    for step in order(net, &arriving, &into, &start_lake) {
        match step {
            Step::Lake(index) => {
                let Some(lake) = net.lakes.get(index) else {
                    continue;
                };
                let Some(shore) = shores.get(index).copied().flatten() else {
                    continue;
                };
                let ups = into.get(index).map_or(&[][..], Vec::as_slice);
                // the lowest water that arrives here: a reach that leaves the lake and comes back is its own water
                let lowest = ups
                    .iter()
                    .filter(|up| start_lake.get(**up).copied().flatten() != Some(index))
                    .filter_map(|&up| fits.get(up).and_then(Option::as_ref).and_then(Fit::arrives))
                    .reduce(f64::min);
                let level = lowest
                    .map_or(shore, |lowest| shore.min(lowest - BANK_FREEBOARD_M))
                    .max(shore - LAKE_LOWER_MAX_M)
                    .min(caps.lakes.get(&lake.id).copied().unwrap_or(f64::INFINITY))
                    .max(
                        caps.lake_floors
                            .get(&lake.id)
                            .copied()
                            .unwrap_or(f64::NEG_INFINITY),
                    );
                levels.lake_level.insert(lake.id.clone(), level);
            }
            Step::Reach(index) => {
                let Some(_reach) = net.reaches.get(index) else {
                    continue;
                };
                let start = start_level(net, &levels, &fits, &arriving, &start_lake, index);
                let Some(fit) = fits.get_mut(index).and_then(Option::as_mut) else {
                    continue;
                };
                let from_lake = start_lake.get(index).copied().flatten().is_some();
                let start = start.map(|start| {
                    if from_lake {
                        start
                    } else {
                        fit.under(0, start)
                    }
                });
                if let Some(start) = start.filter(|start| start.is_finite()) {
                    fit.solve(start);
                }
            }
        }
    }
    settle(net, &start_lake, &mut fits, &mut levels, &mut found);
    levels.bed_cut.sort_by(|a, b| a.reach.cmp(&b.reach));
    (levels, found)
}

/// The final pass of the solve, over the reaches once their levels are known: the backwater of the lake a reach flows
/// into, the findings the water of the reach earns, the cut its bed takes, and the bank top and the surface it is left
/// with (rulings 2, 3, N1 and N2).
///
/// `levels.lake_level` has to be complete when this runs. A reach that lies below the lake it flows into from its first
/// knot on cannot be backed up to it — that water would flow uphill along all of the reach — so it is left as it is and
/// reported instead, and the report compares the water that arrives with the water of the lake, which is the same measure
/// the lake takes its level from (ruling R6).
fn settle(
    net: &FlowNetwork,
    start_lake: &[Option<usize>],
    fits: &mut [Option<Fit>],
    levels: &mut Levels,
    found: &mut Vec<Violation>,
) {
    for (index, reach) in net.reaches.iter().enumerate() {
        let lake = match &reach.downstream {
            Some(NodeRef::Lake(id)) => levels.lake_level.get(id).map(|level| (id.as_str(), *level)),
            Some(NodeRef::Reach(_, _)) | None => None,
        };
        let Some(fit) = fits.get_mut(index).and_then(Option::as_mut) else {
            continue;
        };
        // the lake the reach flows into backs its water up to its own level; a reach that lies below that along all of
        // itself still ends under the water, and that is said out loud (ruling N1)
        let mut short = None;
        if let Some((_, level)) = lake {
            if let Some(from) = backed_up(&mut fit.bank, level + BANK_FREEBOARD_M) {
                // the stretch from the knot before the first one raised: the bank top climbs to the lake's between them
                let first = fit
                    .along
                    .get(from.saturating_sub(1))
                    .copied()
                    .unwrap_or(0.0);
                let last = fit.along.last().copied().unwrap_or(first);
                levels
                    .backed
                    .entry(reach.id.clone())
                    .or_default()
                    .push((first, last));
            }
            // surface against surface: what the reach arrives at the shore with, against the water it arrives in, and
            // only once it is more than the backwater of a dip short — a lake released out of a loop never tried to meet
            // it, so the finding says what happens and not why (ruling R6)
            let margin = water_margin(reach.class);
            if let Some(surface) = fit.end().map(|end| end - margin)
                && surface < level - BACKWATER_REPORT_M
            {
                short = Some(level - surface);
            }
        }
        if fit.bank.is_empty() {
            // nothing to start at and nothing to follow: the reach has no level, and that is said out loud
            if fit.is_dark() {
                found.push(finding(
                    reach,
                    reach.points.first().copied(),
                    0.0,
                    "the terrain model has no height along it and no water arrives where it starts, so it gets no level",
                ));
            }
            continue;
        }
        if fit.is_dark() {
            found.push(finding(
                reach,
                reach.points.first().copied(),
                0.0,
                "the terrain model has no height along it, so its water is carried flat at the level it starts at",
            ));
        } else if let Some((above, knot)) = fit.backwater(water_margin(reach.class)) {
            let at = fit.along.get(knot).copied().unwrap_or(0.0);
            // the water of the first knot of an outflow is the lake's own, and it is the lake it leaves that puts it
            // there, not one it flows into (review finding N2)
            let what = if knot == 0 && start_lake.get(index).copied().flatten().is_some() {
                format!(
                    "the water stands {above:.1} m above its ground, which is the water of the lake it flows out of"
                )
            } else {
                format!(
                    "the water stands {above:.1} m above its ground, where the lake it flows into backs it up"
                )
            };
            found.push(finding(reach, reach.at(at / reach.length_m()), at, &what));
        }
        if let Some((id, _)) = lake
            && let Some(short) = short
        {
            found.push(finding(
                reach,
                reach.at(1.0),
                reach.length_m(),
                &format!(
                    "the water ends {short:.1} m below the surface of the lake {id} it flows into"
                ),
            ));
        }
        if let Some((depth, at)) = fit.cut() {
            levels.bed_cut.push(BedCut {
                reach: reach.id.clone(),
                along_m: at,
                depth_m: depth,
            });
        }
        // the water of the first knot of an outflow is the lake's own, standing over its ground: up to the second knot
        if start_lake.get(index).copied().flatten().is_some() {
            let first = fit.along.first().copied().unwrap_or(0.0);
            let second = fit.along.get(1).copied().unwrap_or(first);
            levels
                .backed
                .entry(reach.id.clone())
                .or_default()
                .push((first, second));
        }
        let bank = fit.knots();
        if !matches!(reach.class, WaterClass::Creek) {
            let surface: Vec<(f64, f64)> = bank
                .iter()
                .map(|&(along, z)| (along, z - BANK_FREEBOARD_M))
                .collect();
            levels.reach_surface.insert(reach.id.clone(), surface);
        }
        levels.reach_bank_top.insert(reach.id.clone(), bank);
    }
}

/// The finding that the water of `reach` had to give way, at `at` metres along it, about the place `place`.
fn finding(reach: &Reach, place: Option<Pt>, at: f64, what: &str) -> Violation {
    let at_place = place.unwrap_or((0.0, 0.0));
    Violation {
        rule: Rule::WaterwayUphill,
        at: at_place,
        message: format!(
            "{}: {what} (at {at:.0} m of {:.0} m)",
            reach.id,
            reach.length_m()
        ),
    }
}

/// The shore of every lake ([`low_of`] the terrain along the parts of its outline that lie on the map), by lake index: what a
/// lake's level starts from before the water that arrives there is read (spec 2026-11-28, 5.5, ruling N1).
///
/// `None` for a lake that has no level of its own (the area of a river) and for one the terrain model has no height
/// along.
#[must_use]
fn lake_shores(net: &FlowNetwork, base: &Heightmap) -> Vec<Option<f64>> {
    net.lakes
        .iter()
        .map(|lake| {
            if !lake.has_level() {
                return None;
            }
            let mut heights: Vec<f64> = Vec::new();
            for part in &lake.level_from {
                let (along, _places, ground) = samples(part, base);
                heights.extend(
                    along
                        .iter()
                        .zip(&ground)
                        .filter_map(|(_, height)| height.is_finite().then_some(*height)),
                );
            }
            heights.sort_by(f64::total_cmp);
            low_of(&heights)
        })
        .collect()
}

/// The height [`SHORE_LOW_SHARE`] of `sorted` lies below, read between the two next to it, or `None` when there is nothing to
/// read.
fn low_of(sorted: &[f64]) -> Option<f64> {
    let at = count_of(sorted.len().checked_sub(1)?) * SHORE_LOW_SHARE;
    let mut from = 0.0;
    for pair in sorted.windows(2) {
        if let &[a, b] = pair
            && at < from + 1.0
        {
            return Some(a + (b - a) * (at - from));
        }
        from += 1.0;
    }
    sorted.last().copied()
}

/// The reaches that arrive where each reach starts, by reach index: the ones whose water is drawn into it, and the ones
/// that end at the node it starts at — a fork has two reaches starting at one node and only the other one is named by the
/// reach that ends there, which is why the node is read too (fix round 3, ruling R4).
///
/// A reach the network cut is no source of water for what starts at its end, and a reach that ends in a lake is held to
/// that lake instead: it is no link between two reaches.
fn arriving_at(net: &FlowNetwork) -> Vec<Vec<usize>> {
    let places: BTreeMap<&str, usize> = net
        .reaches
        .iter()
        .enumerate()
        .map(|(index, reach)| (reach.id.as_str(), index))
        .collect();
    let mut arriving: Vec<Vec<usize>> = vec![Vec::new(); net.reaches.len()];
    // by the reach its water is drawn into
    for (index, reach) in net.reaches.iter().enumerate() {
        if reach.cut {
            continue;
        }
        let Some(NodeRef::Reach(id, _)) = &reach.downstream else {
            continue;
        };
        let Some(&down) = places.get(id.as_str()) else {
            continue;
        };
        if down == index {
            continue;
        }
        if let Some(list) = arriving.get_mut(down) {
            list.push(index);
        }
    }
    // by the node it starts at: a fork has two reaches starting at one node, and only the one the water was drawn into
    // is named above (fix round 3, ruling R4)
    let mut ends: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, reach) in net.reaches.iter().enumerate() {
        let node = reach.nodes[1];
        if node == NO_NODE || reach.cut || matches!(reach.downstream, Some(NodeRef::Lake(_))) {
            continue;
        }
        ends.entry(node).or_default().push(index);
    }
    for (index, reach) in net.reaches.iter().enumerate() {
        for &up in ends.get(&reach.nodes[0]).map_or(&[][..], Vec::as_slice) {
            let Some(list) = arriving.get_mut(index) else {
                continue;
            };
            if up != index && !list.contains(&up) {
                list.push(up);
            }
        }
    }
    arriving
}

/// The reaches that end in each lake, by lake index: the water that arrives at its shore.
fn into_lakes(net: &FlowNetwork) -> Vec<Vec<usize>> {
    let places: BTreeMap<&str, usize> = net
        .lakes
        .iter()
        .enumerate()
        .map(|(index, lake)| (lake.id.as_str(), index))
        .collect();
    let mut into: Vec<Vec<usize>> = vec![Vec::new(); net.lakes.len()];
    for (index, reach) in net.reaches.iter().enumerate() {
        let Some(NodeRef::Lake(id)) = &reach.downstream else {
            continue;
        };
        let Some(&lake) = places.get(id.as_str()) else {
            continue;
        };
        if let Some(list) = into.get_mut(lake) {
            list.push(index);
        }
    }
    into
}

/// The lake every reach starts in, by reach index: the one whose water holds the reach's first point, if it has a
/// level. An outflow starts at the level of the lake it leaves, so it is solved after that lake.
#[must_use]
fn start_lakes(net: &FlowNetwork, shores: &[Option<f64>]) -> Vec<Option<usize>> {
    net.reaches
        .iter()
        .map(|reach| {
            let at = reach.points.first().copied()?;
            net.lakes
                .iter()
                .enumerate()
                .find(|(index, lake)| {
                    shores.get(*index).copied().flatten().is_some() && lake.holds(at)
                })
                .map(|(index, _)| index)
        })
        .collect()
}

/// One thing the solve walks in order: a reach, or a lake after the reaches that flow into it and before the reaches
/// that leave it (rulings 1 and N1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The reach at this index of [`FlowNetwork::reaches`].
    Reach(usize),
    /// The lake at this index of [`FlowNetwork::lakes`].
    Lake(usize),
}

/// The reaches and the lakes of `net` in one topological order, from the sources downstream: a reach comes after the
/// reaches and the lake it starts from, and a lake after the reaches that flow into it (ruling N1).
///
/// One pass over the reaches and their joins and one over the lakes (Kahn's order). A reach that both leaves a lake and
/// returns to it is that lake's own water and measures nothing, so it puts no edge on the lake and no loop in the graph
/// (a mill race of one piece). A race of two pieces, or two lakes that feed each other, is a loop the network does not
/// cut: when the pass stalls, a lake on that loop is released instead of stalling everything below it, and the pass
/// carries on (ruling R1). A loop of reaches alone is still taken in the order of the network and logged.
fn order(
    net: &FlowNetwork,
    arriving: &[Vec<usize>],
    into: &[Vec<usize>],
    start_lake: &[Option<usize>],
) -> Vec<Step> {
    let reaches = net.reaches.len();
    let total = reaches.saturating_add(net.lakes.len());
    let mut after: Vec<Vec<usize>> = vec![Vec::new(); total];
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); total];
    let mut awaiting: Vec<usize> = vec![0; total];
    for (down, ups) in arriving.iter().enumerate() {
        for &up in ups {
            connect(&mut after, &mut before, &mut awaiting, up, down);
        }
    }
    for (lake, ups) in into.iter().enumerate() {
        let node = reaches.saturating_add(lake);
        for &up in ups {
            if start_lake.get(up).copied().flatten() == Some(lake) {
                continue;
            }
            connect(&mut after, &mut before, &mut awaiting, up, node);
        }
    }
    for (index, lake) in start_lake.iter().enumerate() {
        if let Some(lake) = *lake {
            connect(
                &mut after,
                &mut before,
                &mut awaiting,
                reaches.saturating_add(lake),
                index,
            );
        }
    }
    let mut ready: BTreeSet<usize> = awaiting
        .iter()
        .enumerate()
        .filter(|&(_, &count)| count == 0)
        .map(|(index, _)| index)
        .collect();
    let mut walked: Vec<bool> = vec![false; total];
    let mut order: Vec<Step> = Vec::with_capacity(total);
    loop {
        // when the pass has nothing ready it is stalled on a loop through a lake: release the lake on that loop, at the
        // lower of its shore and the water already solved that arrives at it, so that everything
        // below the loop is still solved in flow order — and so that what ends under it is reported instead of silently
        // climbing into it (ruling R1)
        let node = if let Some(node) = ready.iter().next().copied() {
            node
        } else if let Some(lake) = stalled_lake(net, &walked, &before, reaches) {
            let node = reaches.saturating_add(lake);
            if let Some(count) = awaiting.get_mut(node) {
                *count = 0;
            }
            tracing::warn!(
                "the water of the lake {} runs in a loop the network did not cut; its level is taken at the lower of \
                 its shore and the water already solved that arrives at it, and what ends under it is \
                 reported",
                net.lakes.get(lake).map_or("?", |lake| lake.id.as_str())
            );
            node
        } else {
            break;
        };
        ready.remove(&node);
        if let Some(slot) = walked.get_mut(node) {
            *slot = true;
        }
        if let Some(step) = step_of(node, reaches) {
            order.push(step);
        }
        for &down in after.get(node).map_or(&[][..], Vec::as_slice) {
            if let Some(count) = awaiting.get_mut(down) {
                *count = count.saturating_sub(1);
                if *count == 0 && !walked.get(down).copied().unwrap_or(true) {
                    ready.insert(down);
                }
            }
        }
    }
    // only a loop nothing could release is left: a loop of reaches, which the network cuts where it can

    // what a loop kept out is taken in the order of the network, the lakes first: an outflow that was left out must
    // still be solved after the lake it leaves, or it would start at a level the lake has not taken yet
    for was_lake in [true, false] {
        for (node, was) in walked.iter().enumerate() {
            if *was {
                continue;
            }
            let Some(step) = step_of(node, reaches) else {
                continue;
            };
            if matches!(step, Step::Lake(_)) != was_lake {
                continue;
            }
            let what = match step {
                Step::Reach(index) => net.reaches.get(index).map(|reach| reach.id.as_str()),
                Step::Lake(index) => net.lakes.get(index).map(|lake| lake.id.as_str()),
            };
            tracing::warn!(
                "{} is in a loop the network did not cut; its level is solved in the order of the network",
                what.unwrap_or("?")
            );
            order.push(step);
        }
    }
    order
}

/// The lake the pass releases when it stalls on a loop through a lake (ruling R1): a lake **on** the loop, never a lake
/// that only lies downstream of it (review finding m1).
///
/// The walk starts at the waiting lake with the smallest id and steps back over the nodes the pass still waits for,
/// taking the smallest of a node's waiting predecessors each time, until a node repeats: the stretch of the walk from
/// the repeat on is the loop, and its lake with the smallest id is released. A lake downstream of the loop waits on a
/// reach that waits on the loop, so it is on no walk back from itself and is solved after the loop, with the water that
/// arrives at it — releasing it there instead would keep it at its own shore and leave the water that
/// arrives at it standing under the surface. A loop of reaches alone holds no lake to release, and then the starting
/// lake is taken as it was.
///
/// Every choice is by the smallest index or the smallest id, out of the network's order, so that the same map gives the
/// same levels twice.
fn stalled_lake(
    net: &FlowNetwork,
    walked: &[bool],
    before: &[Vec<usize>],
    reaches: usize,
) -> Option<usize> {
    let waiting = |node: usize| !walked.get(node).copied().unwrap_or(true);
    let (start, _) = net
        .lakes
        .iter()
        .enumerate()
        .filter(|(index, _)| waiting(reaches.saturating_add(*index)))
        .min_by(|left, right| left.1.id.cmp(&right.1.id))?;
    let start_node = reaches.saturating_add(start);
    // the walk back, the node it is on and where in the walk each node was first met
    let mut place: Vec<Option<usize>> = vec![None; walked.len()];
    let mut path: Vec<usize> = vec![start_node];
    if let Some(slot) = place.get_mut(start_node) {
        *slot = Some(0);
    }
    let mut at = start_node;
    let mut closed = None;
    while closed.is_none() {
        let back = before
            .get(at)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .copied()
            .filter(|node| waiting(*node))
            .min();
        let Some(back) = back else {
            break;
        };
        if let Some(from) = place.get(back).copied().flatten() {
            closed = Some(from);
            break;
        }
        if let Some(slot) = place.get_mut(back) {
            *slot = Some(path.len());
        }
        path.push(back);
        at = back;
    }
    let looped: &[usize] = closed.and_then(|from| path.get(from..)).unwrap_or_default();
    let on_the_loop = net
        .lakes
        .iter()
        .enumerate()
        .filter(|(index, _)| looped.contains(&reaches.saturating_add(*index)))
        .min_by(|left, right| left.1.id.cmp(&right.1.id));
    Some(on_the_loop.map_or(start, |(index, _)| index))
}

/// The step of the node `node` of the order's node space: the reaches first, then the lakes.
fn step_of(node: usize, reaches: usize) -> Option<Step> {
    if node < reaches {
        Some(Step::Reach(node))
    } else {
        node.checked_sub(reaches).map(Step::Lake)
    }
}

/// The edge `from` → `to` of the order's graph, in both directions: `after` from a node to what it frees, `before`
/// from a node to what holds it back, which is the way the pass walks back to the loop it is stalled on.
fn connect(
    after: &mut [Vec<usize>],
    before: &mut [Vec<usize>],
    awaiting: &mut [usize],
    from: usize,
    to: usize,
) {
    if let (Some(list), Some(count)) = (after.get_mut(from), awaiting.get_mut(to)) {
        list.push(to);
        *count = count.saturating_add(1);
    }
    if let Some(list) = before.get_mut(to) {
        list.push(from);
    }
}

/// The level the reach `index` starts at (ruling 2): the lake it leaves, else the lowest level of the reaches that
/// arrive where it starts, else its own ground.
fn start_level(
    net: &FlowNetwork,
    levels: &Levels,
    fits: &[Option<Fit>],
    arriving: &[Vec<usize>],
    start_lake: &[Option<usize>],
    index: usize,
) -> Option<f64> {
    if let Some(lake) = start_lake.get(index).copied().flatten()
        && let Some(level) = net
            .lakes
            .get(lake)
            .and_then(|lake| levels.lake_level.get(&lake.id))
    {
        return Some(level + BANK_FREEBOARD_M);
    }
    let lowest = arriving
        .get(index)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|&up| fits.get(up).and_then(Option::as_ref).and_then(Fit::end))
        .reduce(f64::min);
    lowest.or_else(|| {
        fits.get(index)
            .and_then(Option::as_ref)
            .and_then(Fit::ground_start)
    })
}

/// One reach with its samples and the profile the solve makes of them.
struct Fit {
    /// How far each knot lies from where the water enters the reach, in metres, ascending.
    along: Vec<f64>,
    /// The ground at each knot, filled where the terrain model had no height for it; empty for a reach it has no height
    /// along at all.
    ground: Vec<f64>,
    /// How much deeper the end lies for being the end of a small stream, which is sunk into the ground, in metres.
    sunk_m: f64,
    /// The highest bank top at each knot for the roads that are built ([`Caps`]); empty where nothing caps the reach.
    caps: Vec<f64>,
    /// The bank top as the solve makes it, once [`Fit::solve`] has run.
    bank: Vec<f64>,
}

impl Fit {
    /// The samples of `reach` over `base`.
    ///
    /// `None` for a reach of no samples at all: no level can be fitted there, and none is made up.
    fn of(reach: &Reach, base: &Heightmap) -> Option<Fit> {
        let (along, _places, mut ground) = samples(&reach.points, base);
        if along.is_empty() {
            return None;
        }
        // the bank of a reach on a cross slope: the lower of its two bank tops holds the level down, so the water comes
        // down the slope instead of a wall going up beside it (water plan Task 5, ruling I5)
        let sunk_m = if crate::water::beds::is_small(reach) {
            let mut plain = ground.clone();
            lower_to_the_crest(&along, reach, base, 0.0, &mut plain);
            lower_to_the_crest(&along, reach, base, -STREAM_SUNK_M, &mut ground);
            match (plain.last(), ground.last()) {
                (Some(plain), Some(sunk)) if (plain - sunk).is_finite() => {
                    (plain - sunk).clamp(0.0, STREAM_SUNK_M)
                }
                _ => 0.0,
            }
        } else {
            // the water of a wide one stands no higher than the ground on its lower side
            lower_to_the_crest(&along, reach, base, BANK_FREEBOARD_M, &mut ground);
            0.0
        };
        // a reach the terrain model has no height along at all has no ground to follow; its neighbours' gaps it fills
        if ground.iter().any(|height| height.is_finite()) {
            fill_gaps(&mut ground);
        } else {
            ground.clear();
        }
        Some(Fit {
            along,
            ground,
            sunk_m,
            caps: Vec::new(),
            bank: Vec::new(),
        })
    }

    /// `height`, or the cap of the knot `index` where that is lower.
    fn under(&self, index: usize, height: f64) -> f64 {
        self.caps.get(index).map_or(height, |cap| height.min(*cap))
    }

    /// Whether the terrain model has no height along the reach.
    fn is_dark(&self) -> bool {
        self.ground.is_empty()
    }

    /// The bank top the reach ends at, once it is solved.
    fn end(&self) -> Option<f64> {
        self.bank.last().copied()
    }

    /// The bank top a lake takes the reach to end at: a small stream lies in the ground for its looks, and that does not
    /// lower a lake.
    fn arrives(&self) -> Option<f64> {
        self.end().map(|end| end + self.sunk_m)
    }

    /// The ground where the reach starts: what a source starts at.
    fn ground_start(&self) -> Option<f64> {
        self.ground.first().copied().filter(|z| z.is_finite())
    }

    /// Makes the profile of the reach (ruling 3): the running minimum of its own ground from the level `start` at, so
    /// that no knot stands above its own ground nor above the knot before it. The samples are the terrain's own, with no
    /// smoothing: a hole in the terrain model is the ground the water runs in, and water above raw ground would be a
    /// claim the terrain does not support (fix round 3, ruling R2).
    fn solve(&mut self, start: f64) {
        let count = self.along.len();
        if self.is_dark() {
            // no ground to follow: the water is carried flat at the level it starts at
            self.bank = (0..count)
                .scan(start, |level, index| {
                    *level = self.under(index, *level);
                    Some(*level)
                })
                .collect();
            return;
        }
        let mut bank: Vec<f64> = Vec::with_capacity(count);
        bank.push(start);
        for index in 1..count {
            let ground = self.ground.get(index).copied().unwrap_or(start);
            let above = bank.last().copied().unwrap_or(start);
            bank.push(self.under(index, above.min(ground)));
        }
        self.bank = bank;
    }

    /// The most the water of the reach stands above its own ground, and the knot it does so at, once that is more than
    /// [`BACKWATER_REPORT_M`]: `margin` is what the water of its class stands below its bank top, so the surface of a
    /// river or a stream and the bed top of a creek, which carries no water, are compared with the ground (ruling 6).
    fn backwater(&self, margin: f64) -> Option<(f64, usize)> {
        let mut worst: Option<(f64, usize)> = None;
        for (index, &bank) in self.bank.iter().enumerate() {
            let Some(&ground) = self.ground.get(index) else {
                continue;
            };
            let above = bank - margin - ground;
            if worst.is_none_or(|(highest, _)| above > highest) {
                worst = Some((above, index));
            }
        }
        worst.filter(|(above, _)| *above > BACKWATER_REPORT_M)
    }

    /// The deepest place the bank top of the reach lies below the ground it lies on, and where, once that is more than
    /// [`BED_CUT_REPORT_M`] (ruling 7).
    fn cut(&self) -> Option<(f64, f64)> {
        let mut deepest: Option<(f64, f64)> = None;
        for (index, &bank) in self.bank.iter().enumerate() {
            let Some(&ground) = self.ground.get(index) else {
                continue;
            };
            let depth = ground - bank;
            if deepest.is_none_or(|(most, _)| depth > most) {
                deepest = Some((depth, self.along.get(index).copied().unwrap_or(0.0)));
            }
        }
        deepest.filter(|(depth, _)| *depth > BED_CUT_REPORT_M)
    }

    /// The bank top as knots of (how far along the reach, the height there).
    fn knots(&self) -> Vec<(f64, f64)> {
        self.along
            .iter()
            .zip(&self.bank)
            .map(|(&along, &z)| (along, z))
            .collect()
    }
}

/// How far the water of a reach of `class` stands below its bank top, in metres: the freeboard of a reach that carries
/// water, and nothing for a creek, whose bank top is the top of its dry bed.
fn water_margin(class: WaterClass) -> f64 {
    match class {
        WaterClass::River | WaterClass::Stream => BANK_FREEBOARD_M,
        WaterClass::Creek => 0.0,
    }
}

/// Raises the end of `bank` to `top`: the lake the reach flows into backs its water up over the ground that lies below
/// the lake's level (ruling 5). The profile is non-increasing, so the knots below `top` are a stretch at its end.
///
/// Nothing is raised when the whole reach lies below `top`: there is no ground of the lake's level along the reach at
/// all, and raising its start would put its water above the level it arrives with. Such a reach is reported instead. The
/// index of the first knot raised is returned.
fn backed_up(bank: &mut [f64], top: f64) -> Option<usize> {
    let from = bank
        .iter()
        .position(|&z| z < top)
        .filter(|from| *from > 0)?;
    for z in bank.iter_mut().skip(from) {
        *z = top;
    }
    Some(from)
}

/// Brings the ground of the knots down so that the bank top stands at most `over` metres over the ground of every vertex of
/// the crest of the banks, where that vertex lies: the crest stands on the first vertices outside the bed on this grid
/// ([`crest_ground`], the same place the carve builds it), and no bank stands more than that above its own ground, so a
/// reach on a cross slope comes down the slope instead of a wall going up beside it (water plan Task 5, ruling I5, review
/// finding N8).
///
/// A vertex binds the profile at its own place along the reach (review finding R1): the bank top there is read between the two
/// knots around it, so it limits the knot after it to its own limit `c`, and the knot before it to what the line from that
/// knot to the knot after it still needs to pass at or under `c` where the vertex lies. The one after it is the one the
/// water gets to from the one before it, so a vertex further down a steep reach never pulls the level further up down
/// more than its own place asks for, and the bank top between two knots never stands over what the vertex allows (a
/// steep reach fell in steps of up to 20 m between two knots when only the nearest knot was limited).
///
/// This only ever lowers a sample, and so only ever lowers a level: where a lake backs a reach up the bank may still be
/// higher ([`Levels::backed`]), and the levels of a flat reach do not move at all.
fn lower_to_the_crest(
    along: &[f64],
    reach: &Reach,
    base: &Heightmap,
    over: f64,
    ground: &mut [f64],
) {
    let crest = crate::water::beds::crest_ground(base, reach);
    if crest.is_empty() || along.len() != ground.len() {
        return;
    }
    let limit = |height: f64| height + over;
    // the vertices past the last knot limit the last one, and the ones before the first limit the first
    let last = along.len().saturating_sub(1);
    let last_at = along.get(last).copied().unwrap_or(0.0);
    let past = crest.partition_point(|&(at, _)| at < last_at);
    for &(_, height) in crest.get(past..).unwrap_or(&[]) {
        if let Some(slot) = ground.get_mut(last) {
            *slot = slot.min(limit(height));
        }
    }
    // the intervals from the last to the first: the knot after an interval is final once its own interval is done
    for knot in (0..last).rev() {
        let (Some(&from), Some(&to)) = (along.get(knot), along.get(knot + 1)) else {
            continue;
        };
        let start = if knot == 0 {
            0
        } else {
            crest.partition_point(|&(at, _)| at < from)
        };
        let end = crest.partition_point(|&(at, _)| at < to);
        let inside = crest.get(start..end).unwrap_or(&[]);
        // the knot after: at most the lowest limit of the interval
        let lowest = inside
            .iter()
            .map(|&(_, height)| limit(height))
            .reduce(f64::min);
        let Some(lowest) = lowest else {
            continue;
        };
        let next = match ground.get_mut(knot + 1) {
            Some(slot) => {
                *slot = slot.min(lowest);
                *slot
            }
            None => continue,
        };
        // the knot before: the line from it to the knot after passes every vertex at or under its limit
        let span = to - from;
        for &(at, height) in inside {
            let c = limit(height);
            let t = if span > 0.0 { (at - from) / span } else { 0.0 };
            if !(0.0..1.0).contains(&t) {
                continue;
            }
            let bound = c + t / (1.0 - t) * (c - next).max(0.0);
            if let Some(slot) = ground.get_mut(knot) {
                *slot = slot.min(bound);
            }
        }
    }
}

/// The knots along the line `points`: where each lies, in metres from the first, and the ground there of `base`.
///
/// They are every [`SAMPLE_M`] metres, the first and the last of the line among them, and never more than
/// [`MAX_SAMPLES`] of them: a longer line is sampled further apart. A knot the terrain model has no height for is a
/// number that is not one, which the fit fills from its neighbours ([`fill_gaps`]); a line of no length is one knot.
#[must_use]
fn samples(points: &[Pt], base: &Heightmap) -> (Vec<f64>, Vec<Pt>, Vec<f64>) {
    let Some(&first) = points.first() else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    if points.len() < 2 {
        return (
            vec![0.0],
            vec![first],
            vec![f64::from(base.sample(first.0, first.1).height)],
        );
    }
    let length: f64 = points
        .windows(2)
        .map(|pair| match pair {
            &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .filter(|length| length.is_finite())
        .sum();
    if !length.is_finite() || length <= 0.0 {
        return (
            vec![0.0],
            vec![first],
            vec![f64::from(base.sample(first.0, first.1).height)],
        );
    }
    // a line too long for the sample bound is sampled further apart, and the work stays bounded
    let step = (length / count_of(MAX_SAMPLES)).max(SAMPLE_M);
    let knots = knot_count(length, step);
    let mut along: Vec<f64> = Vec::with_capacity(knots);
    for knot in 0..knots {
        let at = step * count_of(knot);
        along.push(at.min(length));
    }
    if along.last().is_some_and(|&last| last < length - 1e-9) {
        along.push(length);
    }
    let mut places: Vec<Pt> = Vec::with_capacity(along.len());
    let mut ground: Vec<f64> = Vec::with_capacity(along.len());
    let mut segment = 0_usize;
    let mut met = 0.0;
    for &wanted in &along {
        let mut met_place: Option<Pt> = None;
        while let Some(pair) = points.get(segment..segment.saturating_add(2)) {
            let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                break;
            };
            let span = (b.0 - a.0).hypot(b.1 - a.1);
            if !span.is_finite() || span <= 0.0 {
                segment = segment.saturating_add(1);
                continue;
            }
            if met + span >= wanted - 1e-9 {
                let t = ((wanted - met) / span).clamp(0.0, 1.0);
                met_place = Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
                break;
            }
            met += span;
            segment = segment.saturating_add(1);
        }
        let at = met_place
            .or_else(|| points.last().copied())
            .unwrap_or(first);
        places.push(at);
        ground.push(f64::from(base.sample(at.0, at.1).height));
    }
    (along, places, ground)
}

/// How many knots a reach of `length` metres is sampled at, the lattice being `step` metres.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the count is bounded by MAX_SAMPLES, and the step is positive"
)]
fn knot_count(length: f64, step: f64) -> usize {
    ((length / step).floor().max(0.0) as usize).saturating_add(1)
}

/// `count` as a number of whole things: the sample bound and the knot indices, both far below 2^53.
#[expect(
    clippy::cast_precision_loss,
    reason = "the counts are bounded by MAX_SAMPLES and the knots by it, both far below 2^53"
)]
fn count_of(count: usize) -> f64 {
    count as f64
}

/// Replaces the knots of `ground` that are not a number by the knot before them, or by the first knot after them where
/// the gap begins the series: a terrain model with a cell it has no height for is a gap, not a level.
fn fill_gaps(ground: &mut [f64]) {
    let mut last: Option<f64> = None;
    for value in ground.iter_mut() {
        if value.is_finite() {
            last = Some(*value);
        } else if let Some(last) = last {
            *value = last;
        }
    }
    // a gap before the first height is filled from behind
    let first = ground
        .iter()
        .copied()
        .find(|value| value.is_finite())
        .unwrap_or(0.0);
    for value in ground.iter_mut() {
        if !value.is_finite() {
            *value = first;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{backed_up, low_of};

    #[test]
    fn the_low_part_of_a_shore() {
        assert_eq!(low_of(&[]), None);
        assert_eq!(low_of(&[1.0]), Some(1.0));
        let near =
            |sorted: &[f64], want: f64| low_of(sorted).is_some_and(|z| (z - want).abs() < 1e-9);
        assert!(near(&[1.0, 2.0], 1.1));
        let shore: Vec<f64> = (0..=20).map(f64::from).collect();
        assert!(near(&shore, 2.0));
    }

    #[test]
    fn a_lake_backs_the_end_of_a_reach_up_to_its_own_level() {
        // a profile that comes down to the shore is held at the lake's bank top over the ground below it
        let mut bank = vec![110.0, 108.0, 106.0, 104.0, 103.0];
        backed_up(&mut bank, 105.0);
        assert_eq!(bank, vec![110.0, 108.0, 106.0, 105.0, 105.0]);
        // a profile that already stands above it is left alone
        let mut high = vec![110.0, 109.0, 108.0];
        backed_up(&mut high, 105.0);
        assert_eq!(high, vec![110.0, 109.0, 108.0]);
        // the whole reach below the lake: its start is the level it arrives with, and nothing is raised
        let mut low = vec![104.0, 103.0, 102.0];
        backed_up(&mut low, 105.0);
        assert_eq!(low, vec![104.0, 103.0, 102.0]);
    }
}
