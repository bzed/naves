// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The beds the water digs (spec 2026-11-28, 5.4 and 5.7; water plan Task 5): the channel of every reach and the bed
//! and the shore of every lake, carved into the terrain, and which vertices they set.
//!
//! **Every reach is dug over its whole length**, on the line the network has it on — the moved one where the corridor
//! step moved it — from the reach's [`Channel`]: a level bed [`Channel::bed_m`] wide, its banks at the class's
//! [`Channel::bank_slope`], and the bank top of [`Levels::bank_top`] at the top of the banks. The bed lies
//! [`Channel::depth_m`] below the bank top, and the water surface
//! [`BANK_FREEBOARD_M`] below it (ruling F2). Where the
//! bank top stands above the ground the banks are built up, where it stands below the channel is cut, and beyond the top
//! of the banks the cut goes on at the class's slope up to the ground — as far as [`MAX_CUT_REACH_M`] from the centre,
//! so that a reach through a spur cannot take the whole spur with it.
//!
//! **A bank is allowed, but low** (fix round 1, ruling I5). The level solve reads the lower of a reach's two bank tops,
//! so a reach on a cross slope comes down instead of a wall going up beside it; the level solve lowers each knot to the lowest
//! ground at the crest where it really stands on the grid (the first vertices outside the bed, on both sides) plus
//! [`BANK_BUILD_MAX_M`], and what is left to build is capped at that above the vertex's own ground — except where the
//! level solve says a lake backs the reach up ([`Levels::is_backed_up`]), where the bank stands as high as the lake needs
//! (review finding N8). A bank that was built falls away outside the channel at the class's slope to the ground, and the
//! cut beyond it starts at the crest, so no ditch is left behind a bank on a fine grid (N10).
//!
//! **The bed is dug deeper where a reach falls fast** (re-review round 3, finding R1): the bed vertices take the bank top where
//! they lie less the depth, and the ground a mesh reads on the centre line between them is only the bank top less the
//! depth where the profile is straight. Where the bank top falls faster than a straight line, at a step of the profile
//! or at a bend of it, `dig_centre` reads the ground at every place of the line where it can be highest over the water
//! (the lines of the grid, both diagonals of the cells, the knots of the bank top and half way between) by the bilinear
//! reading and by the triangles of either diagonal, and lowers the vertices of the bed among the four corners by what it
//! stands over the bank top less the channel's depth (S1: the bed keeps its full depth, so the water on it keeps its own). Nothing else changes, and a bed is never raised by it.
//!
//! **The bank of a river rises evenly** with the distance from its line, from the floor on: a floor that ends where a vertex
//! lies outside the bed would step from vertex to vertex on a river aslant to the grid, and its shore with it. That is so for a
//! bed of 12 m or more on a grid coarser than the bank is wide.
//!
//! **A bed narrower than two cells** cannot be shaped exactly on the terrain grid: it is a V of one cell width at the bed
//! depth instead, and it is counted in [`Carved::narrow`] per class (spec 5.4). The V takes every vertex of the cells the
//! centre line crosses, so that a line drawn between two rows of vertices or on a diagonal has its bed on both sides of it
//! and the ground under the water is no higher than the bed (review finding I6).
//!
//! **A lake** is lowered to its level less the lake's depth inside its outline. Its shore runs at [`SHORE_RUN`] (1:5) for
//! its first [`SHORE_SHALLOW_M`] metres — which drop 1 m — and then at [`SHORE_RUN_DEEP`] (1:2) down to the bed (spec 5.5,
//! ruling 5; water plan Task 5, fix round 1, ruling M2), so a bed 3 m deep is reached 9 m inside the outline and the bed
//! is flat beyond that. An island stays land, and an intermittent lake gets no bed at all.
//!
//! **An open end runs out**: where a reach starts from nothing or stops, its bed comes up to the ground, so that the last piece
//! of water can end in the ground.
//!
//! **A sill keeps the shore of a lake whole** where a small stream meets it: over the last `SILL_M` metres the bed of the
//! stream rises to just over the lake, and what the lake's planes still need there is raised as far as `sill_allowed` lets it.
//!
//! **The lowest claim wins a vertex** (ruling 4): where two reaches meet, the lower of their beds is the ground at the
//! vertices both of them cover, so that no wall of ground is left in the mouth of a confluence.
//!
//! **The water holds the ground it dug** (ruling F14), but only the bed, the banks within the channel's own top width and
//! every vertex in a lake's water, also one whose ground already lies below the bed (N12). The crest ring and the apron
//! outside the top width are dug or built but not held ([`Carved::ring`]): a road or track may shape them, and the build
//! reports where that leaves them under the surface (N9). The vertices a bed set come back in [`Carved::held`], one flag per
//! vertex of [`Heightmap::h`], for `conform_held` to hold them against the roads and the railways: water, then rails,
//! then roads (design 5.7). The channels themselves come back as [`RoadStrip`]s, [`CHANNEL_RANK`] above a railway's
//! strip, for the banks between a channel and a road or track beside it (corridor plan Task 19).
//!
//! No input makes it panic: a reach of one point, a bank top that is not a number, a channel of no depth and a lake of
//! no outline are all carried, the work is bounded by the box of each reach and of each lake plus what their banks reach,
//! and the output is the same for the same input.

use std::collections::{BTreeMap, BTreeSet};

use crate::corridor::{Channel, Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::lot::segment_distance;
use crate::profile::{CHANNEL_RANK, RoadStrip};
use crate::validate::{Rule, Violation};
use crate::water::crossings::{
    CROSSING_REACH_MAX_M, FORD_RAMP_RUN, ReachSpan, SpanKind, Spans, ford_depth,
};
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, Lake, LakeNodes, Reach};
use crate::water::pieces::{LAKE_GROUND_ABOVE_M, LakePlanes, lake_leaks, sill_allowed};
use crate::water::{BANK_FREEBOARD_M, DEFAULT_LAKE_DEPTH_M, SWIM_DEPTH_M};

/// How far from the centre line of a channel its cut may reach, in metres: beyond the top of its banks a cutting goes
/// up to the original ground at the class's slope, and a reach that crosses a spur would otherwise take the ridge with
/// it. Only the deepest cuts are stopped by it — a river's own top width is 21 m — so the limit is generous on purpose;
/// what it leaves is a face, and the bed cut of the reach reports the place ([`Levels::bed_cut`]).
pub const MAX_CUT_REACH_M: f64 = 30.0;

/// How deep a cut counts as a deep one, in metres (ruling 3): the number of them and the deepest are what a report says
/// about the cuttings the water makes ([`Carved::deep_cuts`], [`Carved::deepest_cut_m`]; water plan Task 8).
pub const DEEP_CUT_M: f64 = 5.0;

/// How many metres a lake's shore runs for every metre it rises over the first [`SHORE_SHALLOW_M`] metres of it: 1:5
/// (spec 5.5, ruling 5).
pub const SHORE_RUN: f64 = 5.0;

/// How far from its outline a lake's shore runs at [`SHORE_RUN`], in metres: the first 5 m of it, which drop 1 m
/// (water plan Task 5, fix round 1, ruling M2).
pub const SHORE_SHALLOW_M: f64 = 5.0;

/// How many metres a lake's shore runs for every metre it rises below that first part and down to the bed: 1:2, so that
/// a lake of the usual 3 m reaches its bed 9 m inside instead of 15 (water plan Task 5, fix round 1, ruling M2).
pub const SHORE_RUN_DEEP: f64 = 2.0;

/// How far a bank may be built up above its own ground, in metres (water plan Task 5, ruling I5): the water of a reach
/// comes down to its lower bank instead of a wall going up beside it ([`crate::water::levels`]), so what is left to build
/// is low, and a low bank is allowed. Beyond the top of the banks a bank falls away at the class's slope to the ground.
pub const BANK_BUILD_MAX_M: f64 = 1.0;

/// The widest bed of a small stream, in metres: the narrowest `stream_14` of Chernarus covers 8.8 m, and what is narrower gets
/// the streambed pieces and a channel that is a V ([`is_small`]).
pub const SMALL_BED_MAX_M: f64 = 8.0;

/// How far the bank top of a small stream lies under the lowest ground beside it, in metres: the water lies in the ground, and
/// no bank is built up for it.
pub const STREAM_SUNK_M: f64 = 0.3;

/// How far from its line the ground beside a small stream holds its water down, in metres: the half width of the narrower
/// streambed pieces, whose edges have to lie in the ground.
pub const STREAM_BESIDE_M: f64 = 6.0;

/// The rise over run of the V of a small stream from its bed up to [`V_TOP_M`] over the bank top; above that the class's own
/// slope goes on.
pub const V_SLOPE: f64 = 0.45;

/// How far over the bank top the V goes on, in metres.
pub const V_TOP_M: f64 = 0.7;

/// The least share of a reading the vertices of the bed must carry for a small stream to be dug deeper there: less would dig
/// them out of all proportion.
const NARROW_SHARE_MIN: f64 = 0.5;

/// Half the width of the floor of the V, in metres.
pub const V_FLOOR_M: f64 = 0.5;

/// Whether `reach` is a small stream: a stream or a creek whose bed is narrower than [`SMALL_BED_MAX_M`].
#[must_use]
pub fn is_small(reach: &Reach) -> bool {
    reach.class != WaterClass::River && figures(reach.channel).0 < SMALL_BED_MAX_M
}

/// The height of the V of a small stream `distance` metres from its line, over a bed at `bed` and a bank top at `bank_top`.
fn v_height(distance: f64, bed: f64, bank_top: f64, slope: f64) -> f64 {
    let out = (distance - V_FLOOR_M).max(0.0);
    let gentle = ((bank_top + V_TOP_M - bed) / V_SLOPE).max(0.0);
    bed + out.min(gentle) * V_SLOPE + (out - gentle).max(0.0) * slope
}

/// Half the width of the narrowest bed of a river that gets even banks, in metres: in a narrower one the banks of both sides
/// would leave no floor of a cell.
const EVEN_BANK_MIN_M: f64 = 3.3;

/// How far outside the edge of the bed such a bank reaches the bank top, in metres: the water keeps its width with it.
const EVEN_BANK_OUT_M: f64 = 1.6;

/// How much a vertex must change, in metres, before the bed holds it: a vertex the carve leaves within this of its own
/// ground is the ground's and not the bed's.
pub const HELD_TOL_M: f64 = 0.05;

/// How many of the deepest cuts [`Carved::deepest`] holds.
pub const DEEPEST_CUTS: usize = 10;

/// The kind of water whose bed moved the ground at a vertex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BedKind {
    /// The bed and the banks of a river.
    River,
    /// Those of a stream.
    Stream,
    /// Those of a creek.
    Creek,
    /// The bed and the shore of a lake, and the ground its planes raised.
    Lake,
}

impl BedKind {
    fn of(class: WaterClass) -> BedKind {
        match class {
            WaterClass::River => BedKind::River,
            WaterClass::Stream => BedKind::Stream,
            WaterClass::Creek => BedKind::Creek,
        }
    }
}

/// What the carve dug away and built up for one kind of water, in cubic metres.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct Moved {
    /// Dug away.
    pub cut_m3: f64,
    /// Built up.
    pub fill_m3: f64,
}

/// The deepest cut of one reach or lake.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DeepCut {
    /// Where, in map metres.
    pub x: f64,
    /// Where, in map metres.
    pub y: f64,
    /// How far under the original ground, in metres.
    pub depth_m: f64,
    /// The id of the reach or the lake.
    pub water: String,
    /// Its kind.
    pub kind: BedKind,
}

/// What [`carve`] made: the terrain with its beds, and what the carve took and set.
#[derive(Debug, Clone, PartialEq)]
pub struct Carved {
    /// The terrain with the beds dug into it; [`Heightmap::h`] keeps its length.
    pub heightmap: Heightmap,
    /// One flag per vertex of [`Heightmap::h`], in the same order: the vertices a bed set, which `conform_held` holds
    /// against the roads and the railways (ruling F14).
    pub held: Vec<bool>,
    /// The reaches whose bed is narrower than two cells, by class: their bed is a V of one cell width (spec 5.4).
    pub narrow: BTreeMap<WaterClass, usize>,
    /// What the carve dug away, in cubic metres: every vertex counts for the square of a cell.
    pub cut_m3: f64,
    /// What it built up, in cubic metres, by the same measure.
    pub fill_m3: f64,
    /// The channels as strips, one per reach that has a level: its bed as the strip's line, the class's bank slope as
    /// its side and [`CHANNEL_RANK`] so that it holds the ground against a road and a railway. They carry no road slots,
    /// and no height solve reads them yet (corridor plan Task 19).
    pub strips: Vec<RoadStrip>,
    /// The vertices of the crest of a bank beyond the channel's own top width, not held, in ascending order, with the height of
    /// the water surface they keep in: a road or a track may shape them, and where the ground ends under the surface the build
    /// reports it as the water's finding (review finding N9). A creek has no entry: it carries no water, so there is no surface
    /// that its bank could end under; the bank top of a creek is the top of its dry bed.
    pub ring: Vec<(usize, f64)>,
    /// How many vertices were cut deeper than [`DEEP_CUT_M`].
    pub deep_cuts: usize,
    /// The deepest cut of the map, in metres: 0 where nothing was cut that deep.
    pub deepest_cut_m: f64,
    /// [`Carved::cut_m3`] and [`Carved::fill_m3`] by the kind of water that moved the ground; every kind has an entry.
    pub moved: BTreeMap<BedKind, Moved>,
    /// How many reaches and lakes have a vertex cut deeper than [`DEEP_CUT_M`].
    pub deep_cut_waters: usize,
    /// The deepest vertex of the [`DEEPEST_CUTS`] reaches and lakes that cut deepest, deeper than [`DEEP_CUT_M`], deepest
    /// first: one place for each water, so that one cutting is not the whole list.
    pub deepest: Vec<DeepCut>,
}

/// Which ends of each reach are where the water starts or stops: a node of OpenStreetMap that no other reach has, in no
/// lake, and at the lower end nothing is flowed into. An end with a negative id is where the line is cut at the map's edge,
/// and one with no node (`NO_NODE`) where it is cut at a lake's shore: the water goes on there. No bank is cut behind a
/// start or a stop ([`Behind`]).
pub(super) fn open_ends(net: &FlowNetwork) -> BTreeMap<&str, [bool; 2]> {
    let mut at_node: BTreeMap<i64, usize> = BTreeMap::new();
    for node in net.reaches.iter().flat_map(|reach| reach.nodes) {
        if node >= 0 {
            let ends = at_node.entry(node).or_default();
            *ends = ends.saturating_add(1);
        }
    }
    let lakes = LakeNodes::of(&net.lakes);
    net.reaches
        .iter()
        .map(|reach| {
            let open = |end: usize| {
                let point = if end == 0 {
                    reach.points.first()
                } else {
                    reach.points.last()
                };
                let alone = reach.nodes.get(end).is_some_and(|&node| {
                    node >= 0 && at_node.get(&node).is_some_and(|&ends| ends < 2)
                });
                alone
                    && (end == 0 || reach.downstream.is_none())
                    && point.is_some_and(|&p| lakes.hold(p).is_none())
            };
            (reach.id.as_str(), [open(0), open(1)])
        })
        .collect()
}

/// What is known of the two ends of a reach: which are open ([`open_ends`]), and how high its sill at a lake is ([`lake_sills`]).
type Ends = ([bool; 2], [Option<f64>; 2]);

/// How far the bed of each small stream rises at its start and at its end where that lies at the shore of a lake that gets
/// water, in metres: up to [`LAKE_GROUND_ABOVE_M`] over the lake. The channel would else cut the shore the lake's sheet ends in.
fn lake_sills<'a>(
    net: &'a FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
) -> BTreeMap<&'a str, [Option<f64>; 2]> {
    let lakes = LakeNodes::of(&net.lakes);
    let laid: BTreeSet<&str> = planes.planes.iter().map(|p| p.lake.as_str()).collect();
    net.reaches
        .iter()
        .filter(|reach| is_small(reach))
        .filter_map(|reach| {
            let rise = |end: usize| {
                let (point, along) = if end == 0 {
                    (reach.points.first(), 0.0)
                } else {
                    (reach.points.last(), reach.length_m())
                };
                let lake = net.lakes.get(lakes.hold(*point?)?)?;
                let level = levels.lake_level.get(&lake.id)?;
                let floor = levels.bank_top(&reach.id, along)? - figures(reach.channel).1;
                laid.contains(lake.id.as_str())
                    .then_some(level + LAKE_GROUND_ABOVE_M - floor)
            };
            let sills = [rise(0), rise(1)];
            (sills != [None, None]).then_some((reach.id.as_str(), sills))
        })
        .collect()
}

/// What lies behind the open ends of a reach: beyond the plane square to the line at such an end, only the channel itself is
/// rounded off, and the ground is not cut (water plan Task 8). A source at the foot of a steep slope would otherwise dig
/// the cut of its banks back into it.
struct Behind {
    /// For each open end: the end, the direction that leads out of the reach there, and the metres along the reach.
    ends: [Option<(Pt, Pt, f64)>; 2],
}

impl Behind {
    fn of(points: &[Pt], length: f64, open: [bool; 2]) -> Behind {
        // the end, the way out of the reach there (from the next point that is not the end itself) and its metres
        let out = |end: Pt, inner: Option<&Pt>, along: f64| {
            inner.map(|inner| (end, (end.0 - inner.0, end.1 - inner.1), along))
        };
        let apart = |end: Pt| move |p: &&Pt| (p.0 - end.0).hypot(p.1 - end.1) > 0.0;
        let first = points
            .first()
            .filter(|_| open[0])
            .and_then(|&end| out(end, points.iter().find(apart(end)), 0.0));
        let last = points
            .last()
            .filter(|_| open[1])
            .and_then(|&end| out(end, points.iter().rev().find(apart(end)), length));
        Behind {
            ends: [first, last],
        }
    }

    /// Whether `p`, whose nearest place on the reach is `along`, lies behind an open end.
    fn holds(&self, p: Pt, along: f64) -> bool {
        self.ends.iter().flatten().any(|&(end, out, at)| {
            (along - at).abs() < 1e-6 && (p.0 - end.0) * out.0 + (p.1 - end.1) * out.1 > 0.0
        })
    }
}

/// Digs the beds of `net` into `base` (spec 2026-11-28, 5.4 and 5.7): a channel along every reach [`Levels`] has a bank
/// top for, and a bed and a shore in every lake that has a level. `lake_depth_m` is the project's
/// `[water] lake_depth_m`, the depth of a lake's bed below its level.
///
/// `spans` are what crossings take of a reach, by the id of the reach (water plan Task 7, [`crate::water::crossings`]):
/// a [`SpanKind::LeftOut`] is not dug at all, a [`SpanKind::Ford`] is raised to the depth a car fords, with ramps along
/// the water, and its banks under the road are left to the road. A span that is not a number, or one that ends before it
/// starts, is not believed and the reach is dug there. Empty digs every reach over its whole length.
///
/// What could not be made is reported: a lake whose bed cannot reach [`SWIM_DEPTH_M`]
/// ([`Rule::LakeTooShallow`]).
#[must_use]
pub fn carve(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    spans: &Spans,
    lake_depth_m: f64,
    planes: &LakePlanes,
) -> (Carved, Vec<Violation>) {
    carve_beside(base, net, levels, spans, lake_depth_m, planes, &[])
}

/// The ids of the small streams ([`is_small`]).
fn small_reaches(net: &FlowNetwork) -> BTreeSet<&str> {
    net.reaches
        .iter()
        .filter(|reach| is_small(reach))
        .map(|reach| reach.id.as_str())
        .collect()
}

/// [`carve`] beside the roads and tracks that are built: `kept` has one flag per vertex of `base`, for the ground they
/// run on ([`crate::conform::footprint`]), and may be empty.
///
/// **A road keeps its own ground.** A bed or bank that held a vertex under a road would give the road two heights across,
/// which no car stands on. The water sets and holds no kept vertex, neither a channel nor a lake nor its planes; the bed
/// ends beside the road, and the road's own slope goes down to it. The exception is the bed of a ford, which the road
/// goes through. A bridge keeps nothing, so the bed goes through under it.
#[must_use]
pub fn carve_beside(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    spans: &Spans,
    lake_depth_m: f64,
    planes: &LakePlanes,
    kept: &[bool],
) -> (Carved, Vec<Violation>) {
    let _span = tracing::debug_span!("fn.water.carve").entered();
    let cell = f64::from(base.cell_m);
    let depth = if lake_depth_m.is_finite() && lake_depth_m > 0.0 {
        lake_depth_m
    } else {
        DEFAULT_LAKE_DEPTH_M
    };
    let size = usize::try_from(base.size).unwrap_or(0);
    let mut bed = Bed {
        targets: BTreeMap::new(),
        inside: BTreeSet::new(),
        strips: Vec::new(),
        narrow: BTreeMap::new(),
        shallow: Vec::new(),
        lake: BTreeSet::new(),
        raised: BTreeSet::new(),
        ring: BTreeMap::new(),
        waters: Vec::new(),
        owner: BTreeMap::new(),
        kept,
    };
    // no bed of another reach is dug into the channel a culvert's span covers
    let culverts = culvert_vertices(base, net, spans, cell);
    let open = open_ends(net);
    let sills = lake_sills(net, levels, planes);
    for reach in &net.reaches {
        let out = spans.get(&reach.id).map_or(&[][..], Vec::as_slice);
        let ends = open.get(reach.id.as_str()).copied().unwrap_or_default();
        bed.water(&reach.id, BedKind::of(reach.class));
        let sills = sills.get(reach.id.as_str()).copied().unwrap_or_default();
        let ends = (ends, sills);
        dig_reach(base, reach, levels, cell, (out, &culverts, ends), &mut bed);
    }
    for lake in &net.lakes {
        bed.water(&lake.id, BedKind::Lake);
        dig_lake(base, lake, levels, depth, planes, &mut bed);
    }
    // a plane only raises ground, and which lake's it is is not told
    bed.water("", BedKind::Lake);
    raise_by_planes(base, planes, &small_reaches(net), &mut bed);
    // what still lies under the water of a lake, from the ground as it ends up
    let leaks = lake_leaks(base, net, levels, planes, &|vertex| {
        bed.ground(base, vertex)
    });
    // the lowest claim wins a vertex, which `Bed::claim` already keeps: the ground is written once per vertex
    let mut heightmap = base.clone();
    let mut held = vec![false; size.saturating_mul(size)];
    let area_m2 = cell * cell;
    let mut tally = Tally::new();
    for (&vertex, &target) in &bed.targets {
        let in_channel = bed.inside.contains(&vertex);
        let Some(&ground) = base.h.get(vertex) else {
            continue;
        };
        let ground = f64::from(ground);
        if !target.is_finite() || !ground.is_finite() {
            continue;
        }
        let cut = ground - target;
        tally.add(&bed, vertex, cut, area_m2);
        // the bed and its banks keep their ground; the cutting above the top of the banks does not, so a road or a rail
        // beside the channel shapes it as it needs (ruling I3)
        if in_channel
            && cut.abs() > HELD_TOL_M
            && let Some(flag) = held.get_mut(vertex)
        {
            *flag = true;
        }
        if let Some(height) = heightmap.h.get_mut(vertex) {
            *height = narrow(target);
        }
    }
    for &vertex in &bed.lake {
        if let Some(flag) = held.get_mut(vertex) {
            *flag = true;
        }
    }
    // the shore of a lake with planes is held as its bed is: no road may cut it away from the edge of the water
    for vertex in bed.raised.iter().chain(planes.shore.keys()).copied() {
        if let Some(flag) = held.get_mut(vertex) {
            *flag = true;
        }
    }
    let ring = open_ring(&bed, &held);
    let mut found: Vec<Violation> = leaks;
    for (lake, reached_m, at) in &bed.shallow {
        found.push(too_shallow(lake, *reached_m, *at, depth, levels));
    }
    found.extend(lakes_left_out(planes));
    (
        Carved {
            heightmap,
            held,
            narrow: bed.narrow,
            cut_m3: tally.cut_m3,
            fill_m3: tally.fill_m3,
            strips: bed.strips,
            ring,
            deep_cuts: tally.deep_cuts,
            deepest_cut_m: tally.deepest_cut_m,
            moved: tally.moved,
            deep_cut_waters: tally.deep.len(),
            deepest: deepest_cuts(&tally.deep, &bed.waters, size, cell),
        },
        found,
    )
}

/// The vertices of the crests that the water does not hold, with the surface they keep in.
fn open_ring(bed: &Bed<'_>, held: &[bool]) -> Vec<(usize, f64)> {
    bed.ring
        .iter()
        .filter(|(vertex, _)| !held.get(**vertex).copied().unwrap_or(false))
        .map(|(&vertex, &surface)| (vertex, surface))
        .collect()
}

/// The findings of the lakes no water fits.
fn lakes_left_out(planes: &LakePlanes) -> impl Iterator<Item = Violation> + '_ {
    planes.dropped.iter().map(|(lake, dropped)| Violation {
        rule: Rule::LakeLeftOut,
        at: dropped.at,
        message: format!(
            "the lake {lake} ({:.0} m2) gets no water: {}",
            dropped.area_m2,
            if dropped.small {
                "it is so small that the terrain's grid would make a square hole of it"
            } else {
                "the ground around it is too low for its water to end in it"
            }
        ),
    })
}

/// What the carve moved, vertex by vertex.
struct Tally {
    cut_m3: f64,
    fill_m3: f64,
    deep_cuts: usize,
    deepest_cut_m: f64,
    moved: BTreeMap<BedKind, Moved>,
    /// The deepest vertex of every water that cuts deep, by its index in [`Bed::waters`].
    deep: BTreeMap<usize, (f64, usize)>,
}

impl Tally {
    fn new() -> Tally {
        let kinds = [
            BedKind::River,
            BedKind::Stream,
            BedKind::Creek,
            BedKind::Lake,
        ];
        Tally {
            cut_m3: 0.0,
            fill_m3: 0.0,
            deep_cuts: 0,
            deepest_cut_m: 0.0,
            moved: kinds.into_iter().map(|k| (k, Moved::default())).collect(),
            deep: BTreeMap::new(),
        }
    }

    /// Counts `vertex`, lowered by `cut` metres (raised where negative), for the water whose claim holds it.
    fn add(&mut self, bed: &Bed<'_>, vertex: usize, cut: f64, area_m2: f64) {
        let (cut_m3, fill_m3) = (cut.max(0.0) * area_m2, (-cut).max(0.0) * area_m2);
        self.cut_m3 += cut_m3;
        self.fill_m3 += fill_m3;
        let water = bed.owner.get(&vertex).copied().unwrap_or_default();
        if let Some(of_kind) = bed
            .waters
            .get(water)
            .and_then(|(_, kind)| self.moved.get_mut(kind))
        {
            of_kind.cut_m3 += cut_m3;
            of_kind.fill_m3 += fill_m3;
        }
        if cut > DEEP_CUT_M {
            self.deep_cuts = self.deep_cuts.saturating_add(1);
            self.deepest_cut_m = self.deepest_cut_m.max(cut);
            let worst = self.deep.entry(water).or_insert((cut, vertex));
            if cut > worst.0 {
                *worst = (cut, vertex);
            }
        }
    }
}

/// The [`DEEPEST_CUTS`] deepest of the vertices `deep`, one for each water, deepest first.
fn deepest_cuts(
    deep: &BTreeMap<usize, (f64, usize)>,
    waters: &[(String, BedKind)],
    size: usize,
    cell: f64,
) -> Vec<DeepCut> {
    let mut cuts: Vec<DeepCut> = deep
        .iter()
        .filter_map(|(&water, &(depth_m, vertex))| {
            let (id, kind) = waters.get(water)?;
            let col = u32::try_from(vertex.checked_rem(size)?).ok()?;
            let row = u32::try_from(vertex.checked_div(size)?).ok()?;
            Some(DeepCut {
                x: f64::from(col) * cell,
                y: f64::from(row) * cell,
                depth_m,
                water: id.clone(),
                kind: *kind,
            })
        })
        .collect();
    cuts.sort_by(|a, b| {
        b.depth_m
            .total_cmp(&a.depth_m)
            .then_with(|| a.water.cmp(&b.water))
    });
    cuts.truncate(DEEPEST_CUTS);
    cuts
}

/// A place of the ring `outline` that lies on the map `base`, in its own metres: the first of its points the map holds, or
/// where one of its edges meets the map's edge, if that comes first. `None` for a ring wholly off the map, which gets no
/// finding at all — a finding must stand somewhere a reader can walk to (review finding M4).
fn on_the_map(outline: &[Pt], base: &Heightmap) -> Option<Pt> {
    let cell = f64::from(base.cell_m);
    let extent = f64::from(base.size.saturating_sub(1)) * cell;
    if !(cell.is_finite() && cell > 0.0 && extent.is_finite() && extent > 0.0) {
        return None;
    }
    let inside = |p: Pt| p.0 >= 0.0 && p.0 <= extent && p.1 >= 0.0 && p.1 <= extent;
    if let Some(&p) = outline.iter().find(|&&p| inside(p)) {
        return Some(p);
    }
    // no point on the map: the places an edge enters it are where the finding can stand
    for pair in outline.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        if let Some(p) = clip_to_map(a, b, extent)
            && inside(p)
        {
            return Some(p);
        }
    }
    None
}

/// The place where the edge `a`–`b` first enters the square of `extent` metres from the map's origin, if it does: the
/// largest of the parameters at which it is still inside on each axis, from the first to the second point.
fn clip_to_map(a: Pt, b: Pt, extent: f64) -> Option<Pt> {
    let direction = (b.0 - a.0, b.1 - a.1);
    if !(direction.0.is_finite() && direction.1.is_finite()) {
        return None;
    }
    let mut enter = 0.0_f64;
    let mut leave = 1.0_f64;
    for (start, step) in [(a.0, direction.0), (a.1, direction.1)] {
        if !step.is_finite() {
            return None;
        }
        if step.abs() < 1e-12 {
            // the edge does not move along this axis: it is in or out for its whole length
            if start < 0.0 || start > extent {
                return None;
            }
            continue;
        }
        let (from, to) = ((0.0 - start) / step, (extent - start) / step);
        let (low, high) = if from <= to { (from, to) } else { (to, from) };
        enter = enter.max(low);
        leave = leave.min(high);
        if enter > leave {
            return None;
        }
    }
    let point = (a.0 + direction.0 * enter, a.1 + direction.1 * enter);
    (point.0.is_finite() && point.1.is_finite()).then_some(point)
}

/// How deep the water of a lake of `depth_m` is `distance_m` inside its outline, by the profile of its shore: [`SHORE_RUN`]
/// for the first [`SHORE_SHALLOW_M`] metres — which drop 1 m — and [`SHORE_RUN_DEEP`] from there down to the bed (ruling
/// M2). Never deeper than the bed, and no depth at all for a distance or a depth that is not a number.
pub(super) fn shore_depth(distance_m: f64, depth_m: f64) -> f64 {
    if !distance_m.is_finite() || !depth_m.is_finite() || distance_m < 0.0 {
        return 0.0;
    }
    let first = SHORE_SHALLOW_M / SHORE_RUN;
    if distance_m <= SHORE_SHALLOW_M {
        depth_m.min(distance_m / SHORE_RUN)
    } else {
        depth_m.min(first + (distance_m - SHORE_SHALLOW_M) / SHORE_RUN_DEEP)
    }
}

/// How far inside its outline a lake of `depth_m` reaches its bed, in metres: the first part of the shore and then the
/// steeper one (ruling M2). 0 for a depth that is no depth.
fn shore_reach_m(depth_m: f64) -> f64 {
    if !depth_m.is_finite() || depth_m <= 0.0 {
        return 0.0;
    }
    let first = SHORE_SHALLOW_M / SHORE_RUN;
    if depth_m <= first {
        depth_m * SHORE_RUN
    } else {
        SHORE_SHALLOW_M + (depth_m - first) * SHORE_RUN_DEEP
    }
}

/// The finding of a lake whose bed cannot reach the depth a player swims in: the lake, how deep its water is at its
/// deepest, and the depth of the bed its setting asks for.
fn too_shallow(lake: &Lake, reached_m: f64, at: Pt, depth_m: f64, levels: &Levels) -> Violation {
    let level = levels.lake_level.get(&lake.id).copied().unwrap_or(0.0);
    Violation {
        rule: Rule::LakeTooShallow,
        at,
        message: format!(
            "Lake {} has {reached_m:.1} m of water at its deepest, less than the {SWIM_DEPTH_M:.1} m a player swims \
             in: its shore runs 1:{SHORE_RUN:.0} for the first {SHORE_SHALLOW_M:.0} m from the {level:.1} m of its level \
             and then 1:{SHORE_RUN_DEEP:.0} down to a bed {depth_m:.1} m deep, and no place of it lies {:.1} m inside \
             its outline",
            lake.id,
            shore_reach_m(depth_m)
        ),
    }
}

/// How far above the water's bank top a road may stand and still be held by the water tie, in metres: the tie only holds
/// a line at or above the bank top and never pulls it down, so the band above it is as good as open. 50 m is far above
/// any fill a road under its grade limit can make over a channel.
pub const WATER_TIE_ABOVE_M: f64 = 50.0;

/// The water of a map as a lookup by place: the surface and the bank top of the reach or the lake that stands at a point.
///
/// This is what the height solves read (ruling F9: the grid solve's `water_level` and the joint solve's water ties take
/// the same levels). It reads [`Levels`] only, so a bed the carve made and the level a road is held to cannot disagree.
///
/// The lookup walks every reach and every lake for a point, with the box of each as a prefilter and the bed's half width
/// (or the lake's outline) as the test: it is meant for the places a height solve asks about (the knots of a road, the
/// vertices of a road's footprint), not for every vertex of a map (ruling 13).
pub struct Water<'a> {
    /// The network the beds are dug along: the lines and the widths.
    net: &'a FlowNetwork,
    /// The levels the carve reads.
    levels: &'a Levels,
    /// The box of every reach of [`Water::net`] and the half width of its bed, in the order of the reaches; `None` for a
    /// reach of no point a number.
    reaches: Vec<Option<(Pt, Pt, f64)>>,
    /// The box of every lake of [`Water::net`], in the order of the lakes, `None` as above.
    lakes: Vec<Option<(Pt, Pt)>>,
}

impl<'a> Water<'a> {
    /// The network and the levels it was made of.
    pub(super) fn parts(&self) -> (&'a FlowNetwork, &'a Levels) {
        (self.net, self.levels)
    }

    /// The water of `net` at the levels of `levels`.
    #[must_use]
    pub fn of(net: &'a FlowNetwork, levels: &'a Levels) -> Water<'a> {
        let reaches = net
            .reaches
            .iter()
            .map(|reach| {
                let (bed_m, _, _) = figures(reach.channel);
                line_box(&reach.points).map(|(lo, hi)| (lo, hi, bed_m / 2.0))
            })
            .collect();
        let lakes = net
            .lakes
            .iter()
            .map(|lake| line_box(&lake.outline))
            .collect();
        Water {
            net,
            levels,
            reaches,
            lakes,
        }
    }

    /// The water surface at `p`, in metres, or `None` where no reach or lake holds water there.
    ///
    /// A creek carries no surface (ruling F2) and gives none. Where two reaches overlap, the lower surface is the water:
    /// the higher one is a bank in between.
    #[must_use]
    pub fn surface_at(&self, p: Pt) -> Option<f64> {
        self.surface_within(p, |half, _, _| half)
    }

    /// The water surface at `p` for a point anywhere over the water sheet of a reach, or in a lake: wider than the bed
    /// ([`Water::surface_at`]) by the run of the banks up to the surface. What a bridge over the water has to clear.
    #[must_use]
    pub fn surface_over(&self, p: Pt) -> Option<f64> {
        self.surface_within(p, |half, depth, slope| {
            half + (depth - BANK_FREEBOARD_M).max(0.0) / slope
        })
    }

    /// The lowest surface of the lake at `p` and of the reaches whose line is within `half(bed half, depth, bank slope)`
    /// of it.
    fn surface_within(&self, p: Pt, half: impl Fn(f64, f64, f64) -> f64) -> Option<f64> {
        if !p.0.is_finite() || !p.1.is_finite() {
            return None;
        }
        let mut best: Option<f64> = None;
        if let Some(level) = self.lake_level_at(p) {
            best = Some(level);
        }
        for (reach, box_) in self.net.reaches.iter().zip(&self.reaches) {
            let (bed_m, depth_m, slope) = figures(reach.channel);
            let half = half(bed_m / 2.0, depth_m, slope);
            if !box_.as_ref().is_some_and(|(lo, hi, _)| {
                p.0 >= lo.0 - half && p.0 <= hi.0 + half && p.1 >= lo.1 - half && p.1 <= hi.1 + half
            }) {
                continue;
            }
            if !self.levels.reach_surface.contains_key(&reach.id) {
                continue;
            }
            let Some((distance, along)) = nearest_on(&reach.points, p) else {
                continue;
            };
            if distance > half {
                continue;
            }
            let Some(bank_top) = self.levels.bank_top(&reach.id, along) else {
                continue;
            };
            let surface = bank_top - BANK_FREEBOARD_M;
            best = Some(best.map_or(surface, |found: f64| found.min(surface)));
        }
        best
    }

    /// The bank top at `p`, in metres, or `None` where no reach of the network holds its bed there.
    ///
    /// It is what the corridor plan holds a road or a track to (Task 19) and what the water ties of the height solve read
    /// (water plan Task 5). For a lake, whose shore rises out of its level, it is the level itself: there is no bank to
    /// hold a line to, and the ground the carve made outside the outline runs up from there.
    #[must_use]
    pub fn bank_top_at(&self, p: Pt) -> Option<f64> {
        if !p.0.is_finite() || !p.1.is_finite() {
            return None;
        }
        let mut best: Option<f64> = self.lake_level_at(p);
        for (reach, box_) in self.net.reaches.iter().zip(&self.reaches) {
            // the box of the reach first, as the doc promises: a point outside it cannot be in its bed
            let Some(half) = box_
                .as_ref()
                .filter(|(lo, hi, half)| {
                    p.0 >= lo.0 - half
                        && p.0 <= hi.0 + half
                        && p.1 >= lo.1 - half
                        && p.1 <= hi.1 + half
                })
                .map(|(_, _, half)| half)
            else {
                continue;
            };
            let Some((distance, along)) = nearest_on(&reach.points, p) else {
                continue;
            };
            if distance > *half {
                continue;
            }
            let Some(bank_top) = self.levels.bank_top(&reach.id, along) else {
                continue;
            };
            best = Some(best.map_or(bank_top, |found: f64| found.min(bank_top)));
        }
        best
    }

    /// The bank top and the half width of the channel at `p`, for a point anywhere inside the top of the banks, in
    /// metres: the half width is half the channel's [`Channel::top_m`], which is what a road that runs *beside* the water
    /// is held to (water plan Task 5, ruling I2).
    ///
    /// Where two reaches overlap, the lowest bank top with its own half width is given.
    #[must_use]
    pub fn channel_at(&self, p: Pt) -> Option<(f64, f64)> {
        if !p.0.is_finite() || !p.1.is_finite() {
            return None;
        }
        let mut best: Option<(f64, f64)> = None;
        for (reach, box_) in self.net.reaches.iter().zip(&self.reaches) {
            let (bed_m, depth_m, slope) = figures(reach.channel);
            let top_half = bed_m / 2.0 + depth_m / slope;
            let Some((lo, hi, _)) = box_ else {
                continue;
            };
            if p.0 < lo.0 - top_half
                || p.0 > hi.0 + top_half
                || p.1 < lo.1 - top_half
                || p.1 > hi.1 + top_half
            {
                continue;
            }
            let Some((distance, along)) = nearest_on(&reach.points, p) else {
                continue;
            };
            if distance > top_half {
                continue;
            }
            let Some(bank_top) = self.levels.bank_top(&reach.id, along) else {
                continue;
            };
            if best.is_none_or(|(found, _)| bank_top < found) {
                best = Some((bank_top, top_half));
            }
        }
        best
    }

    /// Where the line `points` crosses a reach of the network, in map metres, with the bank top of the reach there: one
    /// point for each crossing, in the order of the line. A crossing of a lake's outline is no crossing: the water there
    /// is the lake's, and a road in it is the checks' business.
    ///
    /// Every reach is only looked at where its box meets the box of `points`, so a long line does not meet every reach
    /// (water plan Task 5, ruling I2).
    #[must_use]
    pub fn crossings(&self, points: &[Pt]) -> Vec<(Pt, f64)> {
        let Some((line_lo, line_hi)) = line_box(points) else {
            return Vec::new();
        };
        let mut out: Vec<(Pt, f64)> = Vec::new();
        for (reach, box_) in self.net.reaches.iter().zip(&self.reaches) {
            let Some((lo, hi, _)) = box_ else {
                continue;
            };
            if hi.0 < line_lo.0 || lo.0 > line_hi.0 || hi.1 < line_lo.1 || lo.1 > line_hi.1 {
                continue;
            }
            for pair in reach.points.windows(2) {
                let &[a, b] = pair else {
                    continue;
                };
                for line in points.windows(2) {
                    let &[c, d] = line else {
                        continue;
                    };
                    let Some(at) = segment_crossing(a, b, c, d) else {
                        continue;
                    };
                    let Some(bank_top) = self.bank_top_at(at) else {
                        continue;
                    };
                    if !out
                        .iter()
                        .any(|&(q, _)| (q.0 - at.0).hypot(q.1 - at.1) < 0.5)
                    {
                        out.push((at, bank_top));
                    }
                }
            }
        }
        out
    }

    /// The level of the lake that holds `p`, if one does.
    fn lake_level_at(&self, p: Pt) -> Option<f64> {
        self.net
            .lakes
            .iter()
            .zip(&self.lakes)
            .filter(|(lake, box_)| {
                box_.as_ref().is_some_and(|(lo, hi)| {
                    p.0 >= lo.0 && p.0 <= hi.0 && p.1 >= lo.1 && p.1 <= hi.1
                }) && !lake.intermittent
            })
            .filter(|(lake, _)| lake.holds(p))
            .filter_map(|(lake, _)| self.levels.lake_level.get(&lake.id).copied())
            .filter(|level| level.is_finite())
            .fold(None, |best: Option<f64>, level| {
                Some(best.map_or(level, |found: f64| found.min(level)))
            })
    }
}

/// What the carve collects over the reaches and the lakes, before the ground is written.
struct Bed<'a> {
    /// The vertices a road or a track runs on ([`carve_beside`]).
    kept: &'a [bool],
    /// The lowest height every claimed vertex takes, by its index in [`Heightmap::h`].
    targets: BTreeMap<usize, f64>,
    /// The vertices inside the channel of a reach, up to the top of its banks: only these are held against the roads and
    /// the rails, the cutting above the bank top is theirs to shape (water plan Task 5, ruling I3).
    inside: BTreeSet<usize>,
    /// The channels as strips, in the order of the reaches.
    strips: Vec<RoadStrip>,
    /// The reaches whose bed is narrower than two cells, by class.
    narrow: BTreeMap<WaterClass, usize>,
    /// The lakes whose bed reaches less than [`SWIM_DEPTH_M`] of water, how deep it reaches, and the place on the map
    /// the finding stands at.
    shallow: Vec<(Lake, f64, Pt)>,
    /// Every vertex in the water of a lake, dug or not: the water holds them all (review finding N12).
    lake: BTreeSet<usize>,
    /// The vertices a lake's plane raised out of its water: the ground inside a plane and outside the outline, which is
    /// held as a lake's bed is (water plan Task 6, ruling 9).
    raised: BTreeSet<usize>,
    /// The vertices of the crest of a bank that lie beyond the channel's own top width, with the surface of the water they
    /// keep in: the water does not hold them, and a road or a track may shape them (review finding N9).
    ring: BTreeMap<usize, f64>,
    /// The reaches and lakes dug so far, with their kinds: the last one is being dug.
    waters: Vec<(String, BedKind)>,
    /// The water (an index of [`Bed::waters`]) whose claim holds each claimed vertex.
    owner: BTreeMap<usize, usize>,
}

impl Bed<'_> {
    /// Whether a road or a track keeps the ground of `vertex`.
    fn keeps(&self, vertex: usize) -> bool {
        self.kept.get(vertex).copied().unwrap_or(false)
    }

    /// The vertices of `nearest`, each with its place on a reach, that the roads and tracks keep from its bed: all but the
    /// ones in the bed of a ford.
    fn kept_of(&self, nearest: &BTreeMap<usize, (f64, f64)>, taken: &Taken<'_>) -> BTreeSet<usize> {
        nearest
            .iter()
            .filter(|&(&vertex, &(_, along))| {
                self.keeps(vertex) && !taken.clears(vertex, along, SpanKind::Ford)
            })
            .map(|(&vertex, _)| vertex)
            .collect()
    }

    /// Starts the claims of the water `id`.
    fn water(&mut self, id: &str, kind: BedKind) {
        self.waters.push((id.to_string(), kind));
    }

    /// The ground of `vertex` as the carve leaves it: its claim, or its own ground where nothing claimed it.
    fn ground(&self, base: &Heightmap, vertex: usize) -> Option<f64> {
        self.targets
            .get(&vertex)
            .copied()
            .or_else(|| base.h.get(vertex).map(|&own| f64::from(own)))
    }

    /// Claims `vertex` at `height`, keeping the lowest of what was claimed there before (ruling 4).
    fn claim(&mut self, vertex: usize, height: f64) {
        if !height.is_finite() {
            return;
        }
        match self.targets.get_mut(&vertex) {
            Some(have) if *have <= height => return,
            Some(have) => *have = height,
            None => {
                self.targets.insert(vertex, height);
            }
        }
        self.owner
            .insert(vertex, self.waters.len().saturating_sub(1));
    }

    /// Claims `vertex` at `height` only where that lies below its own ground: the cutting and the shore only dig, and
    /// never build the ground up.
    fn cut(&mut self, vertex: usize, height: f64, ground: f64) {
        if height < ground {
            self.claim(vertex, height);
        }
    }

    /// Notes that `vertex` lies in the ring of the crest beside water at `surface`; the lowest water counts.
    fn ring_at(&mut self, vertex: usize, surface: f64) {
        self.ring
            .entry(vertex)
            .and_modify(|have| *have = have.min(surface))
            .or_insert(surface);
    }

    /// Cuts `vertex`, `distance` metres from the line of a small stream, to its V ([`v_height`]), and counts it to the
    /// water's own (`own`) where it lies inside the banks.
    fn cut_v(
        &mut self,
        vertex: usize,
        (distance, ground): (f64, f64),
        (floor, bank_top, slope): (f64, f64, f64),
        own: bool,
    ) {
        let target = v_height(distance, floor, bank_top, slope);
        self.cut(vertex, target, ground);
        if own && target <= bank_top {
            self.inside.insert(vertex);
        }
    }

    /// Cuts `vertex` beyond the crest of a bank down to `cut`, or builds it up to `apron`; it is the water's own where `held`.
    fn beyond_crest(
        &mut self,
        vertex: usize,
        ground: f64,
        (cut, apron): (Option<f64>, f64),
        held: bool,
    ) {
        if let Some(cut) = cut {
            self.cut(vertex, cut, ground);
        }
        self.fill(vertex, apron, ground);
        if held && self.targets.contains_key(&vertex) {
            self.inside.insert(vertex);
        }
    }

    /// Claims `vertex` at `height` only where that lies above its own ground: the apron a built bank falls away in, which
    /// is never a cut. A cut claimed for the same vertex wins, because [`Bed::claim`] keeps the lowest (ruling 4).
    fn fill(&mut self, vertex: usize, height: f64, ground: f64) {
        if height > ground {
            self.claim(vertex, height);
        }
    }
}

/// How high the ground of a vertex may be built up, in metres: [`BANK_BUILD_MAX_M`] above its own ground, and no limit
/// where a lake holds the reach up (`backed`, a fact of [`Levels::is_backed_up`] and not a comparison with the ground of the
/// vertex): there the water's own surface holds the ground and the bank is not a bank but the bed (ruling I5, review
/// findings N4 and N8).
fn built_cap(backed: bool, ground: f64) -> f64 {
    if backed {
        f64::INFINITY
    } else {
        ground + BANK_BUILD_MAX_M
    }
}

/// The figures of a channel, made safe: a bed of no width, a depth that is no depth and a slope that is no slope leave a
/// channel that digs nothing rather than one that digs everything.
pub(super) fn figures(channel: Channel) -> (f64, f64, f64) {
    let sensible = |value: f64| value.is_finite() && value > 0.0;
    let bed_m = if sensible(channel.bed_m) {
        channel.bed_m
    } else {
        0.0
    };
    let depth_m = if sensible(channel.depth_m) {
        channel.depth_m
    } else {
        0.0
    };
    // a bank that is no slope is as steep as a stream's, so that a broken channel still has banks
    let slope = if sensible(channel.bank_slope) {
        channel.bank_slope
    } else {
        1.0
    };
    (bed_m, depth_m, slope)
}

/// The vertices of a reach's bed and the first vertices outside it, among them the diagonal neighbours of the bed's, where the
/// crest of its banks stands.
pub(crate) struct BedShape {
    /// The vertices in the bed: within half its width of the line, or for a bed narrower than two cells the corners of the
    /// cells the line crosses.
    pub(crate) in_bed: BTreeSet<usize>,
    /// The vertices next to those of the bed that are not in it, on the sides and on the diagonals.
    pub(crate) crest: BTreeSet<usize>,
}

/// Where the bed and the crest of a reach stand on the grid of `base`: the one place that says it, for the carve and for the
/// level solve, which holds the water under the lowest crest (review finding N8).
///
/// `nearest` is the place of the line nearest each vertex ([`nearest_by_vertex`]), at least as far out as the crest;
/// `left_out(along)` says where a crossing takes the line instead.
pub(crate) fn bed_and_crest(
    base: &Heightmap,
    points: &[Pt],
    channel: Channel,
    nearest: &BTreeMap<usize, (f64, f64)>,
    left_out: &dyn Fn(f64) -> bool,
) -> BedShape {
    let cell = f64::from(base.cell_m);
    let (bed_m, _, _) = figures(channel);
    let narrow = bed_m < 2.0 * cell;
    let bed_half = if narrow { cell / 2.0 } else { bed_m / 2.0 };
    let crossed = if narrow {
        crossed_cells(points, cell)
    } else {
        BTreeSet::new()
    };
    let size = base.size;
    let mut in_bed: BTreeSet<usize> = BTreeSet::new();
    for (&vertex, &(distance, along)) in nearest {
        if left_out(along) {
            continue;
        }
        let (col, row) = vertex_column_and_row(size, vertex);
        if (narrow && corner_of_a_crossed_cell(&crossed, col, row)) || distance <= bed_half {
            in_bed.insert(vertex);
        }
    }
    let mut crest: BTreeSet<usize> = BTreeSet::new();
    let last = i64::from(size).saturating_sub(1);
    for &vertex in &in_bed {
        let (col, row) = vertex_column_and_row(size, vertex);
        let (col, row) = (i64::from(col), i64::from(row));
        for (col, row) in [
            (col, row - 1),
            (col, row + 1),
            (col - 1, row),
            (col + 1, row),
            // the diagonal neighbours too: where an oblique bed steps from one vertex to the next on a diagonal, a crest of
            // the four neighbours has a gap there (review finding M2)
            (col - 1, row - 1),
            (col + 1, row - 1),
            (col - 1, row + 1),
            (col + 1, row + 1),
        ] {
            if col < 0 || row < 0 || col > last || row > last {
                continue;
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a column and a row of the grid, checked not to be negative and within it"
            )]
            let neighbour = (col as u32, row as u32);
            let index = vertex_index(base, neighbour.0, neighbour.1);
            if !in_bed.contains(&index) {
                crest.insert(index);
            }
        }
    }
    BedShape { in_bed, crest }
}

/// The ground of every vertex of the crest of the reach `points` of `channel` over `base`, with how far along the line
/// each lies, sorted by that: where the water of the reach must stay inside its banks (review finding N8).
#[must_use]
pub(crate) fn crest_ground(base: &Heightmap, reach: &Reach) -> Vec<(f64, f64)> {
    let (points, channel) = (reach.points.as_slice(), reach.channel);
    let cell = f64::from(base.cell_m);
    let (bed_m, _, _) = figures(channel);
    let narrow = bed_m < 2.0 * cell;
    let bed_half = if narrow { cell / 2.0 } else { bed_m / 2.0 };
    // the bed lies within half a cell and a cell of the line for a narrow one, the crest one cell beyond it
    let nearest = nearest_by_vertex(base, points, cell, bed_half + 3.0 * cell);
    let beside: BTreeSet<usize> = if is_small(reach) {
        // the ground on both sides as far as the edges of its pieces reach
        let far = STREAM_BESIDE_M.max(cell);
        nearest
            .iter()
            .filter(|(_, (distance, _))| *distance <= far)
            .map(|(&vertex, _)| vertex)
            .collect()
    } else {
        bed_and_crest(base, points, channel, &nearest, &|_| false).crest
    };
    let mut out: Vec<(f64, f64)> = beside
        .iter()
        .filter_map(|vertex| {
            let &(_, along) = nearest.get(vertex)?;
            let ground = f64::from(*base.h.get(*vertex)?);
            (along.is_finite() && ground.is_finite()).then_some((along, ground))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    out
}

/// Whether `vertex` is nearer to the line of a culvert than to the reach of `nearest`.
fn is_the_culverts(
    vertex: usize,
    culverts: &BTreeMap<usize, f64>,
    nearest: &BTreeMap<usize, (f64, f64)>,
) -> bool {
    culverts
        .get(&vertex)
        .is_some_and(|&theirs| nearest.get(&vertex).is_none_or(|&(own, _)| theirs < own))
}

/// Where the vertex `vertex` of `base` lies on the map.
fn place_of(base: &Heightmap, vertex: usize, cell: f64) -> Pt {
    let (col, row) = vertex_column_and_row(base.size, vertex);
    (f64::from(col) * cell, f64::from(row) * cell)
}

/// The bank of a reach as it rises with the distance from its line: evenly for a river that is wide enough on a grid
/// that is coarser than its bank is wide, and as a step at the edge of the bed otherwise.
struct Bank {
    /// How far from the line it reaches the bank top, and its slope; `None` for a step.
    even: Option<(f64, f64)>,
}

impl Bank {
    fn of(reach: &Reach, bed_half: f64, cell: f64) -> Bank {
        let (_, depth, slope) = figures(reach.channel);
        let coarse = cell > depth / slope;
        let even = coarse && reach.class == WaterClass::River && bed_half >= EVEN_BANK_MIN_M;
        Bank {
            even: even.then_some((bed_half + EVEN_BANK_OUT_M, slope)),
        }
    }

    /// How far over the bank top it stands `distance` metres from the line, for an even one.
    fn up(&self, distance: f64) -> Option<f64> {
        self.even.map(|(top, slope)| (distance - top) * slope)
    }

    /// The height of a vertex of the bed with its floor at `floor`.
    fn floor(&self, floor: f64, bank_top: f64, distance: f64) -> f64 {
        self.up(distance)
            .map_or(floor, |up| floor.max(bank_top + up))
    }

    /// The height of a vertex of the crest, whose own `ground` over the bank top is cut no more than it has to be.
    fn crest(&self, bank_top: f64, ground: f64, distance: f64) -> f64 {
        let up = self.up(distance).unwrap_or(0.0);
        (bank_top + up).min(bank_top.max(ground))
    }
}

/// Digs the channel of `reach` into the terrain of `base` from the bank top of `levels`, over its whole length less the
/// `spans` it leaves to a crossing.
///
/// Nothing is dug for a reach of no points or one the solve has no bank top for: there is no line and no level to dig to.
fn dig_reach(
    base: &Heightmap,
    reach: &Reach,
    levels: &Levels,
    cell: f64,
    (spans, culverts, (open, sills)): (&[ReachSpan], &BTreeMap<usize, f64>, Ends),
    bed: &mut Bed<'_>,
) {
    // a reach with no length has no sides and no ends
    if reach.length_m() <= 0.0 {
        return;
    }
    let (bed_m, depth_m, slope) = figures(reach.channel);
    let narrow = bed_m < 2.0 * cell;
    let bed_half = if narrow { cell / 2.0 } else { bed_m / 2.0 };
    let top_half = bed_half + depth_m / slope;
    let reach_out = MAX_CUT_REACH_M.max(top_half);
    // the place of the line nearest each vertex, and how far along it: the walk goes segment by segment, each with its
    // own box, so that a reach of many points does not read every vertex of its box against every segment of it (review
    // finding I7). A vertex the walk reaches twice keeps the first of two equally near places, as the walk over the whole
    // line does, so the two give the same bed.
    let nearest = nearest_by_vertex(base, &reach.points, cell, reach_out);
    if nearest.is_empty() {
        return;
    }
    // a bed narrower than two cells is a V of one cell width (spec 5.4), and it is counted once it is dug; the V takes
    // every vertex of the cells its centre line crosses, so that a line between two rows of vertices or on a diagonal
    // still has its bed on both sides of it (review finding I6)
    if narrow {
        *bed.narrow.entry(reach.class).or_insert(0) += 1;
    }
    // the parts a crossing takes are its own (water plan Task 7): no bed, no bank and no cut there
    let taken = Taken::of(spans, depth_m, base)
        .running_out(open, reach.length_m())
        .with_sills(sills, reach.length_m());
    let roads = bed.kept_of(&nearest, &taken);
    // a vertex that is nearer to the line of a culvert than to this reach's own is the culvert's: no bed of this one
    let apart = |vertex: usize| narrow && is_the_culverts(vertex, culverts, &nearest);
    let left_out = |along: f64| taken.left_out(along);
    let behind = Behind::of(&reach.points, reach.length_m(), open);
    // the vertices in the bed, and the ones just outside it: the crest of the banks stands on those, at the bank top
    // (review finding N4)
    let BedShape { mut in_bed, crest } =
        bed_and_crest(base, &reach.points, reach.channel, &nearest, &left_out);
    in_bed.retain(|&vertex| {
        !apart(vertex)
            && !roads.contains(&vertex)
            && nearest
                .get(&vertex)
                .is_none_or(|&(_, along)| !taken.clears(vertex, along, SpanKind::LeftOut))
    });
    // the V of a river that is hardly narrower than two cells has the banks of its own width
    let bank = Bank::of(reach, bed_m / 2.0, cell);
    for (&vertex, &(distance, along)) in &nearest {
        if left_out(along) || roads.contains(&vertex) {
            continue;
        }
        let Some(&ground) = base.h.get(vertex) else {
            continue;
        };
        let Some(bank_top) = levels.bank_top(&reach.id, along) else {
            continue;
        };
        let ground = f64::from(ground);
        // a bank is low (1 m over its own ground) everywhere but where a lake holds the reach up (review finding N8)
        let cap = built_cap(levels.is_backed_up(&reach.id, along), ground);
        // the water holds the bed and the banks within the channel's own top width; beyond it the ring of the crest and
        // the cutting are dug or built and a road or a track may shape them (review finding N9)
        let held = distance <= top_half;
        // the ground under a road or a rail at a crossing is the road's (or the rail's) to shape; a ford keeps only its bed
        if taken.clears(vertex, along, SpanKind::LeftOut)
            || (!in_bed.contains(&vertex) && taken.clears(vertex, along, SpanKind::Ford))
        {
            continue;
        }
        let p = place_of(base, vertex, cell);
        // behind a source the bank is built where it has to be and never cut
        let uncut = !held && behind.holds(p, along);
        if is_small(reach) && !levels.is_backed_up(&reach.id, along) {
            if !uncut && !apart(vertex) {
                let floor = bank_top - depth_m + taken.lift(along);
                let own = !taken.clears(vertex, along, SpanKind::Ford);
                bed.cut_v(vertex, (distance, ground), (floor, bank_top, slope), own);
            }
            continue;
        }
        if in_bed.contains(&vertex) {
            // the bed of a narrow channel is the V of the cells its line crosses, at the bed depth, held
            let floor = bank_top - depth_m + taken.lift(along);
            bed.claim(vertex, bank.floor(floor, bank_top, distance).min(cap));
            // the road of a ford shapes the ground of its own footprint; it is tied to the height of the bed
            if !taken.clears(vertex, along, SpanKind::Ford) {
                bed.inside.insert(vertex);
            }
            continue;
        }
        if crest.contains(&vertex) {
            // the crest of the bank, on the first vertices outside the bed
            if uncut {
                bed.fill(vertex, bank_top.min(cap), ground);
            } else {
                let height = bank.crest(bank_top, ground, distance);
                bed.claim(vertex, height.min(cap));
            }
            if held {
                bed.inside.insert(vertex);
            } else if !matches!(reach.class, WaterClass::Creek) {
                bed.ring_at(vertex, bank_top - BANK_FREEBOARD_M);
            }
            continue;
        }
        // beyond the crest the cut goes on from the bank top at the class's slope up to the ground, never above it, and the
        // apron of a bank that was built falls away from the crest at that slope instead of standing as a wall (ruling I5,
        // N4); starting at the crest and not at the bed's edge leaves no ditch behind a bank on a fine grid (N10)
        let from_crest = (distance - bed_half - cell).max(0.0) * slope;
        let up = bank.up(distance).unwrap_or(from_crest);
        let cut = (!uncut).then_some(bank_top + up);
        let apron = (bank_top - from_crest).min(cap);
        bed.beyond_crest(vertex, ground, (cut, apron), held);
    }
    // a vertex the crossing took, each by its own place on the line: `dig_centre` reads no cell that has one
    let kept = |vertex: usize| {
        apart(vertex)
            || roads.contains(&vertex)
            || nearest.get(&vertex).is_some_and(|&(_, along)| {
                left_out(along) || taken.clears(vertex, along, SpanKind::LeftOut)
            })
    };
    dig_centre(base, reach, levels, (&in_bed, &kept), &taken, bed);
    if let Some(strip) = channel_strip(reach, levels, bed_half) {
        bed.strips.push(strip);
    }
}

/// What a waterway makes of a vertex in its channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ChannelAt {
    /// The height of its water, for one that covers the vertex.
    pub(crate) water: Option<f64>,
    /// How high the ground stands there at most once it is dug.
    pub(crate) ground: f64,
}

/// The vertices within the channels of the waterways of `net`, up to the top of their banks, with what the lowest of the waters
/// that share one makes of it. A small stream covers none: only the middle of its V has water. At its end at a lake its bed is
/// taken to rise as [`lake_sills`] makes it.
pub(crate) fn channel_water(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
) -> BTreeMap<usize, ChannelAt> {
    let cell = f64::from(base.cell_m);
    let lakes = LakeNodes::of(&net.lakes);
    let mut out: BTreeMap<usize, ChannelAt> = BTreeMap::new();
    for reach in &net.reaches {
        let small = is_small(reach);
        if reach.class == WaterClass::Creek && !small {
            continue;
        }
        let (bed_m, depth_m, slope) = figures(reach.channel);
        // the sides of the V of a small stream are gentle: it is wider at its top than a channel with a flat bed
        let half = if small {
            V_FLOOR_M + (depth_m + V_TOP_M) / V_SLOPE
        } else {
            bed_m.max(cell) / 2.0 + depth_m / slope
        };
        let length = reach.length_m();
        // how far the bed of a small stream rises at its two ends for a lake that gets water there
        let rise = |end: Option<&Pt>, along: f64| {
            let lake = net.lakes.get(lakes.hold(*end?)?)?;
            let level = levels.lake_level.get(&lake.id)?;
            Some(level + LAKE_GROUND_ABOVE_M - levels.bank_top(&reach.id, along)? + depth_m)
        };
        let sills = if small {
            [
                rise(reach.points.first(), 0.0),
                rise(reach.points.last(), length),
            ]
        } else {
            [None; 2]
        };
        for (vertex, (distance, along)) in nearest_by_vertex(base, &reach.points, cell, half) {
            let Some(top) = levels.bank_top(&reach.id, along) else {
                continue;
            };
            let lift = sills
                .iter()
                .zip([along, length - along])
                .filter_map(|(rise, from)| Some((*rise)? * (1.0 - from / SILL_M)))
                .fold(0.0, f64::max);
            let found = if small {
                let floor = top - depth_m + lift;
                // where a lake holds it up it has a flat bed, at every corner of the cells its line crosses
                let flat = levels.is_backed_up(&reach.id, along)
                    && distance < cell * std::f64::consts::SQRT_2;
                ChannelAt {
                    water: None,
                    ground: if flat {
                        floor
                    } else {
                        v_height(distance, floor, top, slope)
                    },
                }
            } else {
                let water = top - BANK_FREEBOARD_M;
                ChannelAt {
                    water: Some(water),
                    ground: water,
                }
            };
            let have = out.entry(vertex).or_insert(found);
            if found.ground < have.ground {
                *have = found;
            }
        }
    }
    out
}

/// The vertices within the channel of a reach where a culvert's span covers it, with the distance to the nearest such
/// line.
fn culvert_vertices(
    base: &Heightmap,
    net: &FlowNetwork,
    spans: &Spans,
    cell: f64,
) -> BTreeMap<usize, f64> {
    let mut out: BTreeMap<usize, f64> = BTreeMap::new();
    for reach in &net.reaches {
        let Some(taken) = spans.get(&reach.id) else {
            continue;
        };
        let (bed_m, depth_m, slope) = figures(reach.channel);
        let half = bed_m.max(cell) / 2.0 + depth_m / slope;
        for (vertex, (distance, along)) in nearest_by_vertex(base, &reach.points, cell, half) {
            if taken
                .iter()
                .any(|s| s.kind == SpanKind::LeftOut && along > s.from_m && along < s.to_m)
            {
                let have = out.entry(vertex).or_insert(distance);
                *have = have.min(distance);
            }
        }
    }
    out
}

/// What the crossings take of one reach.
struct Taken<'a> {
    spans: &'a [ReachSpan],
    /// How far above the bed of the class a ford raises the bed, in metres.
    rise_m: f64,
    cell: f64,
    width: u32,
    /// The depth of the channel, in metres.
    depth_m: f64,
    /// The places where the water of a reach starts or stops, over how many metres its bed runs out there, and by how much.
    runs_out: Vec<(f64, f64, f64)>,
}

/// How many metres of the reach the bed of a water that ends in nothing takes for each metre it rises to its bank top.
const RUN_OUT_RUN: f64 = 12.0;

/// How long the sill of a small stream at the shore of a lake is, in metres: a cell of the usual terrain and a half.
const SILL_M: f64 = 6.0;

impl<'a> Taken<'a> {
    fn of(spans: &'a [ReachSpan], depth_m: f64, base: &Heightmap) -> Taken<'a> {
        Taken {
            spans,
            rise_m: depth_m - ford_depth(depth_m),
            cell: f64::from(base.cell_m),
            width: base.size,
            depth_m,
            runs_out: Vec::new(),
        }
    }

    /// With the bed running out to the top of its banks at the `open` ends of a reach of `length` metres, where its water starts
    /// or stops: over [`RUN_OUT_RUN`] metres for each metre of its depth, or half of the length.
    fn running_out(mut self, open: [bool; 2], length: f64) -> Taken<'a> {
        let run = (self.depth_m * RUN_OUT_RUN).min(length / 2.0);
        for (at, _) in [0.0, length]
            .into_iter()
            .zip(open)
            .filter(|(_, open)| *open)
        {
            self.runs_out.push((at, run, self.depth_m));
        }
        self
    }

    /// With a sill at the ends of a small stream of `length` metres that lie at the shore of a lake: the bed rises by `sills`
    /// metres there, so that the edge of the lake's water lies in the ground.
    fn with_sills(mut self, sills: [Option<f64>; 2], length: f64) -> Taken<'a> {
        for (at, rise) in [0.0, length].into_iter().zip(sills) {
            if let Some(rise) = rise.filter(|rise| *rise > 0.0) {
                self.runs_out.push((at, SILL_M, rise));
            }
        }
        self
    }

    /// Whether the reach is not dug at all `along` metres of it.
    fn left_out(&self, along: f64) -> bool {
        self.spans
            .iter()
            .any(|s| s.kind == SpanKind::LeftOut && along >= s.from_m && along <= s.to_m)
    }

    /// How far above the bed of the class the bed lies `along` metres of the reach: what a ford raises it by, all of the way
    /// up in the ford and back down at 1:3 along the water beyond it, or what it has risen by where it runs out.
    fn lift(&self, along: f64) -> f64 {
        let out = self
            .runs_out
            .iter()
            .filter(|(_, run, _)| *run > 0.0)
            .map(|&(at, run, rise)| rise * (1.0 - (along - at).abs() / run).clamp(0.0, 1.0))
            .fold(0.0, f64::max);
        self.spans
            .iter()
            .filter(|s| s.kind == SpanKind::Ford && s.from_m <= s.to_m)
            .map(|s| {
                let outside = (s.from_m - along).max(along - s.to_m).max(0.0);
                (self.rise_m - outside / FORD_RAMP_RUN).max(0.0)
            })
            .fold(out, f64::max)
    }

    /// Whether `vertex`, whose nearest place on the reach is `along`, lies on the road or the rail of a span of `kind`
    /// near it: a flat crossing's bed would reach into the road otherwise.
    fn clears(&self, vertex: usize, along: f64, kind: SpanKind) -> bool {
        let (col, row) = vertex_column_and_row(self.width, vertex);
        let p = (f64::from(col) * self.cell, f64::from(row) * self.cell);
        self.spans
            .iter()
            .filter(|s| {
                s.kind == kind
                    && along >= s.from_m - CROSSING_REACH_MAX_M
                    && along <= s.to_m + CROSSING_REACH_MAX_M
            })
            .any(|s| {
                // beside the span all the road's footprint reads is kept, further along the water what lies under it
                let beside = along >= s.from_m - CLEAR_PAST_CELLS * self.cell
                    && along <= s.to_m + CLEAR_PAST_CELLS * self.cell;
                let clear = if beside {
                    s.clear_m
                } else {
                    s.clear_m - self.cell
                };
                s.line
                    .iter()
                    .any(|&(a, b)| segment_distance(p, a, b) <= clear)
            })
    }
}

/// How many cells past a span the ground a road reads beside its own width is still kept from the bed.
const CLEAR_PAST_CELLS: f64 = 2.0;

/// How much the ground read on the centre line of a reach may stand over its water before the bed is dug deeper, in metres:
/// the rounding of the arithmetic.
const CENTRE_TOL_M: f64 = 1e-6;

/// The most the correction of the centre line lowers a vertex below the bed the reach wants at the place, in metres. A
/// place that needs more has its corners at a share of the reading too small to make up for.
const CENTRE_UNDER_M: f64 = 1.0;

/// The most the correction lowers a vertex of a small stream below the bed it wants at the place, in metres: its trough is
/// only a cell or two wide, and one deep vertex in it is a hole.
const NARROW_UNDER_M: f64 = 0.4;

/// How many times the bed under one place of the line is dug deeper before it is left as it is: each time takes the whole
/// excess of what the vertices that may be lowered carry, so a place whose other corners are not the bed's converges
/// quickly.
const CENTRE_PASSES: usize = 6;

/// The heights the four corners of a cell are lowered to so that a reading of weights `weights` comes down by
/// `excess`: only the corners `lowered` says are the bed's, each by the same drop. `None`, and nothing is lowered, where
/// they carry nothing of the reading or one would have to go more than [`CENTRE_UNDER_M`] below `surface`, the bed the
/// reach wants at the place.
fn centre_claims(
    surface: f64,
    excess: f64,
    heights: &[f64; 4],
    weights: &[f64; 4],
    lowered: [bool; 4],
    narrow: bool,
) -> Option<[Option<f64>; 4]> {
    // what the vertices of the bed among the corners carry of the reading
    let lowerable: f64 = weights
        .iter()
        .zip(lowered)
        .filter(|(_, lowered)| *lowered)
        .map(|(weight, _)| *weight)
        .sum();
    if lowerable < if narrow { NARROW_SHARE_MIN } else { 1e-9 } {
        return None;
    }
    // a small stream digs the vertices nearest the place the most, so that its trough stays narrow
    let squares: f64 = weights
        .iter()
        .zip(lowered)
        .filter(|(_, lowered)| *lowered)
        .map(|(weight, _)| weight * weight)
        .sum();
    let mut claims = [None; 4];
    for (claim, (&height, (&weight, lowered))) in claims
        .iter_mut()
        .zip(heights.iter().zip(weights.iter().zip(lowered)))
    {
        if weight > 1e-9 && lowered {
            let drop = if narrow {
                excess * weight / squares
            } else {
                excess / lowerable
            };
            // a small stream takes what it gets within the limit: a place left as it is would stand over its water
            let limit = if narrow {
                height.min(surface - NARROW_UNDER_M)
            } else {
                f64::NEG_INFINITY
            };
            *claim = Some((height - drop).max(limit));
        }
    }
    let floor = surface - CENTRE_UNDER_M;
    claims
        .iter()
        .flatten()
        .all(|&claim| claim >= floor)
        .then_some(claims)
}

/// The weights of the four corners `[(0, 0), (1, 0), (0, 1), (1, 1)]` of a cell in the three readings of the ground at the place
/// (`u`, `v`) of it: the bilinear one, the game's two triangles (the diagonal from (1, 0) to (0, 1)) and the two triangles
/// of the other diagonal, from (0, 0) to (1, 1) (water plan Task 5, review finding R1).
fn corner_weights(u: f64, v: f64) -> [[f64; 4]; 3] {
    let game = if u + v <= 1.0 {
        [1.0 - u - v, u, v, 0.0]
    } else {
        [0.0, 1.0 - v, 1.0 - u, u + v - 1.0]
    };
    let other = if u >= v {
        [1.0 - u, u - v, 0.0, v]
    } else {
        [1.0 - v, 0.0, v - u, u]
    };
    [
        [(1.0 - u) * (1.0 - v), u * (1.0 - v), (1.0 - u) * v, u * v],
        game,
        other,
    ]
}

/// The part of the segment `a`–`b` that lies on the map of `extent` metres, as the two shares of it it enters and leaves at;
/// `None` for a segment that is not on it.
fn segment_on_the_map(a: Pt, b: Pt, extent: f64) -> Option<(f64, f64)> {
    let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
    for (start, step) in [(a.0, b.0 - a.0), (a.1, b.1 - a.1)] {
        if !start.is_finite() || !step.is_finite() {
            return None;
        }
        if step.abs() < 1e-12 {
            if start < 0.0 || start > extent {
                return None;
            }
            continue;
        }
        let (from, to) = ((0.0 - start) / step, (extent - start) / step);
        enter = enter.max(from.min(to));
        leave = leave.min(from.max(to));
        if enter > leave {
            return None;
        }
    }
    Some((enter, leave))
}

/// The places of `points`, as (metres along it, place), where the ground a mesh reads on a line can reach its highest over
/// the water: where the line enters a cell and leaves it, where it crosses either diagonal of one, where the bank top has a
/// knot, and half way between those, since the ground along a line is a straight run between them for the triangles and a curve for the bilinear
/// reading. Only the part of the line on the map counts.
fn centre_places(points: &[Pt], cell: f64, extent: f64, knots: &[(f64, f64)]) -> Vec<(f64, Pt)> {
    let mut out: Vec<(f64, Pt)> = Vec::new();
    let mut run = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        if let Some((enter, leave)) = segment_on_the_map(a, b, extent) {
            let mut shares = vec![enter, leave];
            // the knots of the bank top, where the water's own surface bends
            let first = knots.partition_point(|&(at, _)| at < run);
            for &(at, _) in knots.get(first..).unwrap_or(&[]) {
                let share = (at - run) / length;
                if share > leave {
                    break;
                }
                if share >= enter {
                    shares.push(share);
                }
            }
            // the lines of the grid, and the diagonals of its cells, in units of a cell
            for (from, to) in [
                (a.0 / cell, b.0 / cell),
                (a.1 / cell, b.1 / cell),
                ((a.0 - a.1) / cell, (b.0 - b.1) / cell),
                ((a.0 + a.1) / cell, (b.0 + b.1) / cell),
            ] {
                let step = to - from;
                if !step.is_finite() || step.abs() < 1e-12 {
                    continue;
                }
                let (first, second) = (from + step * enter, from + step * leave);
                let (low, high) = (first.min(second).ceil(), first.max(second).floor());
                let mut line = low;
                while line <= high {
                    shares.push((line - from) / step);
                    line += 1.0;
                }
            }
            shares.sort_by(f64::total_cmp);
            shares.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
            let halves: Vec<f64> = shares
                .windows(2)
                .filter_map(|pair| match pair {
                    &[x, y] => Some(f64::midpoint(x, y)),
                    _ => None,
                })
                .collect();
            shares.extend(halves);
            shares.sort_by(f64::total_cmp);
            for share in shares {
                out.push((
                    run + share * length,
                    (a.0 + (b.0 - a.0) * share, a.1 + (b.1 - a.1) * share),
                ));
            }
        }
        run += length;
    }
    out
}

/// Whether `place` lies on a row or a column of the grid.
fn on_a_grid_line(place: Pt, cell: f64) -> bool {
    [place.0, place.1].iter().any(|v| {
        let cells = v / cell;
        (cells - cells.round()).abs() < 1e-6
    })
}

/// Digs the bed of `reach` deeper where the ground a mesh reads on its centre line would stand over its water: the bank top
/// of a steep reach falls fast along the line, and a vertex of the bed upstream of a step keeps the height of the bank top
/// where it lies, so the ground between it and the next vertex lies over the water below it (re-review round 3, finding R1).
///
/// Every place [`centre_places`] names is read three ways ([`corner_weights`]), and where the ground stands over the water's
/// surface (a creek, which carries none, over its bank top) the vertices of the bed among the four corners are lowered by what
/// it stands over. Only the vertices of the reach's own bed are lowered, and only lower: a bed is never raised, and no
/// bank changes. The work is the length of the line over the width of a cell, times a few.
fn dig_centre(
    base: &Heightmap,
    reach: &Reach,
    levels: &Levels,
    (in_bed, kept): (&BTreeSet<usize>, &dyn Fn(usize) -> bool),
    taken: &Taken<'_>,
    bed: &mut Bed<'_>,
) {
    let cell = f64::from(base.cell_m);
    let last = base.size.saturating_sub(1);
    let extent = f64::from(last) * cell;
    if last == 0 || !(cell.is_finite() && cell > 0.0) {
        return;
    }
    // the centre is dug to the channel's full depth under the bank top, not only to the water's surface: a bed that just
    // clears the surface has no water on it (review finding S1)
    let (_, depth, _) = figures(reach.channel);
    let knots = levels
        .reach_bank_top
        .get(&reach.id)
        .map_or(&[][..], Vec::as_slice);
    let small = is_small(reach);
    let mut places = centre_places(&reach.points, cell, extent, knots);
    if small {
        // first where the line crosses the lines of the grid, which two vertices decide: what lies between is then low
        // enough for the most part, and the bed is not dug twice
        places.sort_by_key(|&(_, place)| !on_a_grid_line(place, cell));
    }
    for (along, place) in places {
        if taken.left_out(along) {
            continue;
        }
        let Some(top) = levels.bank_top(&reach.id, along) else {
            continue;
        };
        let surface = top - depth + taken.lift(along);
        // the lowest bed the reach wants within a cell and a half of the place: on a steep reach the vertices that carry
        // the reading lie that far down the fall
        let wanted = [-1.5 * cell, 1.5 * cell]
            .iter()
            .filter_map(|&step| levels.bank_top(&reach.id, along + step))
            .map(|near| near - depth + taken.lift(along))
            .fold(surface, f64::min);
        let (gx, gy) = (place.0 / cell, place.1 / cell);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a column and a row of the grid, clamped to it"
        )]
        let (col, row) = (
            (gx.floor().max(0.0) as u32).min(last.saturating_sub(1)),
            (gy.floor().max(0.0) as u32).min(last.saturating_sub(1)),
        );
        let (u, v) = (gx - f64::from(col), gy - f64::from(row));
        let weights = corner_weights(u, v);
        let corners = [
            vertex_index(base, col, row),
            vertex_index(base, col + 1, row),
            vertex_index(base, col, row + 1),
            vertex_index(base, col + 1, row + 1),
        ];
        // a cell with a corner on the road of a culvert is read from ground that is not the water's: what is left of
        // the corners would be dug out of all proportion to make up for it
        if corners.iter().any(|&vertex| kept(vertex)) {
            continue;
        }
        for _ in 0..CENTRE_PASSES {
            let mut heights = [f64::NAN; 4];
            for (height, &vertex) in heights.iter_mut().zip(&corners) {
                *height = bed
                    .targets
                    .get(&vertex)
                    .copied()
                    .or_else(|| base.h.get(vertex).map(|h| f64::from(*h)))
                    .unwrap_or(f64::NAN);
            }
            // the slab of a small stream lies on the ground of the game, which is cut along one diagonal only
            let readings = if small {
                weights.get(1..2).unwrap_or(&[])
            } else {
                &weights[..]
            };
            let worst = readings
                .iter()
                .map(|w| {
                    let read: f64 = w.iter().zip(&heights).map(|(w, h)| w * h).sum();
                    (read - surface, w)
                })
                .filter(|(excess, _)| excess.is_finite() && *excess > CENTRE_TOL_M)
                .max_by(|a, b| a.0.total_cmp(&b.0));
            let Some((excess, w)) = worst else {
                break;
            };
            let lowered: [bool; 4] = corners.map(|vertex| in_bed.contains(&vertex));
            let Some(claims) = centre_claims(wanted, excess, &heights, w, lowered, small) else {
                break;
            };
            for (&vertex, claim) in corners.iter().zip(claims) {
                if let Some(height) = claim {
                    bed.claim(vertex, height);
                }
            }
        }
    }
}

/// The channel of `reach` as a strip: its bed as the line, the class's bank slope as its side.
///
/// `half_width` is what the carve took as the bed's half width, which is half a cell where the bed is narrower than two
/// cells. The strip carries no road slots and ranks [`CHANNEL_RANK`]: it is no road, and it holds the ground against one.
fn channel_strip(reach: &Reach, levels: &Levels, half_width: f64) -> Option<RoadStrip> {
    let mut joints: Vec<(f64, f64, f64)> = Vec::new();
    let mut side_slope: Vec<f64> = Vec::new();
    let mut along = 0.0_f64;
    for (index, &(x, y)) in reach.points.iter().enumerate() {
        let bank_top = levels.bank_top(&reach.id, along)?;
        joints.push((x, y, bank_top - reach.channel.depth_m));
        if index > 0 {
            side_slope.push(reach.channel.bank_slope);
        }
        if let Some(next) = reach.points.get(index.saturating_add(1)) {
            let span = (next.0 - x).hypot(next.1 - y);
            if span.is_finite() {
                along += span;
            }
        }
    }
    if joints.len() < 2 {
        return None;
    }
    Some(RoadStrip {
        slots: Vec::new(),
        joints,
        bridge: Vec::new(),
        junction: Vec::new(),
        side_slope,
        half_width,
        rank: CHANNEL_RANK,
    })
}

/// Raises the ground the planes of the lakes raise, as the plan of the planes says it (one computation, fix round 1): a
/// vertex of a channel or of the water of a lake keeps its own ground, and the rest is held as a lake's bed is.
fn raise_by_planes(
    base: &Heightmap,
    planes: &LakePlanes,
    small: &BTreeSet<&str>,
    bed: &mut Bed<'_>,
) {
    for (&vertex, &target) in &planes.raised {
        if bed.inside.contains(&vertex) || bed.keeps(vertex) {
            continue;
        }
        if let Some(&own) = base.h.get(vertex)
            && target > f64::from(own)
        {
            bed.fill(vertex, target, f64::from(own));
            bed.raised.insert(vertex);
        }
    }
    // the bed of a small stream rises to a sill where it meets the lake
    for (&vertex, &target) in &planes.shore {
        let dug = bed.owner.get(&vertex).and_then(|&by| bed.waters.get(by));
        let own = base.h.get(vertex).map_or(f64::NAN, |&h| f64::from(h));
        let low = bed
            .targets
            .get(&vertex)
            .is_some_and(|have| *have < target && sill_allowed(*have, own, target));
        if low
            && !bed.keeps(vertex)
            && !bed.lake.contains(&vertex)
            && dug.is_some_and(|(id, _)| small.contains(id.as_str()))
        {
            bed.targets.insert(vertex, target);
            bed.raised.insert(vertex);
        }
    }
}

/// Digs the bed and the shore of `lake` into the terrain of `base`: the bed `depth_m` below the lake's level inside its
/// outline, the shore at [`SHORE_RUN`] for its first [`SHORE_SHALLOW_M`] metres and then at [`SHORE_RUN_DEEP`] down to
/// the bed (spec 5.5, ruling 5; fix round 1, ruling M2).
///
/// An island stays land: the rings of the holes are shores like the outline's, so the ground rises to them. An
/// intermittent lake gets no bed: it holds its water only part of the year (ruling 5).
fn dig_lake(
    base: &Heightmap,
    lake: &Lake,
    levels: &Levels,
    depth_m: f64,
    planes: &LakePlanes,
    bed: &mut Bed<'_>,
) {
    let cell = f64::from(base.cell_m);
    let Some(&level) = levels.lake_level.get(&lake.id) else {
        return;
    };
    if lake.intermittent
        || !level.is_finite()
        || lake.outline.len() < 4
        || planes.dropped.contains_key(&lake.id)
    {
        return;
    }
    let Some((lo, hi)) = line_box(&lake.outline) else {
        return;
    };
    let Some(box_) = grid_box(base, lo, hi) else {
        return;
    };
    let width = usize::try_from(box_.cols.1.saturating_sub(box_.cols.0))
        .unwrap_or(0)
        .saturating_add(1);
    let height = usize::try_from(box_.rows.1.saturating_sub(box_.rows.0))
        .unwrap_or(0)
        .saturating_add(1);
    let Some(cells) = width.checked_mul(height) else {
        return;
    };
    // what lies in the water, even-odd over the outline and the islands
    let mut inside = vec![false; cells];
    fill_inside(lake, box_, cell, width, &mut inside);
    // how far the vertices in the water lie from their shore, for the ones within the shore's reach of it
    let run_m = shore_reach_m(depth_m);
    let mut near: BTreeMap<usize, f64> = BTreeMap::new();
    for ring in std::iter::once(&lake.outline).chain(lake.holes.iter()) {
        for pair in ring.windows(2) {
            let &[a, b] = pair else {
                continue;
            };
            mark_shore(base, box_, (a, b), run_m, cell, width, &inside, &mut near);
        }
    }
    let undug = planes.undug.get(&lake.id);
    // the most water the lake holds anywhere: less than the swim depth is a lake a player wades through
    let mut deepest_m = 0.0_f64;
    for row in box_.rows.0..=box_.rows.1 {
        for col in box_.cols.0..=box_.cols.1 {
            let offset = offset_of(box_, col, row, width);
            if !inside.get(offset).copied().unwrap_or(false) {
                continue;
            }
            let vertex = vertex_index(base, col, row);
            let Some(&ground) = base.h.get(vertex) else {
                continue;
            };
            let reached = near
                .get(&vertex)
                .map_or(depth_m, |distance| shore_depth(*distance, depth_m));
            deepest_m = deepest_m.max(reached);
            if bed.keeps(vertex) || undug.is_some_and(|undug| undug.contains(&vertex)) {
                continue;
            }
            // what the lake digs is the water's ground, held against the roads and the rails as a channel's bed is
            // (review finding N2): a road across the bed may not fill it back up
            if level - reached < f64::from(ground) {
                bed.cut(vertex, level - reached, f64::from(ground));
                bed.inside.insert(vertex);
            }
            // the ground under the water of a lake is the water's, whether the lake dug it or not: a vertex that already
            // lies under the bed keeps its own ground and a road may not fill it (review finding N12)
            bed.lake.insert(vertex);
        }
    }
    if deepest_m < SWIM_DEPTH_M
        && let Some(at) = on_the_map(&lake.outline, base)
    {
        bed.shallow.push((lake.clone(), deepest_m, at));
    }
}

/// Marks the vertices of the box in `box_` that lie in the water of `lake`, row by row and even-odd over its outline
/// and its islands: the crossings of every ring with the row are the places the water begins and ends.
fn fill_inside(lake: &Lake, box_: Box, cell: f64, width: usize, inside: &mut [bool]) {
    let mut crossings: Vec<f64> = Vec::new();
    for row in box_.rows.0..=box_.rows.1 {
        let y = f64::from(row) * cell;
        crossings.clear();
        for ring in std::iter::once(&lake.outline).chain(lake.holes.iter()) {
            for pair in ring.windows(2) {
                let &[a, b] = pair else {
                    continue;
                };
                // the half-open rule: a point of the ring counts for the edge above it, so that a corner crosses once
                if (a.1 > y) != (b.1 > y) {
                    let x = a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1);
                    if x.is_finite() {
                        crossings.push(x);
                    }
                }
            }
        }
        crossings.sort_by(f64::total_cmp);
        for &[from, to] in crossings.as_chunks::<2>().0 {
            for col in box_.cols.0..=box_.cols.1 {
                let x = f64::from(col) * cell;
                if x >= from && x < to {
                    let offset = offset_of(box_, col, row, width);
                    if let Some(flag) = inside.get_mut(offset) {
                        *flag = true;
                    }
                }
            }
        }
    }
}

/// Marks how far the vertices in the water near the edge `(a, b)` of a lake lie from it, where that is closer than what
/// they have: the shore of the lake is every edge of its outline and of its islands (ruling 5).
#[expect(
    clippy::too_many_arguments,
    reason = "one input per part of the shore: the map, its box, the edge, the run, the water and where the distances go"
)]
fn mark_shore(
    base: &Heightmap,
    box_: Box,
    (a, b): (Pt, Pt),
    run_m: f64,
    cell: f64,
    width: usize,
    inside: &[bool],
    near: &mut BTreeMap<usize, f64>,
) {
    if !run_m.is_finite() || run_m <= 0.0 {
        return;
    }
    let Some(edge) = grid_box(
        base,
        (a.0.min(b.0) - run_m, a.1.min(b.1) - run_m),
        (a.0.max(b.0) + run_m, a.1.max(b.1) + run_m),
    ) else {
        return;
    };
    for row in edge.rows.0.max(box_.rows.0)..=edge.rows.1.min(box_.rows.1) {
        for col in edge.cols.0.max(box_.cols.0)..=edge.cols.1.min(box_.cols.1) {
            let offset = offset_of(box_, col, row, width);
            if !inside.get(offset).copied().unwrap_or(false) {
                continue;
            }
            let at = (f64::from(col) * cell, f64::from(row) * cell);
            let distance = segment_distance(at, a, b);
            if !distance.is_finite() || distance > run_m {
                continue;
            }
            let vertex = vertex_index(base, col, row);
            match near.get(&vertex) {
                Some(have) if *have <= distance => {}
                _ => {
                    near.insert(vertex, distance);
                }
            }
        }
    }
}

/// The columns and the rows of `base` that lie in the box from `lo` to `hi`, clamped to the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Box {
    /// The first and the last column.
    cols: (u32, u32),
    /// The first and the last row.
    rows: (u32, u32),
}

/// The columns and rows of `base` inside the box from `lo` to `hi`, or `None` where it lies off the grid.
fn grid_box(base: &Heightmap, lo: Pt, hi: Pt) -> Option<Box> {
    if !(lo.0.is_finite() && lo.1.is_finite() && hi.0.is_finite() && hi.1.is_finite()) {
        return None;
    }
    let last = base.size.saturating_sub(1);
    if base.size == 0 || base.h.len() != usize::try_from(base.size).unwrap_or(0).pow(2) {
        return None;
    }
    let cell = f64::from(base.cell_m).max(f64::MIN_POSITIVE);
    let clamped = |value: f64| -> u32 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the value is clamped to the grid, whose side is 8192 at most"
        )]
        let index = (value / cell).floor().clamp(0.0, f64::from(last)) as u32;
        index
    };
    let cols = (clamped(lo.0), clamped(hi.0));
    let rows = (clamped(lo.1), clamped(hi.1));
    if cols.0 > cols.1 || rows.0 > rows.1 {
        return None;
    }
    // a box that lies wholly beside the grid claims nothing
    if lo.0 > f64::from(last) * cell || lo.1 > f64::from(last) * cell || hi.0 < 0.0 || hi.1 < 0.0 {
        return None;
    }
    Some(Box { cols, rows })
}

/// The index of the vertex at `col` and `row` in [`Heightmap::h`].
fn vertex_index(base: &Heightmap, col: u32, row: u32) -> usize {
    let size = u64::from(base.size);
    let index = u64::from(row) * size + u64::from(col);
    usize::try_from(index).unwrap_or(usize::MAX)
}

/// Where `col` and `row` lie in a box of `width` columns, counted from [`Box::cols`].
fn offset_of(box_: Box, col: u32, row: u32, width: usize) -> usize {
    let dx = usize::try_from(col.saturating_sub(box_.cols.0)).unwrap_or(0);
    let dy = usize::try_from(row.saturating_sub(box_.rows.0)).unwrap_or(0);
    dy.saturating_mul(width).saturating_add(dx)
}

/// The lower and the upper corner of the box of `points`, or `None` for no point at all.
fn line_box(points: &[Pt]) -> Option<(Pt, Pt)> {
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut seen = false;
    for &(x, y) in points {
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        seen = true;
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    seen.then_some((lo, hi))
}

/// The cells of a grid of `cell` metres that the line `points` crosses, as `(col, row)`.
///
/// The line is walked in steps of an eighth of a cell and marks the cell of every place it meets; a cell is named by its
/// lower-left corner on the grid, so a vertex that is a corner of a crossed cell is one of the bed's (review finding I6).
/// A line drawn along a row so names the cells above it, and their corners are the two rows of vertices beside it. A cell
/// of no number and a line of no point mark nothing.
fn crossed_cells(points: &[Pt], cell: f64) -> BTreeSet<(u32, u32)> {
    let mut cells: BTreeSet<(u32, u32)> = BTreeSet::new();
    if !cell.is_finite() || cell <= 0.0 || points.is_empty() {
        return cells;
    }
    let step = cell / 8.0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a place on the grid, checked not to be negative and far below u32::MAX"
    )]
    let mark = |cells: &mut BTreeSet<(u32, u32)>, x: f64, y: f64| {
        let (at_x, at_y) = (x / cell, y / cell);
        if !(at_x.is_finite() && at_y.is_finite()) || at_x < 0.0 || at_y < 0.0 {
            return;
        }
        cells.insert((at_x.floor() as u32, at_y.floor() as u32));
    };
    let first = points.first().copied().unwrap_or((0.0, 0.0));
    mark(&mut cells, first.0, first.1);
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let span = (b.0 - a.0).hypot(b.1 - a.1);
        if !span.is_finite() {
            continue;
        }
        let steps = (span / step).ceil().max(1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the number of steps of a line inside the grid, far below u32::MAX"
        )]
        let steps = steps.min(1.0e6) as u32;
        for step_index in 0..=steps {
            let t = f64::from(step_index) / f64::from(steps);
            mark(&mut cells, a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
    }
    cells
}

/// Whether the vertex (`col`, `row`) is a corner of any of the `crossed` cells: a cell is named by its lower-left corner
/// on the grid, so the four cells around a vertex are the ones to look at.
fn corner_of_a_crossed_cell(crossed: &BTreeSet<(u32, u32)>, col: u32, row: u32) -> bool {
    [(0_u32, 0_u32), (1, 0), (0, 1), (1, 1)]
        .iter()
        .any(|&(left, below)| {
            crossed.contains(&(col.saturating_sub(left), row.saturating_sub(below)))
        })
}

/// The column and the row of a vertex index of a grid of `size` vertices a side.
fn vertex_column_and_row(size: u32, vertex: usize) -> (u32, u32) {
    let cells_a_side = usize::try_from(size).unwrap_or(0).max(1);
    let col = vertex.checked_rem(cells_a_side).unwrap_or(0);
    let row = vertex.checked_div(cells_a_side).unwrap_or(0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a column and a row of a grid of at most u32::MAX vertices a side"
    )]
    let at = (col as u32, row as u32);
    at
}

/// The place of `points` nearest every vertex that lies within `reach_out` of it, and how far along the line that place
/// is, by the index of the vertex.
///
/// The line is walked segment by segment, each segment with its own box of the grid, so that the work is bounded by the
/// box of each segment and not by the box of the whole line (review finding I7). A vertex two segments reach equally
/// nearly keeps the first, as [`nearest_on`] does, so a bed dug this way is the bed of the walk over the whole line.
fn nearest_by_vertex(
    base: &Heightmap,
    points: &[Pt],
    cell: f64,
    reach_out: f64,
) -> BTreeMap<usize, (f64, f64)> {
    if points.is_empty() || !reach_out.is_finite() || reach_out < 0.0 {
        return BTreeMap::new();
    }
    // every place found, in the order of the line; the nearest of each vertex is taken at the end
    let mut found: Vec<(usize, (f64, f64))> = Vec::new();
    let surely_out = reach_out * reach_out * (1.0 + 1e-12);
    let mut met = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let span = (b.0 - a.0).hypot(b.1 - a.1);
        if !span.is_finite() {
            continue;
        }
        let Some(box_) = grid_box(
            base,
            (a.0.min(b.0) - reach_out, a.1.min(b.1) - reach_out),
            (a.0.max(b.0) + reach_out, a.1.max(b.1) + reach_out),
        ) else {
            continue;
        };
        for row in box_.rows.0..=box_.rows.1 {
            for col in box_.cols.0..=box_.cols.1 {
                let vertex = vertex_index(base, col, row);
                let at = (f64::from(col) * cell, f64::from(row) * cell);
                let (distance, t) = if span > 0.0 {
                    let t = (((at.0 - a.0) * (b.0 - a.0) + (at.1 - a.1) * (b.1 - a.1))
                        / (span * span))
                        .clamp(0.0, 1.0);
                    let on = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    let (dx, dy) = (at.0 - on.0, at.1 - on.1);
                    if dx * dx + dy * dy > surely_out {
                        continue;
                    }
                    (dx.hypot(dy), t)
                } else {
                    ((at.0 - a.0).hypot(at.1 - a.1), 0.0)
                };
                if distance > reach_out {
                    continue;
                }
                let along = met + span * t;
                found.push((vertex, (distance, along)));
            }
        }
        met += span;
    }
    if points.len() == 1 {
        // a reach of one point is that place, and the distance to it
        let Some(&first) = points.first() else {
            return BTreeMap::new();
        };
        let Some(box_) = grid_box(
            base,
            (first.0 - reach_out, first.1 - reach_out),
            (first.0 + reach_out, first.1 + reach_out),
        ) else {
            return BTreeMap::new();
        };
        for row in box_.rows.0..=box_.rows.1 {
            for col in box_.cols.0..=box_.cols.1 {
                let at = (f64::from(col) * cell, f64::from(row) * cell);
                let distance = (at.0 - first.0).hypot(at.1 - first.1);
                if distance <= reach_out {
                    found.push((vertex_index(base, col, row), (distance, 0.0)));
                }
            }
        }
    }
    // of one vertex the nearest first, and of equally near ones the first along the line: the sort is stable
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.0.total_cmp(&b.1.0)));
    found.dedup_by_key(|(vertex, _)| *vertex);
    found.into_iter().collect()
}

/// Where the segments `a`–`b` and `c`–`d` cross, if they do at a single point: `None` for parallel segments and for
/// ones that cross outside the two. An end counts: two segments that only touch at one end cross there, and a road that
/// ends on a reach's line crosses it.
#[expect(
    clippy::many_single_char_names,
    reason = "the two segments are a-b and c-d, and t and u are how far along each the crossing lies"
)]
pub(crate) fn segment_crossing(a: Pt, b: Pt, c: Pt, d: Pt) -> Option<Pt> {
    let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
    let denominator = r.0 * s.1 - r.1 * s.0;
    if !denominator.is_finite() || denominator.abs() < 1e-12 {
        return None;
    }
    let (dx, dy) = (c.0 - a.0, c.1 - a.1);
    let t = (dx * s.1 - dy * s.0) / denominator;
    let u = (dx * r.1 - dy * r.0) / denominator;
    if !(0.0..=1.0).contains(&t) || !(0.0..=1.0).contains(&u) {
        return None;
    }
    let at = (a.0 + t * r.0, a.1 + t * r.1);
    (at.0.is_finite() && at.1.is_finite()).then_some(at)
}

/// How far `p` lies from the line `points`, and how far along it the nearest place is, in metres from its first point.
///
/// `None` for a line of no points. A line of one point is that place, and the distance to it.
pub(super) fn nearest_on(points: &[Pt], p: Pt) -> Option<(f64, f64)> {
    let &first = points.first()?;
    if points.len() < 2 {
        return Some(((p.0 - first.0).hypot(p.1 - first.1), 0.0));
    }
    let mut best: Option<(f64, f64)> = None;
    let mut met = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let span = (b.0 - a.0).hypot(b.1 - a.1);
        if !span.is_finite() {
            continue;
        }
        let (distance, t) = if span > 0.0 {
            let t = (((p.0 - a.0) * (b.0 - a.0) + (p.1 - a.1) * (b.1 - a.1)) / (span * span))
                .clamp(0.0, 1.0);
            let at = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            ((p.0 - at.0).hypot(p.1 - at.1), t)
        } else {
            ((p.0 - a.0).hypot(p.1 - a.1), 0.0)
        };
        if best.is_none_or(|(closest, _)| distance < closest) {
            best = Some((distance, met + span * t));
        }
        met += span;
    }
    best
}

/// A height of the map as the terrain grid keeps it, far inside the range the game reads.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a height of a map in metres, far inside the f32 range the game keeps"
)]
fn narrow(value: f64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    //! The walk of a reach by its segments: the same bed as the walk over the whole line (review finding I7).

    use super::{nearest_by_vertex, nearest_on, on_the_map, vertex_index};
    use crate::corridor::Pt;
    use crate::heightmap::Heightmap;

    /// A flat grid of `size` vertices a side, `cell` metres apart.
    fn flat(size: u32, cell: f32) -> Heightmap {
        Heightmap {
            size,
            cell_m: cell,
            h: vec![100.0; usize::try_from(size).unwrap_or(0).pow(2)],
        }
    }

    #[test]
    fn a_ring_off_the_map_stands_where_it_meets_the_map() {
        // A finding stands on the map (review finding M4): a ring whose outline is wholly off it, but which reaches over
        // its edge, stands where an edge of it enters the map; one that never comes near it has nowhere to stand.
        let base = flat(201, 1.0); // 201 vertices a metre apart: 0 to 200 m
        let over_the_edge = vec![
            (-10.0, 100.0),
            (201.5, 90.0),
            (201.5, 110.0),
            (-10.0, 100.0),
        ];
        let at = on_the_map(&over_the_edge, &base).expect("the ring reaches over the map's edge");
        assert!(
            (0.0..=200.0).contains(&at.0) && (0.0..=200.0).contains(&at.1),
            "the place {at:?} is not on the map"
        );
        // and it is a place of the ring: one of its edges passes through it, where the ring meets the map's edge
        let nearest = over_the_edge
            .windows(2)
            .filter_map(|pair| match pair {
                &[a, b] => Some(crate::lot::segment_distance(at, a, b)),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            nearest < 1e-6,
            "the place {at:?} is {nearest} m off the ring"
        );
        // wholly off the map, and out of reach of its edge
        let away = vec![(210.0, 90.0), (240.0, 90.0), (240.0, 110.0), (210.0, 90.0)];
        assert_eq!(on_the_map(&away, &base), None);
        // a ring with a point on the map takes that point, whatever its first point is
        let mut partly = away.clone();
        partly.insert(0, (210.0, 95.0));
        partly.push((195.0, 95.0));
        assert_eq!(on_the_map(&partly, &base), Some((195.0, 95.0)));
    }

    #[test]
    fn the_segment_walk_finds_the_place_the_whole_line_finds() {
        let cell = 4.0_f64;
        let base = flat(41, 4.0);
        let reach_out = 30.0_f64;
        let shapes: Vec<Vec<Pt>> = vec![
            // a straight line
            vec![(20.0, 60.0), (140.0, 60.0)],
            // a diagonal
            vec![(20.0, 20.0), (140.0, 140.0)],
            // a V, whose corner two segments reach equally nearly
            vec![(20.0, 20.0), (80.0, 140.0), (140.0, 20.0)],
            // a zigzag of several points, one of them repeated (no length at all)
            vec![
                (20.0, 20.0),
                (20.0, 20.0),
                (60.0, 120.0),
                (100.0, 40.0),
                (140.0, 130.0),
            ],
            // a line that leaves the grid on both sides
            vec![(-50.0, 60.0), (200.0, 90.0)],
            // a reach of one point
            vec![(80.0, 80.0)],
        ];
        for points in shapes {
            let walked = nearest_by_vertex(&base, &points, cell, reach_out);
            for row in 0..base.size {
                for col in 0..base.size {
                    let at = (f64::from(col) * cell, f64::from(row) * cell);
                    let whole = nearest_on(&points, at);
                    let step = walked.get(&vertex_index(&base, col, row)).copied();
                    match (step, whole) {
                        (Some((walked_m, walked_along)), Some((whole_m, whole_along))) => {
                            assert!(
                                (walked_m - whole_m).abs() < 1e-12,
                                "{points:?}: at {at:?} the walk is {walked_m} m away, the line {whole_m} m"
                            );
                            assert!(
                                (walked_along - whole_along).abs() < 1e-9,
                                "{points:?}: at {at:?} the walk is {walked_along} m along, the line {whole_along} m"
                            );
                        }
                        (None, Some((whole_m, _))) => assert!(
                            whole_m > reach_out,
                            "{points:?}: at {at:?} the walk found nothing, the line is {whole_m} m away"
                        ),
                        (Some(_), None) => {
                            panic!("{points:?}: the line has no nearest place at {at:?}")
                        }
                        (None, None) => {}
                    }
                }
            }
        }
    }

    #[test]
    fn a_small_share_of_a_cell_does_not_dig_a_vertex_far_below_the_bed() {
        // the bed wants the reading at 10 m; only one corner is the bed's, with 1 % of the reading
        let heights = [12.0, 10.0, 12.0, 12.0];
        let weights = [0.49, 0.01, 0.25, 0.25];
        let lowered = [false, true, false, false];
        assert_eq!(
            super::centre_claims(10.0, 1.98, &heights, &weights, lowered, false),
            None
        );
        // half of the reading digs it no further than the bound
        let weights = [0.2, 0.5, 0.15, 0.15];
        let claims = super::centre_claims(10.0, 0.3, &heights, &weights, lowered, false).unwrap();
        assert_eq!(claims, [None, Some(9.4), None, None]);
    }
}
