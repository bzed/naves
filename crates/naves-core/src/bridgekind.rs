// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an OpenStreetMap bridge is built from, and how far it grows into the road beside it.
//!
//! [`choose`] is the table of the design:
//!
//! - a bridge of at most [`FILL_MAX_M`] is plain road on the terrain;
//! - where nothing is underneath ([`underneath`]: no water, no gap of [`LEVEL_MAX_M`] and no road below), an
//!   embankment: plain road that the dips stage fills the ground up to, and no part of its own
//!   ([`BridgeKind::Embankment`]);
//! - where only small streams pass underneath ([`WaterUnder`]: streams, ditches and drains of at most
//!   [`CULVERT_WATER_MAX_M`]) and the line stands less than [`CULVERT_MAX_M`] above the stream's ground (however low),
//!   the same embankment with a culvert pipe under it, scaled to fit and stuck into the ground where the fill is low
//!   ([`BridgeKind::Culvert`]);
//! - one model of [`bridge_for`] at its own size across the whole bridge, the shortest that is at least as long as
//!   it (a chain of the family's longest model where none is), grown into the road at both ends
//!   ([`straight_room`]), where the road line under it stays within [`GROW_SIDEWAYS_M`] of the straight deck and its
//!   deck is clear of the roads beside it and of their ground ([`BridgeSite::others`], [`DECK_CLEAR_M`],
//!   [`DECK_ABOVE_M`]);
//! - where no model fits and something passes underneath, one model over the crossing interval and road on an
//!   embankment around it;
//! - where no single model follows the turn of that crossing but the line is gentle enough, a chain of straight
//!   models along it, each on a chord of its own ([`chord_stations`], [`BridgeKind::Curve`]); never over a road
//!   below;
//! - where no model fits over the crossing, a row of concrete panels at their own size, as wide as the road and
//!   growing only where a road below needs more ([`panel_grid`]).
//!
//! [`fit_bridges`] does this for every bridge of a road graph and says for each what it became and why.
//!
//! All lengths are metres on the map.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::fmt;

use crate::bridgefit::{
    Below, BelowFit, Chain, Fit, Need, below_fits, below_interval, clearance_thickness, fit_over,
};
use crate::catalog::{BridgeModel, Family, PartShape, PieceCatalog, Pipe, RoadLook, Slab};
use crate::conform::FILL_SLOPE;
use crate::features::WaterKind;
use crate::junctions::HOLD_M;
use crate::roadnet::{
    BridgeOverRoad, Levelled, LevelledLine, RoadGraph, Stretch, built_as_bridge, crossings_of,
    crossings_under, grow_into, polyline_length, slice_points,
};
use crate::roadplace::{bridge_for, model_name};
use crate::water::stands::REACH_LOWER_MAX_M;
use crate::water::{BANK_FREEBOARD_M, WATER_CLEARANCE_ROW_M};

/// A bridge of at most this length is plain road on the terrain (filled), with no finding; not where it
/// touches a node where only bridges meet.
pub const FILL_MAX_M: f64 = 3.0;
/// How high, in metres, a bridge's line must stand above what lies under it to be a bridge at all: less than this and
/// it is plain road (an [`BridgeKind::Embankment`] held to its line, with the ground filled up to it), and a road it
/// crosses meets it in a level crossing (see [`crate::roadnet::level_low_crossings`]). A bridge is measured against
/// the original ground of the road below it at the crossing, and against the lowest original ground under its line
/// where it crosses no road (see [`deep_gaps`]). Water keeps a bridge whatever its height.
pub const LEVEL_MAX_M: f64 = 10.0;
/// A bridge whose line stands less than this many metres above the original ground of a small stream at the
/// crossing, over nothing but small streams, is a fill with a culvert ([`BridgeKind::Culvert`]); a higher one keeps
/// its bridge.
pub const CULVERT_MAX_M: f64 = 6.0;
/// The widest a water line may be, by its width tag (2 m where it has none: see
/// [`crate::features::WaterLine::width`]), to count as a small stream that a culvert carries under the road, in
/// metres. It lies below the pipe's 2.63 m. Only streams, ditches and drains are small streams.
pub const CULVERT_WATER_MAX_M: f64 = 2.5;
/// The cover over a culvert pipe, in metres: the pipe's top lies this far under the bridge's line.
pub const COVER_M: f64 = 0.5;
/// The least height, in metres, the top of a culvert pipe must stand above the stream's ground for a pipe to be
/// placed: where the pipe would lie buried (the road level with the ground) the road crosses the stream on the
/// ground, without a pipe.
pub const PIPE_SHOW_M: f64 = 0.3;
/// How much of the crossing under a bridge a part must cover beyond the crossing itself, on each side, in metres.
pub const WATER_MARGIN_M: f64 = 1.0;
/// The room a bridge span may reach past the end of its stretch ([`straight_room`]) is cut where the road beyond
/// turns by more than this many degrees in total from the stretch's own heading at its end on: a span lies on one
/// straight line, and the road it covers must be straight there. Bridge models grow by [`GROW_SIDEWAYS_M`] instead.
pub const SPAN_TURN_MAX_DEG: f64 = 5.0;
/// The farthest, in metres, the road line under a straight model may stray sideways from the model's deck: a deck
/// is laid straight on the chord between the ends of the road the model spans (see
/// [`crate::roadplace::place_network`]), and its ends may lie in the banks, so what a model can cover is a road
/// that stays near that chord, not one that is straight. The same value as [`crate::dips::BRIDGE_STRAIGHT_M`].
pub const GROW_SIDEWAYS_M: f64 = 2.0;
/// How far from the centre line of a railway that the road crosses at one height beyond it a road bridge's deck ends at
/// least, in metres, measured square to the track (R62): half the crossing block's width (3.28 m, the narrow-gauge block
/// 4.08 m) and a road joint between the block and the deck.
pub const BRIDGE_CLEAR_OF_TRACK_M: f64 = 4.08 / 2.0 + crate::limits::RAMP_JOINT_MIN_M;

/// The road a bridge grows into keeps at least this much of its length (so a grown bridge ends this far
/// before another bridge or a dead end, and a model this far before the area of a junction, which it keeps free as
/// well: [`crate::junctions::HOLD_M`] plus half the widest road piece there, see `End::model_room`).
pub const GROW_KEEP_M: f64 = 1.0;
/// How far from its polyline a [`BridgeLine`] reaches, in metres: a road of one of the line's stretches that is
/// further from the line keeps its ground.
pub const BRIDGE_LINE_REACH_M: f64 = 2.0;
/// A model on posts is used only where the original ground under every post is at most this far above the
/// deck level (and within the posts' reach below it).
pub const POST_ABOVE_DECK_M: f64 = 0.5;
/// The original ground under a post is sampled every this many metres, along and across.
pub const GROUND_STEP_M: f64 = 1.0;
/// Models that are never laid end to end (the design's non-goal: chains of `bridge_wood2`).
pub const UNCHAINED_MODELS: [&str; 1] = ["bridge_wood2"];
/// At a joint of a [`BridgeKind::Curve`] the next model turns by at most this many degrees against the one before
/// it: the decks then overlap at the outer edge and leave a wedge of less than half a metre open at the inner edge
/// of a 7.6 m deck.
pub const CHAIN_JOINT_MAX_DEG: f64 = 7.5;
/// The most models in a [`BridgeKind::Curve`] (a guard against absurd input, and a limit on how open the wedges
/// between the decks get).
pub const MAX_CURVE_CHAIN: usize = 4;
/// The most panels along a row or side by side, and the most models in a chain (a guard against absurd input).
pub const MAX_PARTS: usize = 1000;
/// How far, in metres, the deck of a model must stay from the footprint of a road beside it (see
/// [`BridgeSite::others`]): the deck's half width, the half width of a piece of that road and this margin together
/// must not reach it. A model grows into the road at its ends, and where another road runs beside or ends at that
/// road its ground is held there; a deck over it would stand in that road's earthwork (the finding `bridge_buried`)
/// where that road's ground is higher than the deck's (see [`DECK_ABOVE_M`]).
pub const DECK_CLEAR_M: f64 = 1.0;
/// How far, in metres, the ground of a road beside a bridge may stand above the deck's surface where that road
/// enters the deck's footprint ([`DECK_CLEAR_M`]) without keeping a model off the bridge: a road that forks off the
/// bridge's road at the deck's own level, or runs in a cutting below it, passes under the deck's earthwork and is no
/// obstacle, while one whose ground stands higher by more than this is (the deck would stand in that road's
/// ground). Where a road enters the footprint on a slope, the deck's own line and the road's are interpolated along
/// the way the road comes in (see [`BridgeSite::others`], [`Fallback::ModelOverRoad`]).
pub const DECK_ABOVE_M: f64 = 0.5;
/// How near, in metres, a road must come to a bridge's line to be one of the roads beside it
/// ([`BridgeSite::others`]): more than the widest deck, the widest piece of another road and [`DECK_CLEAR_M`] can
/// reach, with room to spare, so that a road it cannot reach costs nothing to leave out.
const NEAR_ROAD_M: f64 = 40.0;

/// The radius, in metres, taken for the tightest curve a road can make where the family's pieces have no arc.
pub const LEAD_RADIUS_M: f64 = 15.0;
/// The shortest straight lead on a bridge's axis, in metres.
pub const LEAD_MIN_M: f64 = 4.0;
/// A neighbour that leaves a bridge's end within this many degrees of the bridge's own heading needs no lead.
pub const LEAD_MIN_TURN_DEG: f64 = 1.0;
/// How far, in degrees, the line from the end of the lead to the neighbour's own path may turn away from that
/// path (the lead's far end is taken far enough along the path for that, as far as there is room).
pub const LEAD_BLEND_DEG: f64 = 5.0;

/// Lengths closer than this are equal.
const EPS_M: f64 = 1e-6;
/// The most ground samples along or across one post.
const MAX_POST_SAMPLES: usize = 64;

/// What an OpenStreetMap bridge is built from.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeKind {
    /// Plain road on the terrain.
    Fill,
    /// Plain road on an embankment: held to the [`BridgeLine`] between the ground at the bridge's two ends (so the
    /// road does not follow a gap down), with the ground filled up to it. No part of its own.
    Embankment,
    /// Plain road on an embankment like [`BridgeKind::Embankment`] (held to the [`BridgeLine`], the ground filled up
    /// to it), with a concrete pipe under it at each small stream it crosses, laid along the stream. The pipes are
    /// placed by the road placement; here is what it needs.
    Culvert {
        /// The crossings, in order along the bridge from its start.
        crossings: Vec<CulvertCrossing>,
        /// The pipe of the catalog.
        pipe: Pipe,
    },
    /// Concrete panels laid crosswise as a grid, `count` along the bridge's own line from its start to its end
    /// (each on the line's heading there) and `abreast` side by side, so that they cover the bridge and come at
    /// least as wide as the road. `scale` is always 1 (a bridge is never scaled); it stays in the kind and in the
    /// report.
    Panels {
        /// How many panels along the bridge.
        count: usize,
        /// How many panels side by side.
        abreast: usize,
        /// The scale of every panel.
        scale: f64,
    },
    /// A bridge model (its path in the catalog), `count` of them end to end: across the whole bridge, or over the
    /// crossing under it with road on an embankment around (see [`Choice::on_embankment`]).
    Model {
        /// The model's path.
        model: String,
        /// How many end to end.
        count: usize,
    },
    /// A chain of bridge models (its path in the catalog) along a curve: `count` of them, each at its own size on a
    /// chord of the bridge's line (see [`chord_stations`]), the next one starting where the one before it ends with
    /// a turn of at most [`CHAIN_JOINT_MAX_DEG`], over the crossing under the bridge and with road on an embankment
    /// around it (`Choice::on_embankment`). Never over a road below: the openings under it are measured along one
    /// straight line.
    Curve {
        /// The model's path.
        model: String,
        /// How many along the curve.
        count: usize,
    },
}

/// One crossing of a small stream under a [`BridgeKind::Culvert`].
#[derive(Debug, Clone, PartialEq)]
pub struct CulvertCrossing {
    /// The kind of the water line.
    pub kind: WaterKind,
    /// Where the water line crosses the bridge's line, in map metres.
    pub at: (f64, f64),
    /// The unit heading of the water line there, in map metres (x east, y north).
    pub heading: (f64, f64),
    /// The original ground at the crossing.
    pub ground: f64,
    /// How far the bridge's line stands above that ground, in metres.
    pub height: f64,
    /// The scale of the pipe model, 1 or less: the pipe's diameter is the room under the line less the
    /// [`COVER_M`], but at least the stream's width and at most the model's own, over the model's diameter.
    pub scale: f64,
    /// The height of the pipe's lowest point (absolute): where it rests on the stream's ground, or, where the fill is
    /// too low for that, the [`COVER_M`] and the pipe's diameter under the bridge's line, in the ground. A pipe need
    /// not be passable or visible at its ends.
    pub bottom: f64,
    /// How many pipes lie end to end along the stream: the footprint of the fill across the stream, the road's
    /// width and, on each side, the fill's run (`height` over [`crate::conform::FILL_SLOPE`], the gentlest slope of
    /// an embankment), over the scaled pipe's length, rounded up; at least 1.
    pub count: usize,
}

impl fmt::Display for BridgeKind {
    /// `fill`, `embankment`, `culvert x 3`, `panels 3 x 2 at scale 1.00` (along x abreast), `bridge_wood2 x 1` or
    /// `bridge_concrete3 x 2 on a curve`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BridgeKind::Fill => write!(f, "fill"),
            BridgeKind::Embankment => write!(f, "embankment"),
            BridgeKind::Culvert { crossings, .. } => {
                write!(
                    f,
                    "culvert x {}",
                    crossings.iter().map(|c| c.count).sum::<usize>()
                )
            }
            BridgeKind::Panels {
                count,
                abreast,
                scale,
            } => write!(f, "panels {count} x {abreast} at scale {scale:.2}"),
            BridgeKind::Model { model, count } => write!(f, "{} x {count}", model_name(model)),
            BridgeKind::Curve { model, count } => {
                write!(f, "{} x {count} on a curve", model_name(model))
            }
        }
    }
}

/// Why a bridge is not built from the part the table gives first.
#[derive(Debug, Clone, PartialEq)]
pub enum Fallback {
    /// Over water that Náves bridges itself: what hangs under the model would stand in the ground there, which
    /// the deck at its wanted height over the water leaves no room for (see
    /// [`choose_over_water`](crate::water::bridges::choose_over_water)). The next model is tried.
    ModelTooDeep {
        /// The model's path.
        model: String,
        /// How much room is missing, in metres, at the worst place.
        missing_m: f64,
    },
    /// Over water that Náves bridges itself: an end of the model would stand higher over the ground than a deck end
    /// that the ground reaches, [`FILL_MAX_M`]. The next model is tried.
    ModelEndsHigh {
        /// The model's path.
        model: String,
        /// How high the end stands, in metres.
        above_m: f64,
    },
    /// The model has no room along the straight road: the next model is tried.
    ModelNoRoom {
        /// The model's path.
        model: String,
    },
    /// The model would lie more than [`GROW_SIDEWAYS_M`] to the side of the straight chord its deck is laid on: the
    /// next model is tried.
    ModelStrays {
        /// The model's path.
        model: String,
        /// How far the road line strays from the deck, in metres.
        m: f64,
    },
    /// No model of the road could be laid: an embankment where nothing passes underneath, else a part over the
    /// crossing or a panel row.
    NoModelFits,
    /// No model fits over what passes underneath the bridge, even over the crossing alone: a panel row.
    PanelsOverCrossing,
    /// No single model follows the turn of the line over what passes underneath, so the decks are chained along it
    /// (see [`BridgeKind::Curve`]).
    CurveChain,
    /// The panel grid over a road below was lengthened into the road beside the bridge, by this much at its
    /// start and at its end, so that the road passes under it.
    GridLengthened {
        /// How much it reaches past the bridge's start and past its end, in metres.
        by: (f64, f64),
    },
    /// The model would stand on a road below the bridge (or end on it) wherever it lies within the straight
    /// room: a panel row instead.
    ModelBlocksRoad {
        /// The model's path.
        model: String,
    },
    /// The model's deck would lie over a road beside the bridge, or under its ground where that road's ground stands
    /// higher than the deck (see [`BridgeSite::others`], [`DECK_CLEAR_M`] and [`DECK_ABOVE_M`]): the next model is
    /// tried.
    ModelOverRoad {
        /// The model's path.
        model: String,
        /// The road whose ground its deck would cover, by id.
        road: String,
        /// How far that road's ground stands above the deck where it enters it, in metres; not a number where the
        /// road's height there is not one.
        above: f64,
    },
    /// The install has no panels and no bridge model that fits: plain road.
    NoParts,
    /// Water passes under the bridge, but it is no culvert (see [`BridgeKind::Culvert`]): why not. The bridge keeps
    /// its table.
    NoCulvert {
        /// What ruled the culvert out.
        why: String,
    },
    /// A railway crosses the road at one height beyond an end of the bridge, closer than [`BRIDGE_CLEAR_OF_TRACK_M`] (R62):
    /// the bridge gave this much of its line at its start and at its end back to the road, in metres, and grows no closer.
    ClearOfLevelCrossing {
        /// How much of its line the bridge gave back at its start and at its end, in metres.
        by: (f64, f64),
    },
}

impl fmt::Display for Fallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fallback::ModelTooDeep { model, missing_m } => write!(
                f,
                "{} hangs {missing_m:.1} m into the ground under it",
                model.rsplit(['\\', '/']).next().unwrap_or(model)
            ),
            Fallback::ModelEndsHigh { model, above_m } => write!(
                f,
                "an end of {} would stand {above_m:.1} m over the ground",
                model.rsplit(['\\', '/']).next().unwrap_or(model)
            ),
            Fallback::ModelNoRoom { model } => write!(
                f,
                "{} has no room along the straight road",
                model_name(model)
            ),
            Fallback::ModelStrays { model, m } => {
                write!(f, "{} would leave the road by {m:.1} m", model_name(model))
            }
            Fallback::NoModelFits => write!(f, "no bridge model fits the whole bridge"),
            Fallback::PanelsOverCrossing => {
                write!(f, "no model fits over what passes underneath")
            }
            Fallback::CurveChain => write!(
                f,
                "no single model follows the turn of the line, so the models are chained along its curve"
            ),
            Fallback::GridLengthened { by } => write!(
                f,
                "the panel grid was lengthened by {:.1} m at the start and {:.1} m at the end for the road below",
                by.0, by.1
            ),
            Fallback::ModelBlocksRoad { model } => write!(
                f,
                "{} would stand on the road below the bridge",
                model_name(model)
            ),
            Fallback::ModelOverRoad { model, road, above } => {
                let name = model_name(model);
                if above.is_finite() {
                    write!(
                        f,
                        "{name} would lie under the ground of the road {road} beside it, {above:.1} m above its deck"
                    )
                } else {
                    write!(
                        f,
                        "{name} would lie under the ground of the road {road} beside it, at a height that is not a number"
                    )
                }
            }
            Fallback::NoParts => write!(
                f,
                "the install has no concrete panels and no bridge model that fits"
            ),
            Fallback::NoCulvert { why } => write!(f, "no culvert: {why}"),
            Fallback::ClearOfLevelCrossing { by } => write!(
                f,
                "shortened by {:.1} m at the start and {:.1} m at the end to end clear of a level crossing",
                by.0, by.1
            ),
        }
    }
}

/// Why the room beyond one end of a bridge ends where it does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RoomEnd {
    /// The end is at a crossing of three or more stretches.
    Junction,
    /// The end is at a node where only bridges meet: the bridge reaches the node itself.
    BridgeNode,
    /// The stretch beyond the end is another bridge.
    Bridge,
    /// The end is a dead end.
    DeadEnd,
    /// The stretch beyond ends (it keeps [`GROW_KEEP_M`]): how far a model may really grow into it is then up to the
    /// [`GROW_SIDEWAYS_M`] of the road under it, not to this room.
    ShortNeighbour,
    /// The stretch beyond is a tunnel.
    Tunnel,
}

impl fmt::Display for RoomEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RoomEnd::Junction => write!(f, "junction"),
            RoomEnd::BridgeNode => write!(f, "node of bridges"),
            RoomEnd::Bridge => write!(f, "another bridge"),
            RoomEnd::DeadEnd => write!(f, "dead end"),
            RoomEnd::ShortNeighbour => write!(f, "the road beyond ends"),
            RoomEnd::Tunnel => write!(f, "tunnel"),
        }
    }
}

/// What [`choose`] decided for a bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    /// What the bridge is built from.
    pub kind: BridgeKind,
    /// The length of the part (a model chain, or the bridge's own length for a panel row); 0 for a fill and for an
    /// embankment.
    pub length: f64,
    /// How far the part reaches past the bridge's start and past its end along the road: 0 for a panel row and for
    /// an embankment, negative where a model over what passes underneath does not reach the bridge's start or end
    /// (the road there is an embankment).
    pub grown: (f64, f64),
    /// Why it is not the part the table gives first, in the order the steps were taken; empty if it is.
    pub fallback: Vec<Fallback>,
    /// The radius of the tightest curve of the road's family, for the lead on the bridge's axis: the chord over
    /// twice the sine of half the turn of its tightest arc piece, [`LEAD_RADIUS_M`] without one.
    pub lead_radius: f64,
    /// How far the part was slid along the bridge's line from where the table puts it so that the roads below
    /// pass through its opening, in metres (positive towards the bridge's end); 0 if it was not.
    pub slid: f64,
    /// What the part got for each road below the bridge (see [`BridgeSite::below`]).
    pub below: Vec<BelowFit>,
    /// Whether the road around the part is an embankment, held to the [`BridgeLine`]: true for an embankment and
    /// for a part over what passes underneath (whose road before and after it is an embankment), false for a model
    /// across the whole bridge and for a panel row.
    pub on_embankment: bool,
}

impl Choice {
    fn fill(fallback: Vec<Fallback>) -> Choice {
        Choice {
            kind: BridgeKind::Fill,
            length: 0.0,
            grown: (0.0, 0.0),
            fallback,
            lead_radius: LEAD_RADIUS_M,
            slid: 0.0,
            below: Vec::new(),
            on_embankment: false,
        }
    }
}

/// A road beside a bridge, other than the bridge's own road and the roads it grows into: a model's deck must not be
/// laid over it, nor under its ground where that ground stands above the deck (see [`DECK_CLEAR_M`],
/// [`DECK_ABOVE_M`], [`BridgeSite::others`] and [`choose`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NearRoad {
    /// The stretch's id, for the report (see [`Fallback::ModelOverRoad`]).
    pub id: String,
    /// Its line, in map metres.
    pub points: Vec<(f64, f64)>,
    /// The original ground at each of [`NearRoad::points`], in map metres, one per point in the same order: the height
    /// its ground stands at (roads follow the ground before the height solve). A height that is not a number is a
    /// conflict (see [`DECK_ABOVE_M`]).
    pub heights: Vec<f64>,
    /// Its surface, for the width of its road pieces.
    pub family: Family,
}

/// A water line that crosses under a bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterUnder {
    /// What kind of water it is.
    pub kind: WaterKind,
    /// Its width in metres, by its width tag or the default of its kind.
    pub width: f64,
    /// Where it crosses the bridge's line, in metres from the bridge's start along it.
    pub station: f64,
    /// Where it crosses, in map metres.
    pub at: (f64, f64),
    /// The unit heading of the water line there, in map metres.
    pub heading: (f64, f64),
    /// Whether it is the upper course of a river, which keeps its bridge ([`crate::water::upper`]).
    pub upper_course: bool,
}

/// An OpenStreetMap bridge as [`choose`] sees it.
pub struct BridgeSite<'a> {
    /// Whether Náves adds it over water (all of the stretch was cut for it), where OpenStreetMap has no bridge.
    pub added: bool,
    /// Its length along its line, before any growth.
    pub length: f64,
    /// The road's surface.
    pub family: Family,
    /// The room along the road beyond its start and beyond its end: how far a model may grow into it, whatever the
    /// turns of that road (the neighbour's length less [`GROW_KEEP_M`], and less the junction's area where that road
    /// ends at a junction: [`HOLD_M`] plus half its widest piece, see `End::model_room`). How far it really grows is
    /// then up to the road under its deck staying within [`GROW_SIDEWAYS_M`] of the deck.
    pub room: (f64, f64),
    /// Whether one of its ends is a node where only bridges meet.
    pub at_bridge_node: bool,
    /// Its own line, in map metres, in the stretch's stored direction: the line a part is laid along and its
    /// turns are measured on.
    pub points: &'a [(f64, f64)],
    /// Its own line with the room of the road beyond its two ends (see [`BridgeSite::room`]), in map metres and in
    /// the stretch's stored direction: the line a model's deck is measured against (see [`GROW_SIDEWAYS_M`]), which
    /// reaches where a part that grows into the road lies. Empty for a site without a road beyond it; the bridge's
    /// own [`BridgeSite::points`] are measured then.
    pub line: &'a [(f64, f64)],
    /// How far [`BridgeSite::line`] runs before the bridge's own start, in metres: the station of the bridge's start
    /// along it.
    pub line_offset: f64,
    /// The intervals under its line that something passes through, in metres from its start along it (see
    /// [`underneath`]), already joined: the crossing intervals of water and the deep gaps.
    pub crossings: Vec<(f64, f64)>,
    /// The water lines that cross under it, in order along it (see `water_under`): what a culvert needs to know of
    /// them. Empty where the site has no water data.
    pub waters: Vec<WaterUnder>,
    /// Whether a water area (a lake, a riverbank, a pond) lies under its line.
    pub in_water_area: bool,
    /// The original ground at `(along, across)`: metres along its line from its start (negative before it,
    /// beyond its length after it, on the road it would grow into) and metres to the left of the line.
    pub ground: &'a dyn Fn(f64, f64) -> f64,
    /// The roads that cross below it (see [`crate::roadnet::crossings_under`]): the part must lie so that each
    /// passes through its opening (see [`crate::bridgefit`]).
    pub below: Vec<Below>,
    /// The roads beside it, which a model's deck must not lie over: every plain road of the graph that comes within
    /// 40 m of [`BridgeSite::line`] with a point or a segment, except its own stretch, the stretches it grows into at
    /// its two ends and the roads that cross below it (their clearance is [`BridgeSite::below`]'s). A road that meets
    /// the bridge at a junction counts, but where the deck ends on that node, as a deck that does not grow that way
    /// does, it reaches only the deck's end, whose footprint is soft by [`DECK_CLEAR_M`]. A bridge or a tunnel beside
    /// it does not count (see `roads_beside`). Collected when the site is made, after the bridges before it were
    /// fitted, so a later bridge sees the road they left. Each road carries the original ground at its points
    /// ([`NearRoad::heights`]): a road whose ground there stands above the deck's by more than [`DECK_ABOVE_M`] keeps
    /// a model off the bridge, one at or below the deck's level does not, and one whose height there is not a number
    /// does.
    pub others: Vec<NearRoad>,
    /// How far a panel grid over a road below may be lengthened beyond its start and beyond its end, along the
    /// stretch that continues the bridge there (whatever its turns): the neighbour's length less [`GROW_KEEP_M`]
    /// (see `End::reach`); 0 at a junction, another bridge, a tunnel or a dead end. A grid is no model: it may be
    /// lengthened up to a junction, and the junction's own area keeps it out of the road it lies over, not the
    /// junction at the far end of that road.
    pub reach: (f64, f64),
}

impl fmt::Debug for BridgeSite<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BridgeSite")
            .field("length", &self.length)
            .field("family", &self.family)
            .field("room", &self.room)
            .field("at_bridge_node", &self.at_bridge_node)
            .field("points", &self.points)
            .field("line", &self.line)
            .field("line_offset", &self.line_offset)
            .field("crossings", &self.crossings)
            .field("waters", &self.waters)
            .field("in_water_area", &self.in_water_area)
            .field("below", &self.below)
            .field("others", &self.others)
            .field("reach", &self.reach)
            .finish_non_exhaustive()
    }
}

impl BridgeSite<'_> {
    /// The line the sideways limit is measured on, and how far its first point runs before the bridge's start: the
    /// road beyond the bridge's ends ([`BridgeSite::line`]) where the site has one, else the bridge's own line.
    fn road_line(&self) -> (&[(f64, f64)], f64) {
        if self.line.is_empty() {
            (self.points, 0.0)
        } else {
            (self.line, self.line_offset)
        }
    }

    /// How far the road line under a part that lies from `start` (metres along the bridge's line from its start,
    /// negative into the road before it, past its length into the road after it) to `start + part` strays sideways
    /// from the straight chord its deck is laid on (see [`GROW_SIDEWAYS_M`] and [`crate::roadplace`]); `None` where
    /// there is no line to measure.
    fn stray(&self, start: f64, part: f64) -> Option<f64> {
        let (line, offset) = self.road_line();
        chord_stray(line, start + offset, start + part + offset)
    }
}

/// The line in height of an OpenStreetMap bridge that is built on an embankment, or that has the road of the
/// bridge's own stretches around the parts over what passes underneath: that road and the ends of the bridge's
/// decks are held to this line instead of to the ground under them, so that they do not follow a gap down.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeLine {
    /// The OpenStreetMap bridge's own line before any growth, in map metres.
    pub points: Vec<(f64, f64)>,
    /// The original ground at its first and last point.
    pub heights: (f64, f64),
    /// The stretches whose roads and decks are held to it.
    pub stretches: std::collections::BTreeSet<String>,
}

impl BridgeLine {
    /// The line's height where `p` projects onto it, if `p` is within [`BRIDGE_LINE_REACH_M`] of the polyline and
    /// projects inside it (stations `0..=length`, a micrometre of slack): linear in the station between
    /// [`BridgeLine::heights`]. `None` for a point that is not a number, a line shorter than a micrometre, and
    /// for an end height that is not a number (a bridge whose ends have no ground data holds nothing).
    #[must_use]
    pub fn height_at(&self, p: (f64, f64)) -> Option<f64> {
        let length = polyline_length(&self.points);
        let (from, to) = self.heights;
        if !(p.0.is_finite()
            && p.1.is_finite()
            && from.is_finite()
            && to.is_finite()
            && length.is_finite()
            && length >= EPS_M)
        {
            return None;
        }
        let (distance, station) = self.project(p);
        if !(distance <= BRIDGE_LINE_REACH_M + EPS_M
            && (-EPS_M..=length + EPS_M).contains(&station))
        {
            return None;
        }
        Some(from + (to - from) * (station / length).clamp(0.0, 1.0))
    }

    /// The distance of `p` from the polyline and its station along it, in metres from the first point.
    fn project(&self, p: (f64, f64)) -> (f64, f64) {
        let mut best: Option<(f64, f64)> = None;
        let mut at = 0.0;
        for window in self.points.windows(2) {
            let [a, b] = window else {
                continue;
            };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let run = dx.hypot(dy);
            let t = if run > EPS_M {
                (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (run * run)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy);
            if best.is_none_or(|(found, _)| distance < found) {
                best = Some((distance, at + t * run));
            }
            at += run;
        }
        best.unwrap_or((f64::INFINITY, 0.0))
    }
}

/// `value` if it is a number and not negative, else 0.
fn clean(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// The whole number `value`, if it is one from 0 to [`MAX_PARTS`].
fn whole(value: f64) -> Option<usize> {
    if !(value.is_finite() && (0.0..=f64::from(u32::try_from(MAX_PARTS).ok()?)).contains(&value)) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number from 0 to MAX_PARTS, checked above"
    )]
    Some(value.round() as usize)
}

/// `count` as a length factor.
fn times(count: usize) -> f64 {
    u32::try_from(count).map_or(f64::INFINITY, f64::from)
}

/// Where a model chain `part` long lies on a bridge `length` long with `room` beyond each end: how far it
/// reaches past the start and past the end. Evenly at both ends; where one side has less room the other takes
/// the rest. A part shorter than the bridge is centred on it. `None` if it does not fit.
fn place(part: f64, length: f64, room: (f64, f64)) -> Option<(f64, f64)> {
    let missing = part - length;
    if !missing.is_finite() {
        return None;
    }
    if missing <= 0.0 {
        return Some((missing / 2.0, missing / 2.0));
    }
    let before = (missing / 2.0).min(room.0);
    let after = (missing - before).min(room.1);
    let before = (missing - after).min(room.0);
    (before + after + EPS_M >= missing).then_some((before, after))
}

/// A part laid on a bridge: how far it reaches past the bridge's start and past its end, and how far the road under
/// its deck strays sideways from it (see [`BridgeSite::stray`]).
type Laid = ((f64, f64), f64);

/// Where a part `part` long lies on a bridge `length` long within `room` at each end, and how far the road under it
/// then strays from its deck (see [`BridgeSite::stray`]): [`place`]'s placement, and where that one leaves the road,
/// the same part with all of its growth at one end, which is where the road needs it when it bends at the other. The
/// first of the three that stays within [`GROW_SIDEWAYS_M`] and whose deck is clear of the roads beside the bridge
/// (`clear`, see [`deck_clear`]) is taken; where none does, the first that is clear; where none is, the one that
/// strays least. `None` where the part does not fit the room at all.
fn lay_along(
    site: &BridgeSite,
    part: f64,
    length: f64,
    room: (f64, f64),
    clear: &dyn Fn(f64, f64) -> bool,
) -> Option<Laid> {
    let (before, after) = place(part, length, room)?;
    let missing = part - length;
    let at_start = missing.min(clean(room.0)).max(0.0);
    let at_end = missing.min(clean(room.1)).max(0.0);
    let (mut clear_best, mut best): (Option<Laid>, Option<Laid>) = (None, None);
    for grown in [
        (before, after),
        (at_start, missing - at_start),
        (missing - at_end, at_end),
    ] {
        let stray = site.stray(-grown.0, part).unwrap_or(f64::INFINITY);
        if clear(-grown.0, part) {
            if stray <= GROW_SIDEWAYS_M + EPS_M {
                return Some((grown, stray));
            }
            if clear_best.is_none_or(|(_, least)| stray < least) {
                clear_best = Some((grown, stray));
            }
        } else if best.is_none_or(|(_, least)| stray < least) {
            best = Some((grown, stray));
        }
    }
    clear_best.or(best)
}

/// The total turn of the first `d` metres of the road beyond an end of a bridge, from its `turns` (metres from the
/// end and the turn up to there, see [`BridgeFit::turn_deg`]), in degrees; 0 for no growth.
fn turn_over(turns: &[(f64, f64)], d: f64) -> f64 {
    let mut turn = 0.0;
    let mut from = 0.0;
    for &(to, total) in turns {
        if from >= d - EPS_M {
            break;
        }
        turn = total;
        from = to;
    }
    turn
}

/// `from`, `to` and the points every [`GROUND_STEP_M`] between them (at most [`MAX_POST_SAMPLES`]).
pub(crate) fn samples(from: f64, to: f64) -> Vec<f64> {
    let mut out = vec![from, to];
    let mut at = from + GROUND_STEP_M;
    while at < to && out.len() < MAX_POST_SAMPLES {
        out.push(at);
        at += GROUND_STEP_M;
    }
    out
}

/// The deck level at `along` on the line between `deck`, the height at a part's two ends, the part running from
/// `start` to `end` along the road: what the posts of a model are measured against and what a road beside the deck
/// must not stand above (see [`DECK_ABOVE_M`]).
fn deck_level(deck: (f64, f64), start: f64, end: f64, along: f64) -> f64 {
    let (g0, g1) = deck;
    if end - start > EPS_M {
        g0 + (g1 - g0) * (along - start) / (end - start)
    } else {
        g0
    }
}

/// Whether the posts of `count` copies of `model`, laid from `-grown.0` along the bridge, all reach the
/// original ground: under every standing rectangle of the model ([`crate::catalog::PartShape::stands`]), at
/// its corners and every [`GROUND_STEP_M`] along and across it, the ground is within the model's reach below
/// the deck level and at most [`POST_ABOVE_DECK_M`] above it. The deck level is the line between `deck`, the
/// height at the part's two ends: the ground there for a model across the whole bridge, the [`BridgeLine`] for
/// one over what passes underneath. Ground that is not a number reaches nothing.
fn posts_reach(
    model: &BridgeModel,
    count: usize,
    site: &BridgeSite,
    grown: (f64, f64),
    deck: (f64, f64),
) -> bool {
    let start = -grown.0;
    let end = site.length + grown.1;
    let ground = site.ground;
    let level = |along: f64| deck_level(deck, start, end, along);
    let shape = model.shape();
    let reach = shape.reach_down;
    (0..count).all(|k| {
        let offset = start + times(k) * model.length;
        shape.stands().all(|(a0, a1, c0, c1)| {
            samples(offset + a0, offset + a1).into_iter().all(|along| {
                samples(c0, c1).into_iter().all(|across| {
                    let below = level(along) - ground(along, across);
                    below.is_finite() && below <= reach + EPS_M && -below <= POST_ABOVE_DECK_M
                })
            })
        })
    })
}

/// The original ground at the start and at the end of a part that `grown` reaches past a bridge `length` long:
/// what the posts of a model across the whole bridge are measured against.
fn ground_deck(site: &BridgeSite, length: f64, grown: (f64, f64)) -> (f64, f64) {
    let ground = site.ground;
    (ground(-grown.0, 0.0), ground(length + grown.1, 0.0))
}

/// The height of the straight [`BridgeLine`] between the original ground at the bridge's two ends, at `along`:
/// the deck line of an embankment and of a model over what passes underneath. Not a number where either end has
/// no ground data.
fn bridge_height(site: &BridgeSite, along: f64) -> f64 {
    let ground = site.ground;
    let (h0, h1) = (ground(0.0, 0.0), ground(site.length, 0.0));
    if !(h0.is_finite() && h1.is_finite() && site.length.is_finite() && site.length > EPS_M) {
        return f64::NAN;
    }
    h0 + (h1 - h0) * (along / site.length).clamp(0.0, 1.0)
}

/// The runs of a bridge's line under which the ground is a deep gap: [`LEVEL_MAX_M`] or more below the straight line
/// between the original ground at the bridge's two ends, each run widened by half a [`GROUND_STEP_M`] and clamped to
/// `[0, length]`, in metres from the bridge's start along it.
///
/// Empty where either end of the bridge has no ground data: there is no line to measure against, and a bridge is
/// then treated as having nothing underneath but what roads and water say.
#[must_use]
pub fn deep_gaps(site: &BridgeSite) -> Vec<(f64, f64)> {
    let length = site.length;
    if !(length.is_finite() && length > EPS_M) {
        return Vec::new();
    }
    let line_start = bridge_height(site, 0.0);
    if !line_start.is_finite() {
        return Vec::new();
    }
    let ground = site.ground;
    // at most MAX_POST_SAMPLES samples, a metre apart where the bridge is short enough
    let step = (length / times(MAX_POST_SAMPLES)).max(GROUND_STEP_M);
    let mut gaps: Vec<(f64, f64)> = Vec::new();
    let mut at = 0.0;
    while at <= length + EPS_M {
        if bridge_height(site, at) - ground(at, 0.0) > LEVEL_MAX_M {
            let from = (at - GROUND_STEP_M / 2.0).max(0.0);
            let to = (at + GROUND_STEP_M / 2.0).min(length);
            match gaps.last_mut() {
                Some(last) if from <= last.1 + EPS_M => last.1 = last.1.max(to),
                _ => gaps.push((from, to)),
            }
        }
        at += step;
    }
    gaps
}

/// The interval under a bridge's line that something passes through: the joined runs of the roads below it
/// ([`BridgeSite::below`], a margin either side of where each crosses; the part's opening is checked against the
/// road itself), of water and of deep gaps ([`BridgeSite::crossings`], [`deep_gaps`]), clamped to
/// `[0, length]`. `None` where nothing is underneath: nothing but the ground, which an embankment may fill up to.
#[must_use]
pub fn underneath(site: &BridgeSite) -> Option<(f64, f64)> {
    let length = site.length;
    if !(length.is_finite() && length > EPS_M) {
        return None;
    }
    let mut runs: Vec<(f64, f64)> = site
        .below
        .iter()
        .map(|b| (b.station - WATER_MARGIN_M, b.station + WATER_MARGIN_M))
        .chain(site.crossings.iter().copied())
        .chain(deep_gaps(site))
        .map(|(a, b)| (a.clamp(0.0, length), b.clamp(0.0, length)))
        .filter(|(a, b)| b - a > EPS_M && a.is_finite() && b.is_finite())
        .collect();
    if runs.is_empty() {
        return None;
    }
    runs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut joined: Vec<(f64, f64)> = Vec::new();
    for (a, b) in runs {
        match joined.last_mut() {
            Some(last) if a <= last.1 + EPS_M => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    // several crossings under one bridge are one interval, from the first start to the last end
    let start = joined.first()?.0;
    let end = joined.last()?.1;
    Some((start, end))
}

/// The first station along `points` after `from` whose straight distance from the point at `from` is `chord`, found
/// where the segment that crosses that distance is cut: `None` where the line ends first.
fn next_station(points: &[(f64, f64)], from: f64, chord: f64) -> Option<f64> {
    let start = point_at(points, from)?;
    let mut at = 0.0;
    for w in points.windows(2) {
        let &[a, b] = w else { continue };
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        let (s0, s1) = (at, at + seg);
        at = s1;
        if !(seg.is_finite() && seg > EPS_M) || s1 <= from + EPS_M {
            continue;
        }
        // the part of the segment from `from` on, and where the distance from `start` grows to `chord` in it
        let t0 = ((from - s0) / seg).clamp(0.0, 1.0);
        let (px, py) = (a.0 + t0 * (b.0 - a.0), a.1 + t0 * (b.1 - a.1));
        let (ux, uy) = (b.0 - px, b.1 - py);
        let (vx, vy) = (px - start.0, py - start.1);
        let (qa, qb, qc) = (
            ux * ux + uy * uy,
            2.0 * (vx * ux + vy * uy),
            vx * vx + vy * vy - chord * chord,
        );
        if !(qa.is_finite() && qa > EPS_M) {
            continue;
        }
        let disc = qb * qb - 4.0 * qa * qc;
        if !(disc.is_finite() && disc >= 0.0) {
            continue;
        }
        let t = (-qb + disc.sqrt()) / (2.0 * qa);
        if (0.0..=1.0).contains(&t) {
            return Some(s0 + (t0 + t * (1.0 - t0)) * seg);
        }
    }
    None
}

/// How far the line `points` strays sideways from the straight chord between its points at the stations `from` and
/// `to`: the most any point of the line between them lies to the side of that chord, sampled every [`GROUND_STEP_M`]
/// and at both ends. `None` where there is no line to measure, where a station is not a number and where the chord
/// has no direction (nothing strays from such a chord).
fn chord_stray(points: &[(f64, f64)], from: f64, to: f64) -> Option<f64> {
    if !(from.is_finite() && to.is_finite()) {
        return None;
    }
    let (a, b) = (point_at(points, from)?, point_at(points, to)?);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let run = dx.hypot(dy);
    if !(run.is_finite() && run > EPS_M) {
        return None;
    }
    let mut most: f64 = 0.0;
    let mut at = from;
    loop {
        let p = point_at(points, at)?;
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (run * run)).clamp(0.0, 1.0);
        let stray = (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy);
        if !stray.is_finite() {
            return None;
        }
        most = most.max(stray);
        if at >= to - EPS_M {
            return Some(most);
        }
        at = if at + GROUND_STEP_M > to {
            to
        } else {
            at + GROUND_STEP_M
        };
    }
}

/// Whether the line `points` stays within [`crate::dips::BRIDGE_STRAIGHT_M`] of the chord between the stations
/// `from` and `to`: a deck on the chord must not stand over the line's own.
fn follows_chord(points: &[(f64, f64)], from: f64, to: f64) -> bool {
    chord_stray(points, from, to)
        .is_some_and(|stray| stray <= crate::dips::BRIDGE_STRAIGHT_M + EPS_M)
}

/// Stations along `points` (arclength, from `from_m`) where `count` straight chords of length `chord` start and end:
/// each next station is the first point further along whose straight distance from the last is `chord`, found on the
/// segment that crosses that distance. A [`BridgeKind::Curve`] is laid on them, one model per chord.
///
/// `None` where the line ends first, where a joint between two chords turns by more than
/// [`CHAIN_JOINT_MAX_DEG`], where a point of the line between a chord's ends lies more than
/// [`crate::dips::BRIDGE_STRAIGHT_M`] from it, and for input that is not a number. Returns `count + 1` stations.
#[must_use]
pub fn chord_stations(
    points: &[(f64, f64)],
    from_m: f64,
    chord: f64,
    count: usize,
) -> Option<Vec<f64>> {
    let total = polyline_length(points);
    if !(total.is_finite()
        && total > EPS_M
        && from_m.is_finite()
        && chord.is_finite()
        && chord > EPS_M
        && (1..=MAX_PARTS).contains(&count)
        && (-EPS_M..=total + EPS_M).contains(&from_m))
    {
        return None;
    }
    let mut stations = Vec::with_capacity(count + 1);
    stations.push(from_m.clamp(0.0, total));
    let mut headings: Vec<f64> = Vec::with_capacity(count);
    for _ in 0..count {
        let from = *stations.last()?;
        let to = next_station(points, from, chord)?;
        if !follows_chord(points, from, to) {
            return None;
        }
        headings.push(heading(point_at(points, from)?, point_at(points, to)?)?);
        if let [.., before, this] = headings.as_slice()
            && turn_deg(*before, *this) > CHAIN_JOINT_MAX_DEG + 1e-9
        {
            return None;
        }
        stations.push(to);
    }
    Some(stations)
}

/// The model of `models` (shortest first) a part `length` long gets, and how many end to end, leaving out the paths
/// in `excluded`: the shortest that is at least as long as the part; for a part longer than all of them, a chain of
/// the longest. A model of [`UNCHAINED_MODELS`] is offered only where it covers the whole part.
fn pick<'a>(
    models: &[&'a BridgeModel],
    length: f64,
    excluded: &[String],
) -> Option<(&'a BridgeModel, usize)> {
    let applicable: Vec<&BridgeModel> = models
        .iter()
        .copied()
        .filter(|m| !excluded.contains(&m.model))
        .collect();
    if let Some(covering) = applicable.iter().find(|m| m.length + EPS_M >= length) {
        return Some((covering, 1));
    }
    let longest = applicable.last()?;
    if UNCHAINED_MODELS.contains(&model_name(&longest.model).as_str()) {
        return None;
    }
    let count = whole((length / longest.length - EPS_M).ceil())?.max(1);
    Some((longest, count))
}

/// The width of the road piece of `family`; 0 where it is not known.
fn piece_width(catalog: &PieceCatalog, family: Family) -> f64 {
    // a rail below a bridge needs the room of its bed, whatever the set
    if family.line_kind() == crate::catalog::LineKind::Rail {
        return crate::rail::RAIL_BED_SINGLE_M;
    }
    clean(catalog.pieces(family).first().map_or(0.0, |p| p.width))
}

/// The distance of `p` from `a` along the unit heading `u` and to its left, in metres.
fn along_across(p: (f64, f64), a: (f64, f64), u: (f64, f64)) -> (f64, f64) {
    let (px, py) = (p.0 - a.0, p.1 - a.1);
    (px * u.0 + py * u.1, py * u.0 - px * u.1)
}

/// The parameters `λ` in `0..=1` where the segment whose value is `from` at `λ = 0` and `from + step` at `λ = 1`
/// lies in `lo..=hi`, narrowed to the range `seen`; `None` where it lies outside all along.
fn clip_to_range(
    from: f64,
    step: f64,
    (lo, hi): (f64, f64),
    seen: (f64, f64),
) -> Option<(f64, f64)> {
    let (mut first, mut last) = seen;
    if !(from.is_finite() && step.is_finite() && lo.is_finite() && hi.is_finite()) {
        return None;
    }
    if step.abs() <= EPS_M {
        return (from >= lo - EPS_M && from <= hi + EPS_M).then_some((first, last));
    }
    let (a, b) = ((lo - from) / step, (hi - from) / step);
    let (enter, leave) = if step > 0.0 { (a, b) } else { (b, a) };
    first = first.max(enter);
    last = last.min(leave);
    (last >= first).then_some((first, last))
}

/// Where the segment from `p0` to `p1` (metres along the deck from its start and to its left) enters the deck's
/// footprint: along the deck, `part` metres long, and `-half..half` across it, at the parameter `0..=1` along the
/// segment where it comes into the footprint.
///
/// The footprint's ends are soft by [`DECK_CLEAR_M`]: the road network is at a deck's end (the node it stands on and
/// the roads that leave it), so a road that only reaches that far into the deck is not under it. A segment that only
/// runs along one of the footprint's sides does not enter it either. `None` where the segment does not enter it.
fn enters_deck(p0: (f64, f64), p1: (f64, f64), part: f64, half: f64) -> Option<f64> {
    let (l0, l1) = clip_to_range(
        p0.0,
        p1.0 - p0.0,
        (DECK_CLEAR_M, part - DECK_CLEAR_M),
        (0.0, 1.0),
    )
    .and_then(|seen| clip_to_range(p0.1, p1.1 - p0.1, (-half, half), seen))?;
    let at = |from: f64, to: f64, l: f64| from + l * (to - from);
    let (s0, s1) = (at(p0.1, p1.1, l0), at(p0.1, p1.1, l1));
    // along one of the footprint's sides
    if (s0 - s1).abs() <= EPS_M && s0.abs() >= half - EPS_M {
        return None;
    }
    Some(l0)
}

/// Whether a road whose ground stands `above` the deck where it enters the deck's footprint keeps a model off it:
/// more than [`DECK_ABOVE_M`], and also where that height is not a number (ground that is not a number is a conflict
/// everywhere here).
fn barred(above: f64) -> bool {
    !(above.is_finite() && above <= DECK_ABOVE_M + EPS_M)
}

/// The road of [`BridgeSite::others`] a model's deck would lie over, or under, if it were laid from `start` (metres
/// along the bridge's line from its start, negative into the road before it) `part` metres long, if any, and how far
/// that road's ground stands above the deck where it enters it.
///
/// The deck is the rectangle half the model's width wide along the chord of the road line between the part's two ends
/// (see [`BridgeSite::stray`], which measures the same chord). A road is over it where its line enters the deck's
/// footprint grown by half a piece of that road and [`DECK_CLEAR_M`]: its ground is held there, and a deck over it
/// stands in that ground. The footprint's ends are soft by [`DECK_CLEAR_M`] (see [`enters_deck`]).
///
/// Where that road enters the footprint, its ground is the height at its own points ([`NearRoad::heights`], the
/// original ground the road follows) interpolated along the segment that comes in, and the deck's is `deck`, the
/// height at the part's two ends (the line the posts of a model are measured against, see [`deck_level`]),
/// interpolated at the station where the road enters. The road keeps a model off the bridge only where its ground
/// there stands higher than the deck's by more than [`DECK_ABOVE_M`], and where that height is not a number: a road at
/// or below the deck's level runs under the deck's earthwork, and one above it stands in the deck's. `None` where
/// nothing is over it (`site.others` empty, no chord to measure) and where no road that enters it stands above it.
fn deck_clear<'s>(
    catalog: &PieceCatalog,
    site: &'s BridgeSite<'_>,
    model: &BridgeModel,
    start: f64,
    part: f64,
    deck: (f64, f64),
) -> Option<(f64, &'s NearRoad)> {
    if site.others.is_empty() || !(part.is_finite() && part > EPS_M) {
        return None;
    }
    let (line, offset) = site.road_line();
    let a = point_at(line, start + offset)?;
    let b = point_at(line, start + part + offset)?;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let run = dx.hypot(dy);
    if !(run.is_finite() && run > EPS_M) {
        return None;
    }
    let u = (dx / run, dy / run);
    let deck_half = clean(model.width) / 2.0;
    for other in &site.others {
        let half = deck_half + piece_width(catalog, other.family) / 2.0 + DECK_CLEAR_M;
        // the ground of the other road at its point `k`, and how far that stands above the deck where the
        // segment whose ends lie `along0` and `along1` metres along the deck comes into the footprint at `entry`
        // along it
        let height = |k: usize| other.heights.get(k).copied().unwrap_or(f64::NAN);
        let above_at = |along0: f64, along1: f64, k0: usize, k1: usize, entry: f64| {
            let (h0, h1) = (height(k0), height(k1));
            h0 + entry * (h1 - h0) - deck_level(deck, 0.0, part, along0 + entry * (along1 - along0))
        };
        // a road of one point is a segment onto itself; any other has a segment per pair of neighbours
        let above = match other.points.as_slice() {
            [] => None,
            [only] => {
                let at = along_across(*only, a, u);
                enters_deck(at, at, part, half).map(|entry| above_at(at.0, at.0, 0, 0, entry))
            }
            points => points.windows(2).enumerate().find_map(|(k, w)| {
                let &[from, to] = w else { return None };
                let (from_at, to_at) = (along_across(from, a, u), along_across(to, a, u));
                let entry = enters_deck(from_at, to_at, part, half)?;
                let above = above_at(from_at.0, to_at.0, k, k + 1, entry);
                // a road at or below the deck's own level there is no obstacle: its next segment may still be
                barred(above).then_some(above)
            }),
        };
        // a road of one point has no next segment to look at
        if let Some(above) = above
            && barred(above)
        {
            return Some((above, other));
        }
    }
    None
}

/// The panel the grids are laid from: the first by model path of those with a usable size.
#[must_use]
pub fn panel_slab(catalog: &PieceCatalog) -> Option<&Slab> {
    catalog
        .panels()
        .iter()
        .filter(|s| clean(s.along) > 0.0 && clean(s.across) > 0.0)
        .min_by(|a, b| a.model.cmp(&b.model))
}

/// How many panels abreast a grid of panels `slab` gets on a road `road_width` wide: the fewest panels whose
/// width is at least the road's, so that the grid is never narrower than the road; at least one and at most
/// [`MAX_PARTS`]. A road width that is not a number counts as 0.
fn abreast(road_width: f64, slab: &Slab) -> usize {
    let needed = (clean(road_width) / clean(slab.across) - 1e-9).ceil();
    if !(needed.is_finite() && needed > 0.0) {
        return 1;
    }
    whole(needed.min(times(MAX_PARTS))).unwrap_or(MAX_PARTS)
}

/// The grid of panels `slab` over a bridge `length` long on a road `road_width` wide: how many along it, how
/// many side by side, and their one scale, which is always 1: a bridge is never scaled.
///
/// The panels along are as many as their own length needs to reach the bridge's end, `ceil(length /
/// slab.along)`, so that the grid covers the bridge and reaches past its ends by less than one panel; the
/// panels abreast are the fewest whose width is at least the road's (see `abreast`), so that the grid is never
/// narrower than the road. At most [`MAX_PARTS`] along and abreast; never a panic. A length that is not finite,
/// not positive or absurd gives one panel along (the callers filter such a bridge first, [`choose`] never asks
/// for one).
#[must_use]
pub fn panel_grid(length: f64, road_width: f64, slab: &Slab) -> (usize, usize, f64) {
    let steps = (length / clean(slab.along) - 1e-9).ceil();
    let count = if steps.is_finite() && steps > 0.0 {
        whole(steps.min(times(MAX_PARTS))).unwrap_or(MAX_PARTS)
    } else {
        1
    };
    (count, abreast(road_width, slab), 1.0)
}

/// The radius of the tightest curve of `family`'s pieces ([`LEAD_RADIUS_M`] without an arc).
fn lead_radius(catalog: &PieceCatalog, family: Family) -> f64 {
    catalog
        .tightest_arc(family)
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(LEAD_RADIUS_M)
}

/// A panel row over `site`, with `fallback` so far: it covers the bridge (see [`panel_grid`]) and
/// needs no room; without panels in the catalog a fill.
fn panel_row(catalog: &PieceCatalog, site: &BridgeSite, mut fallback: Vec<Fallback>) -> Choice {
    let Some(slab) = panel_slab(catalog) else {
        fallback.push(Fallback::NoParts);
        return Choice::fill(fallback);
    };
    let (count, abreast, scale) = panel_grid(site.length, piece_width(catalog, site.family), slab);
    Choice {
        kind: BridgeKind::Panels {
            count,
            abreast,
            scale,
        },
        length: site.length,
        grown: (0.0, 0.0),
        fallback,
        lead_radius: lead_radius(catalog, site.family),
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
    }
}

/// Plain road on an embankment over `site`, with `fallback` so far: held to the [`BridgeLine`] instead of the
/// ground, with the ground filled up to it.
fn embankment(catalog: &PieceCatalog, site: &BridgeSite, fallback: Vec<Fallback>) -> Choice {
    Choice {
        kind: BridgeKind::Embankment,
        length: 0.0,
        grown: (0.0, 0.0),
        fallback,
        lead_radius: lead_radius(catalog, site.family),
        slid: 0.0,
        below: Vec::new(),
        on_embankment: true,
    }
}

/// What the bridge `site` is built from, and where it lies: the design's table, rule by rule.
///
/// - A length that is not a number or not positive, or at most [`FILL_MAX_M`] unless the bridge touches a
///   node where only bridges meet: [`BridgeKind::Fill`].
/// - Where nothing is underneath ([`underneath`]: no water, no gap of [`LEVEL_MAX_M`] and no road below):
///   [`BridgeKind::Embankment`], plain road held to the [`BridgeLine`] that the dips stage fills the ground up to.
///   No model is tried, so a bridge over bare ground has no part of its own.
/// - One model of [`bridge_for`] across the whole bridge, grown into the road at both ends: the shortest model at
///   least as long as the bridge, else a chain of the family's longest (a model of [`UNCHAINED_MODELS`] only where
///   it covers the whole bridge). It must fit the room along the road beyond its ends ([`BridgeSite::room`]), the
///   road under its whole length, the bridge's own and the grown parts, must stay within [`GROW_SIDEWAYS_M`] of the
///   straight deck it is laid on, must keep its deck clear of the roads beside the bridge and of the ground they
///   hold where they enter it ([`BridgeSite::others`], [`DECK_CLEAR_M`], [`DECK_ABOVE_M`],
///   [`Fallback::ModelOverRoad`]), and a model on posts only where every post reaches the original
///   ground (within the model's reach below the deck level, the line between the ground at the part's two ends, and
///   at most [`POST_ABOVE_DECK_M`] above it). A model that fails is left out, its reason goes to
///   [`Choice::fallback`], and the next model is tried; a bridge is never scaled to fit.
/// - Where only small streams pass underneath (streams, ditches and drains of at most [`CULVERT_WATER_MAX_M`]; no
///   water area, river or canal, no road below, no deep gap but at a stream's own crossing), the bridge's line stands
///   less than [`CULVERT_MAX_M`] above the original ground at each stream (however low: the pipe is scaled down to
///   the room, never below the stream's width, and stuck into the ground), and the catalog has a pipe:
///   [`BridgeKind::Culvert`], before any model is tried.
/// - Where no model fits and something is underneath: one model (or a chain) over that interval, centred on it and
///   reaching into the road beyond the bridge as far as the room allows (its posts measured against the bridge
///   line), with [`Choice::on_embankment`] set: the road around it is an embankment.
/// - Where no single model follows the turn of the line over that interval and no road lies below it: a chain of
///   straight models along the curve ([`BridgeKind::Curve`], [`chord_stations`]), each of its chords clear of the
///   roads beside the bridge, the road around it an embankment too.
/// - Otherwise a panel row of the bridge's own length (see [`panel_grid`]), which says
///   [`Fallback::PanelsOverCrossing`] where something passes underneath. Without panels: a fill
///   ([`Fallback::NoParts`]).
///
/// Where roads cross below the bridge ([`BridgeSite::below`]) the part must also let each pass through its
/// opening (see [`crate::bridgefit`]), in this order: the part the table gives, slid along the bridge's line
/// within its room (and the sideways limit of its deck, and its posts); the panel row of the bridge's own length
/// ([`Fallback::ModelBlocksRoad`]); else the placement that leaves the least of the roads' intervals under a
/// solid part or outside the deck, which [`Choice::below`] reports. Standing geometry (the cross walls of
/// `bridge_concrete3`) never passes a road. A panel grid not over a road is never lengthened; over a road it is
/// lengthened into the road beside the bridge until the road passes (by exactly what each end lacks, at most
/// [`GRID_GROW_MAX_M`]). A bridge of at most [`FILL_MAX_M`] over a road is such a grid, not plain road; without
/// panels it is plain road with [`Fallback::NoParts`].
#[must_use]
pub fn choose(catalog: &PieceCatalog, site: &BridgeSite) -> Choice {
    let choice = choose_part(catalog, site);
    if site.below.is_empty() {
        return choice;
    }
    if matches!(choice.kind, BridgeKind::Fill) {
        // a bridge of at most FILL_MAX_M over a road is never plain road (a fill for lack of parts stays one, with its reason)
        if choice.fallback.is_empty() && site.length.is_finite() && site.length > EPS_M {
            let grid = panel_row(catalog, site, Vec::new());
            if matches!(grid.kind, BridgeKind::Panels { .. }) {
                return lengthened_grid(catalog, site, grid);
            }
            // no panels in the install: the fill would be a wall across the road below, reported as plain road
            return Choice::fill(vec![Fallback::NoParts]);
        }
        return choice;
    }
    over_roads(catalog, site, choice)
}

/// The table of [`choose`] without the roads below the bridge.
fn choose_part(catalog: &PieceCatalog, site: &BridgeSite) -> Choice {
    let length = site.length;
    // the upper course of a river keeps its bridge, however short
    let kept = site.at_bridge_node || site.waters.iter().any(|water| water.upper_course);
    if length.is_nan() || length <= EPS_M || (length <= FILL_MAX_M && !kept) {
        return Choice::fill(Vec::new());
    }
    if !length.is_finite() {
        return Choice::fill(Vec::new());
    }
    let room = (clean(site.room.0), clean(site.room.1));
    let mut models = bridge_for(catalog, site.family);
    if let Some(room) = room_for_deck(site) {
        models.retain(|model| model.deck_thickness <= room);
    }
    let mut fallback: Vec<Fallback> = Vec::new();
    // nothing is underneath: no water, no gap of LEVEL_MAX_M and no road below. The bridge is plain road held to its
    // line, and no model is tried (a model over bare ground is a bridge that nothing says is one)
    let Some(interval) = underneath(site) else {
        return embankment(catalog, site, fallback);
    };
    match culvert(catalog, site, &fallback) {
        Ok(choice) => return choice,
        // only a bridge with water under it could have been a culvert: the reason is worth reporting there, also
        // where a whole model then fits (which reports nothing else)
        Err(why) if !site.waters.is_empty() => fallback.push(Fallback::NoCulvert { why }),
        Err(_) => {}
    }
    if let Some(mut choice) = whole_bridge(catalog, site, &models, room, &mut fallback) {
        choice.fallback.extend(
            fallback
                .iter()
                .filter(|f| matches!(f, Fallback::NoCulvert { .. }))
                .cloned(),
        );
        return choice;
    }
    fallback.push(Fallback::NoModelFits);
    if let Some(choice) = over_crossing(catalog, site, &models, room, interval, &mut fallback) {
        return choice;
    }
    // a chain along the curve is only for water and deep gaps: the openings under it are measured along one line
    if site.below.is_empty()
        && let Some(choice) = curve_chain(catalog, site, &models, interval, &mut fallback)
    {
        return choice;
    }
    let mut choice = panel_row(catalog, site, fallback);
    if matches!(choice.kind, BridgeKind::Panels { .. }) {
        choice.fallback.push(Fallback::PanelsOverCrossing);
    }
    choice
}

/// How thick the deck of a bridge at `site` over the upper course of a river may be, in metres: the water comes down for it
/// ([`crate::water::upper`]), but no further than for a road beside it ([`REACH_LOWER_MAX_M`]). `None` where there is none.
fn room_for_deck(site: &BridgeSite) -> Option<f64> {
    site.waters
        .iter()
        .filter(|water| water.upper_course)
        .map(|water| bridge_height(site, water.station) - (site.ground)(water.station, 0.0))
        .filter(|height| height.is_finite())
        .map(|height| height + BANK_FREEBOARD_M - WATER_CLEARANCE_ROW_M + REACH_LOWER_MAX_M)
        .reduce(f64::min)
}

/// Whether `water` is a small stream that a pipe carries: a stream, a ditch or a drain of at most
/// [`CULVERT_WATER_MAX_M`].
fn small_stream(water: &WaterUnder) -> bool {
    matches!(
        water.kind,
        WaterKind::Stream | WaterKind::Ditch | WaterKind::Drain
    ) && water.width <= CULVERT_WATER_MAX_M + EPS_M
}

/// A fill with a culvert at every stream under `site`, where the rule of [`BridgeKind::Culvert`] holds; where it
/// does not, why not (a bridge keeps its table).
fn culvert(
    catalog: &PieceCatalog,
    site: &BridgeSite,
    fallback: &[Fallback],
) -> Result<Choice, String> {
    let pipe = catalog
        .pipe()
        .ok_or_else(|| "the install has no concrete pipe".to_string())?;
    if site.waters.is_empty() {
        return Err("no water passes under it".to_string());
    }
    if site.in_water_area {
        return Err("it stands over a water area".to_string());
    }
    if !site.below.is_empty() {
        return Err("a road passes under it".to_string());
    }
    if let Some(water) = site.waters.iter().find(|w| w.upper_course) {
        return Err(format!(
            "the {} under it is the upper course of a river",
            water.kind.name()
        ));
    }
    if let Some(water) = site.waters.iter().find(|w| !small_stream(w)) {
        return Err(format!(
            "the {} under it is no small stream ({:.1} m wide, at most {CULVERT_WATER_MAX_M} m for a stream, ditch or drain)",
            water.kind.name(),
            water.width
        ));
    }
    // a deep gap other than at a stream's own crossing is something else underneath
    let intervals: Vec<(f64, f64)> = site
        .waters
        .iter()
        .map(|w| {
            let half = clean(w.width) / 2.0 + WATER_MARGIN_M;
            (w.station - half, w.station + half)
        })
        .collect();
    if !deep_gaps(site).iter().all(|&(from, to)| {
        intervals
            .iter()
            .any(|&(a, b)| from >= a - EPS_M && to <= b + EPS_M)
    }) {
        return Err("the ground under it falls away more than at the stream".to_string());
    }
    let road = piece_width(catalog, site.family);
    let mut crossings = Vec::new();
    for water in &site.waters {
        let ground = (site.ground)(water.station, 0.0);
        let height = bridge_height(site, water.station) - ground;
        if !(height.is_finite() && height < CULVERT_MAX_M) {
            return Err(format!(
                "it stands {height:.1} m above the {}, a culvert needs less than {CULVERT_MAX_M} m",
                water.kind.name()
            ));
        }
        if !(pipe.length.is_finite()
            && pipe.length > EPS_M
            && pipe.diameter.is_finite()
            && pipe.diameter > EPS_M)
        {
            return Err("the pipe has no size".to_string());
        }
        // as wide as the stream at least, as high as the room under the line leaves, never larger than the model
        let diameter = (height - COVER_M)
            .max(clean(water.width))
            .min(pipe.diameter);
        let scale = diameter / pipe.diameter;
        // resting on the stream's ground where the fill is high, else the cover under the line, in the ground
        let bottom = ground.min(ground + height - COVER_M - diameter);
        // a pipe that lies buried under the ground is of no use: the road crosses the stream on the ground
        if bottom + diameter < ground + PIPE_SHOW_M - EPS_M {
            continue;
        }
        let footprint = road + 2.0 * height.max(0.0) / FILL_SLOPE;
        let count = whole((footprint / (pipe.length * scale)).ceil())
            .ok_or_else(|| "its pipe count is no number".to_string())?
            .max(1);
        crossings.push(CulvertCrossing {
            kind: water.kind,
            at: water.at,
            heading: water.heading,
            ground,
            height,
            scale,
            bottom,
            count,
        });
    }
    let mut choice = embankment(catalog, site, fallback.to_vec());
    choice.kind = BridgeKind::Culvert {
        crossings,
        pipe: pipe.clone(),
    };
    Ok(choice)
}

/// Rule 1 of the table: one model, or a chain of one, across the whole bridge, grown into the road at both ends.
fn whole_bridge(
    catalog: &PieceCatalog,
    site: &BridgeSite,
    models: &[&BridgeModel],
    room: (f64, f64),
    fallback: &mut Vec<Fallback>,
) -> Option<Choice> {
    let length = site.length;
    let mut excluded: Vec<String> = Vec::new();
    while let Some((model, count)) = pick(models, length, &excluded) {
        let part = times(count) * model.length;
        // the deck is the line between the original ground at the part's two ends, wherever it is laid (see
        // `posts_reach` and `deck_clear`)
        let deck_for = |start: f64| ground_deck(site, length, (-start, start + part - length));
        let clear = |start: f64, part: f64| {
            deck_clear(catalog, site, model, start, part, deck_for(start)).is_none()
        };
        let Some((grown, stray)) = lay_along(site, part, length, room, &clear) else {
            fallback.push(Fallback::ModelNoRoom {
                model: model.model.clone(),
            });
            excluded.push(model.model.clone());
            continue;
        };
        if stray.is_nan() || stray > GROW_SIDEWAYS_M + EPS_M {
            fallback.push(Fallback::ModelStrays {
                model: model.model.clone(),
                m: stray,
            });
            excluded.push(model.model.clone());
            continue;
        }
        let deck = ground_deck(site, length, grown);
        if let Some((above, road)) = deck_clear(catalog, site, model, -grown.0, part, deck) {
            fallback.push(Fallback::ModelOverRoad {
                model: model.model.clone(),
                road: road.id.clone(),
                above,
            });
            excluded.push(model.model.clone());
            continue;
        }
        if model.posts() && !posts_reach(model, count, site, grown, deck) {
            excluded.push(model.model.clone());
            continue;
        }
        return Some(Choice {
            kind: BridgeKind::Model {
                model: model.model.clone(),
                count,
            },
            length: part,
            grown,
            fallback: Vec::new(),
            lead_radius: lead_radius(catalog, site.family),
            slid: 0.0,
            below: Vec::new(),
            on_embankment: false,
        });
    }
    None
}

/// Rule 3 of the table: one model, or a chain of one, over the interval `interval` that something passes
/// underneath, centred on it and reaching into the road beyond the bridge as far as the room allows, with the road
/// around it on an embankment. Its posts are measured against the [`BridgeLine`].
fn over_crossing(
    catalog: &PieceCatalog,
    site: &BridgeSite,
    models: &[&BridgeModel],
    room: (f64, f64),
    interval: (f64, f64),
    fallback: &mut Vec<Fallback>,
) -> Option<Choice> {
    let length = site.length;
    let (a, b) = interval;
    if !(a.is_finite() && b.is_finite() && b > a) {
        return None;
    }
    let mut excluded: Vec<String> = Vec::new();
    while let Some((model, count)) = pick(models, b - a, &excluded) {
        let part = times(count) * model.length;
        let (lo, hi) = (-room.0, length + room.1 - part);
        if !(lo.is_finite() && hi.is_finite()) || lo > hi + EPS_M {
            return None;
        }
        // centred on the crossing and within the room, as long as the part still covers the crossing
        let start = (f64::midpoint(a, b) - part / 2.0).clamp(lo, hi);
        if start > a + EPS_M || start + part < b - EPS_M {
            return None;
        }
        let grown = (-start, start + part - length);
        let stray = site.stray(start, part).unwrap_or(f64::INFINITY);
        if stray.is_nan() || stray > GROW_SIDEWAYS_M + EPS_M {
            fallback.push(Fallback::ModelStrays {
                model: model.model.clone(),
                m: stray,
            });
            excluded.push(model.model.clone());
            continue;
        }
        let deck = (
            bridge_height(site, start),
            bridge_height(site, start + part),
        );
        if let Some((above, road)) = deck_clear(catalog, site, model, start, part, deck) {
            fallback.push(Fallback::ModelOverRoad {
                model: model.model.clone(),
                road: road.id.clone(),
                above,
            });
            excluded.push(model.model.clone());
            continue;
        }
        if model.posts() && !posts_reach(model, count, site, grown, deck) {
            excluded.push(model.model.clone());
            continue;
        }
        return Some(Choice {
            kind: BridgeKind::Model {
                model: model.model.clone(),
                count,
            },
            length: part,
            grown,
            fallback: fallback.clone(),
            lead_radius: lead_radius(catalog, site.family),
            slid: 0.0,
            below: Vec::new(),
            on_embankment: true,
        });
    }
    None
}

/// Rule 3b of the table: a chain of straight models along the turn of the line, over the interval `interval` that
/// something passes underneath, where no single model follows that turn.
///
/// Every model of `models` that is not of [`UNCHAINED_MODELS`] is tried, shortest first, with the fewest models up
/// to [`MAX_CURVE_CHAIN`] first: the chain is centred on the interval (and kept inside the bridge) and laid on the
/// chords [`chord_stations`] gives it, and the first chain whose stations cover the interval wins. A chain whose
/// decks would lie over a road beside the bridge is left out, with [`Fallback::ModelOverRoad`] in `fallback`. The
/// chains lie inside the bridge, so they need no room; the road around them is an embankment. Never over a road
/// below (see [`choose`]).
fn curve_chain(
    catalog: &PieceCatalog,
    site: &BridgeSite,
    models: &[&BridgeModel],
    interval: (f64, f64),
    fallback: &mut Vec<Fallback>,
) -> Option<Choice> {
    let length = site.length;
    let (a, b) = interval;
    if !(a.is_finite() && b.is_finite() && b > a && length.is_finite() && length > EPS_M) {
        return None;
    }
    for model in models {
        if UNCHAINED_MODELS.contains(&model_name(&model.model).as_str()) {
            continue;
        }
        let chord = model.length;
        if !(chord.is_finite() && chord > EPS_M) {
            continue;
        }
        for count in 1..=MAX_CURVE_CHAIN {
            let span = times(count) * chord;
            if !(span.is_finite() && span <= length + EPS_M) {
                // the line is too short for this many models, and for every more
                break;
            }
            let start = (f64::midpoint(a, b) - span / 2.0).clamp(0.0, (length - span).max(0.0));
            let Some(stations) = chord_stations(site.points, start, chord, count) else {
                continue;
            };
            let (first, last) = (*stations.first()?, *stations.last()?);
            if first > a + EPS_M || last < b - EPS_M {
                continue;
            }
            // every deck of the chain must be clear of the roads beside the bridge, each on its own chord and on the
            // bridge line the posts of a model over the crossing are measured against
            let over = stations.windows(2).find_map(|w| {
                let &[from, to] = w else { return None };
                let deck = (bridge_height(site, from), bridge_height(site, to));
                deck_clear(catalog, site, model, from, to - from, deck)
            });
            if let Some((above, road)) = over {
                fallback.push(Fallback::ModelOverRoad {
                    model: model.model.clone(),
                    road: road.id.clone(),
                    above,
                });
                continue;
            }
            let mut why = fallback.clone();
            why.push(Fallback::CurveChain);
            return Some(Choice {
                kind: BridgeKind::Curve {
                    model: model.model.clone(),
                    count,
                },
                length: last - first,
                grown: (-first, last - length),
                fallback: why,
                lead_radius: lead_radius(catalog, site.family),
                slid: 0.0,
                below: Vec::new(),
                on_embankment: true,
            });
        }
    }
    None
}

/// The range of metres a model chain `part` long may reach past the start of a bridge `length` long (`grown.0`),
/// from the room beyond its ends; `None` where it has no place.
fn growth_range(part: f64, length: f64, room: (f64, f64)) -> Option<(f64, f64)> {
    let missing = part - length;
    if !missing.is_finite() || missing < 0.0 {
        return None;
    }
    let lo = (missing - room.1).max(0.0);
    let hi = room.0.min(missing);
    (lo <= hi + EPS_M).then_some((lo, hi.max(lo)))
}

/// What every road below `site` needs along a part of shape `shape`.
fn needs_of(catalog: &PieceCatalog, site: &BridgeSite, shape: &PartShape) -> Vec<Need> {
    site.below
        .iter()
        .map(|b| Need {
            station: b.station,
            reach: below_interval(piece_width(catalog, b.family), b.angle, shape),
        })
        .collect()
}

/// The most times the grid is measured again with the length its last measure asked for (the grid's length and
/// width change with the length, so does what the road needs).
const LENGTHEN_ROUNDS: usize = 8;
/// A panel grid over a road grows by at most this much at each end, in metres.
pub const GRID_GROW_MAX_M: f64 = 15.0;

/// The panel grid `choice` over the roads below `site`, lengthened into the road beside the bridge where its
/// own length does not hold what the roads need: each end grows by exactly what it still lacks, at most
/// [`GRID_GROW_MAX_M`] and `site.reach` (a grid needs no straight room and may follow a bend: its steps run chord
/// to chord along the line), the grid then computed again for the longer length ([`panel_grid`], same width rule)
/// and measured again. An end where the road's footprint (without the cutting's walls) would still lie outside
/// the deck after that does not grow at all: more deck would not help the road. An end where only the walls'
/// run stays outside grows as far as it can. What is still missing is in [`Choice::below`]; a lengthened grid
/// says so in [`Choice::fallback`].
///
/// The grid is a whole number of panels long and centred on the bridge it was grown to, so it reaches `over` past
/// each of its ends; what the roads below need is measured from where the grid lies, not from the grown bridge.
fn lengthened_grid(catalog: &PieceCatalog, site: &BridgeSite, mut choice: Choice) -> Choice {
    let Some(slab) = panel_slab(catalog) else {
        return choice;
    };
    let BridgeKind::Panels {
        count,
        abreast,
        scale,
    } = choice.kind
    else {
        return choice;
    };
    let width = piece_width(catalog, site.family);
    let cap = (
        clean(site.reach.0).min(GRID_GROW_MAX_M),
        clean(site.reach.1).min(GRID_GROW_MAX_M),
    );
    let mut grid = (count, abreast, scale);
    let (mut g0, mut g1) = (0.0_f64, 0.0_f64);
    let mut seen: Vec<(f64, f64)> = vec![(0.0, 0.0)];
    for _ in 0..LENGTHEN_ROUNDS {
        let shape = PartShape::panels(slab, grid.0, grid.1, grid.2);
        let needs = needs_of(catalog, site, &shape);
        // where the grid lies: `over` past each end of the bridge as grown, since it is whole panels long
        let over = grid_over(slab, grid, site.length + g0 + g1);
        let (start, end) = (-g0 - over, site.length + g1 + over);
        let (mut n0, mut n1) = (g0, g1);
        for need in &needs {
            n0 += (start - (need.station - need.reach.total())).max(0.0);
            n1 += (need.station + need.reach.total() - end).max(0.0);
        }
        let (mut n0, mut n1) = (n0.min(cap.0), n1.min(cap.1));
        for need in &needs {
            if need.station - need.reach.footprint + n0 + over < -EPS_M {
                n0 = 0.0;
            }
            if need.station + need.reach.footprint - site.length - n1 - over > EPS_M {
                n1 = 0.0;
            }
        }
        let stable = (n0 - g0).abs() < EPS_M && (n1 - g1).abs() < EPS_M;
        let again = seen
            .iter()
            .any(|(a, b)| (n0 - a).abs() < EPS_M && (n1 - b).abs() < EPS_M);
        if stable || again {
            break;
        }
        seen.push((n0, n1));
        (g0, g1) = (n0, n1);
        grid = panel_grid(site.length + g0 + g1, width, slab);
    }
    let shape = PartShape::panels(slab, grid.0, grid.1, grid.2);
    let chain = Chain {
        shape: &shape,
        count: 1,
    };
    // the grid starts `over` before its bridge and `g0` before the bridge it was grown from
    let over = grid_over(slab, grid, site.length + g0 + g1);
    let needs = needs_of(catalog, site, &shape);
    choice.kind = BridgeKind::Panels {
        count: grid.0,
        abreast: grid.1,
        scale: grid.2,
    };
    choice.length = site.length + g0 + g1;
    choice.grown = (g0, g1);
    if g0 > EPS_M || g1 > EPS_M {
        choice
            .fallback
            .push(Fallback::GridLengthened { by: (g0, g1) });
    }
    choice.below = below_fits(&chain, -g0 - over, &site.below, &needs);
    choice
}

/// How far the grid `grid` of panels `slab` reaches past each end of a bridge `length` long it is centred on: a
/// whole number of panels is laid on it, so half of what it is longer reaches into the road at each end.
fn grid_over(slab: &Slab, grid: (usize, usize, f64), length: f64) -> f64 {
    let total = times(grid.0) * clean(slab.along) * grid.2;
    ((total - length) / 2.0).max(0.0)
}

/// `choice` made to let the roads below `site` pass: see [`choose`].
fn over_roads(catalog: &PieceCatalog, site: &BridgeSite, mut choice: Choice) -> Choice {
    let room = (clean(site.room.0), clean(site.room.1));
    match choice.kind.clone() {
        BridgeKind::Panels { .. } => lengthened_grid(catalog, site, choice),
        BridgeKind::Model { model, count } => {
            let Some(bm) = catalog.bridges().iter().find(|b| b.model == model) else {
                return choice;
            };
            let shape = bm.shape();
            let chain = Chain {
                shape: &shape,
                count,
            };
            let needs = needs_of(catalog, site, &shape);
            let wanted = -choice.grown.0;
            let embankment = choice.on_embankment;
            let interval = underneath(site);
            let range = if embankment {
                // a part over the crossing moves within the room beyond the bridge (it must keep covering the
                // crossings, which `valid` says)
                (-room.0, site.length + room.1 - choice.length)
            } else {
                growth_range(choice.length, site.length, room)
                    .map_or((wanted, wanted), |(lo, hi)| (-hi, -lo))
            };
            let part = choice.length;
            let missing_len = part - site.length;
            let valid = |start: f64| {
                let (g0, g1) = (-start, missing_len + start);
                let deck = if embankment {
                    (
                        bridge_height(site, start),
                        bridge_height(site, start + part),
                    )
                } else {
                    ground_deck(site, site.length, (g0, g1))
                };
                site.stray(start, part)
                    .is_some_and(|stray| stray <= GROW_SIDEWAYS_M + EPS_M)
                    && deck_clear(catalog, site, bm, start, part, deck).is_none()
                    && (!bm.posts() || posts_reach(bm, count, site, (g0, g1), deck))
                    && (!embankment
                        || interval
                            .is_none_or(|(a, b)| start <= a + EPS_M && start + part >= b - EPS_M))
            };
            let fit = fit_over(&chain, range, wanted, &needs, &valid);
            if let Fit::Blocked { missing, .. } = fit {
                // the next step: a panel row of the bridge's own length, if it lets the roads pass better
                let alt = panel_row(
                    catalog,
                    site,
                    vec![Fallback::ModelBlocksRoad {
                        model: model.clone(),
                    }],
                );
                if matches!(alt.kind, BridgeKind::Panels { .. }) {
                    let alt = lengthened_grid(catalog, site, alt);
                    let panels_missing: f64 = alt.below.iter().map(|b| b.missing).sum();
                    if panels_missing + EPS_M < missing {
                        return alt;
                    }
                }
            }
            let start = fit.start();
            choice.grown = (-start, missing_len + start);
            choice.slid = start - wanted;
            choice.below = below_fits(&chain, start, &site.below, &needs);
            choice
        }
        BridgeKind::Fill
        | BridgeKind::Embankment
        | BridgeKind::Culvert { .. }
        | BridgeKind::Curve { .. } => choice,
    }
}

/// What [`choose`] gives: only the kind.
#[must_use]
pub fn bridge_kind(catalog: &PieceCatalog, site: &BridgeSite) -> BridgeKind {
    choose(catalog, site).kind
}

/// Whether `s` is a bridge for the room of another: a bridge, or an OpenStreetMap bridge built from its own part
/// (a filled one is plain road).
fn is_bridge(s: &Stretch) -> bool {
    s.bridge || built_as_bridge(s)
}

/// The stretch that continues stretch `i` at its start or end and that a bridge may grow into: the only other
/// one at a crossing of exactly two stretches, if it is plain road (not a bridge, not a tunnel, not a loop);
/// else why there is none.
pub(crate) fn continuation(graph: &RoadGraph, i: usize, at_start: bool) -> Result<usize, RoomEnd> {
    let this = graph.stretches.get(i).ok_or(RoomEnd::DeadEnd)?;
    let node = if at_start { this.start } else { this.end };
    let crossing = graph
        .crossings
        .iter()
        .find(|c| c.node == node)
        .ok_or(RoomEnd::DeadEnd)?;
    match crossing.stretches.as_slice() {
        [] | [_] => Err(RoomEnd::DeadEnd),
        &[first, second] => {
            let other = if first == i { second } else { first };
            let next = graph.stretches.get(other).ok_or(RoomEnd::DeadEnd)?;
            if is_bridge(next) {
                Err(RoomEnd::Bridge)
            } else if next.tunnel {
                Err(RoomEnd::Tunnel)
            } else if other == i || next.start == next.end {
                Err(RoomEnd::Junction)
            } else {
                Ok(other)
            }
        }
        many => {
            let all_bridges = many
                .iter()
                .all(|&k| graph.stretches.get(k).is_some_and(is_bridge));
            Err(if all_bridges {
                RoomEnd::BridgeNode
            } else {
                RoomEnd::Junction
            })
        }
    }
}

/// The heading of the way from `a` to `b`, in radians; `None` for no way or numbers that are not.
fn heading(a: (f64, f64), b: (f64, f64)) -> Option<f64> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let h = dx.atan2(dy);
    (dx.hypot(dy) > EPS_M && h.is_finite()).then_some(h)
}

/// The turn from heading `a` to heading `b`, in degrees, 0 to 180.
fn turn_deg(a: f64, b: f64) -> f64 {
    let d = (b - a).rem_euclid(TAU);
    (if d > PI { TAU - d } else { d }).to_degrees()
}

/// The total turn of the line `points`: the sum of the turns at its points, in degrees.
fn line_turn(points: &[(f64, f64)]) -> f64 {
    let mut total = 0.0;
    let mut previous: Option<f64> = None;
    for w in points.windows(2) {
        let &[a, b] = w else { continue };
        if let Some(h) = heading(a, b) {
            total += previous.map_or(0.0, |p| turn_deg(p, h));
            previous = Some(h);
        }
    }
    total
}

/// The road beyond one end of a bridge: the neighbour's points from the bridge's end outwards, how far it is
/// straight, and the total turn reached at each of its points.
struct End {
    /// The neighbour, by index.
    stretch: usize,
    /// Its points from the bridge's end outwards.
    points: Vec<(f64, f64)>,
    /// Per point after the first: the distance from the bridge's end and the total turn up to there, in
    /// degrees, from the bridge's own heading at its end on; the report's [`BridgeFit::turn_deg`].
    turns: Vec<(f64, f64)>,
    /// How far from the bridge's end the road stays within [`SPAN_TURN_MAX_DEG`] of turn, and the turn where it
    /// stops; `None` if it does not stop before the neighbour's end.
    straight: Option<(f64, f64)>,
    /// The neighbour's length.
    length: f64,
    /// How much of the neighbour the end keeps free: [`GROW_KEEP_M`], and where the neighbour's far node is a
    /// junction, that junction's area as well ([`junction_keep`]).
    keep: f64,
}

impl End {
    /// The room a span may reach into this end ([`straight_room`]): as far as the road is straight, with
    /// [`GROW_KEEP_M`] of the neighbour kept. A junction beyond the neighbour does not change this room: a span is
    /// cut by the turns of the road, never by a junction.
    fn room(&self) -> f64 {
        let straight = self.straight.map_or(self.length, |s| s.0);
        clean(straight.min(self.length - GROW_KEEP_M))
    }

    /// How far this end may be used by a part that is not a bridge model, whatever the turns of the road: the
    /// room a panel grid over a road below may be lengthened by ([`BridgeSite::reach`]), and the room a lead of a
    /// deck is laid in. The neighbour's length less [`GROW_KEEP_M`]: only a model keeps a junction's area free
    /// (see [`End::model_room`]), a grid lengthened over a road below does not.
    fn reach(&self) -> f64 {
        clean(self.length - GROW_KEEP_M)
    }

    /// The room a bridge model may grow into this end, whatever the turns of the road: the neighbour's length less
    /// what the end keeps free ([`End::keep`], [`GROW_KEEP_M`] and, where the neighbour's far node is a junction,
    /// that junction's area). How far it really grows is then up to the road under its deck staying within
    /// [`GROW_SIDEWAYS_M`] of it.
    fn model_room(&self) -> f64 {
        clean(self.length - self.keep)
    }
}

/// The road beyond the start (`at_start`) or end of bridge stretch `i`, unless `other_than` is the neighbour
/// there (a stretch whose two ends meet one neighbour grows into it once); else why there is none.
fn end_of(
    graph: &RoadGraph,
    i: usize,
    at_start: bool,
    other_than: Option<usize>,
) -> Result<End, RoomEnd> {
    let bridge = graph.stretches.get(i).ok_or(RoomEnd::DeadEnd)?;
    let n = continuation(graph, i, at_start)?;
    if Some(n) == other_than {
        return Err(RoomEnd::Junction);
    }
    let neighbour = graph.stretches.get(n).ok_or(RoomEnd::DeadEnd)?;
    let node = if at_start { bridge.start } else { bridge.end };
    let mut points = neighbour.points.clone();
    if neighbour.start != node {
        points.reverse();
    }
    let at = *points.first().ok_or(RoomEnd::ShortNeighbour)?;
    // the bridge's heading out of its end: from its last point apart from the end to the end
    let own: Vec<(f64, f64)> = if at_start {
        bridge.points.clone()
    } else {
        bridge.points.iter().rev().copied().collect()
    };
    let out = own
        .iter()
        .skip(1)
        .find_map(|p| heading(*p, at))
        .or_else(|| {
            points
                .windows(2)
                .find_map(|w| heading(*w.first()?, *w.get(1)?))
        });
    let mut turns = Vec::new();
    let (mut total, mut along, mut previous) = (0.0, 0.0, out);
    let mut straight = None;
    for w in points.windows(2) {
        let &[a, b] = w else { continue };
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        if !seg.is_finite() {
            straight.get_or_insert((along, total));
            break;
        }
        if let Some(h) = heading(a, b) {
            total += previous.map_or(0.0, |p| turn_deg(p, h));
            previous = Some(h);
        }
        if total > SPAN_TURN_MAX_DEG + 1e-9 {
            straight.get_or_insert((along, total));
        }
        along += seg;
        turns.push((along, total));
    }
    let length = polyline_length(&neighbour.points);
    // the far node is the one the bridge's end does not stand on
    let far = if neighbour.start == node {
        neighbour.end
    } else {
        neighbour.start
    };
    Ok(End {
        stretch: n,
        points,
        turns,
        straight,
        length: if length.is_finite() { length } else { 0.0 },
        keep: GROW_KEEP_M + junction_keep(graph, far),
    })
}

/// How much of the road beyond an end a bridge model keeps free at its far `node`: nothing where the node is no
/// junction (two stretch ends, a dead end), and else the junction's hold ([`HOLD_M`]) plus half the widest piece of
/// the roads that meet there, so that a model stays out of the junction's area and its ground does not cover the
/// deck's end.
///
/// A piece is as wide as its road's family ([`Family::width_m`]): the catalog is not at hand where the ends of a
/// bridge are measured.
fn junction_keep(graph: &RoadGraph, node: i64) -> f64 {
    let Some(crossing) = graph.crossings.iter().find(|c| c.node == node) else {
        return 0.0;
    };
    let (mut ends, mut widest) = (0_usize, 0.0_f64);
    for stretch in crossing
        .stretches
        .iter()
        .filter_map(|&i| graph.stretches.get(i))
    {
        // a loop that starts and ends at the node is one arm here
        let here = usize::from(stretch.start == node)
            + usize::from(stretch.end == node && stretch.start != node);
        if here > 0 {
            ends += here;
            widest = widest.max(stretch.family.width_m());
        }
    }
    if ends < 3 {
        return 0.0;
    }
    HOLD_M + widest / 2.0
}

/// The ends of bridge stretch `i`: the road beyond its start and beyond its end.
fn ends_of(graph: &RoadGraph, i: usize) -> (Result<End, RoomEnd>, Result<End, RoomEnd>) {
    let before = end_of(graph, i, true, None);
    let after = end_of(graph, i, false, before.as_ref().ok().map(|e| e.stretch));
    (before, after)
}

/// The room a span may reach into an end (see [`End::room`]), 0 without a road beyond.
fn room_of(end: &Result<End, RoomEnd>) -> f64 {
    end.as_ref().map_or(0.0, End::room)
}

/// How far a part that is not a bridge model may use an end (see [`End::reach`]), 0 without a road beyond.
fn reach_of(end: &Result<End, RoomEnd>) -> f64 {
    end.as_ref().map_or(0.0, End::reach)
}

/// The room a bridge model may grow into an end (see [`End::model_room`]), 0 without a road beyond.
fn model_room_of(end: &Result<End, RoomEnd>) -> f64 {
    end.as_ref().map_or(0.0, End::model_room)
}

/// `room` cut to `limit`: `f64::min`, except that a room that is NaN (from a non-finite line) stays NaN, as it was
/// before there was a limit, instead of becoming the limit.
fn capped(room: f64, limit: f64) -> f64 {
    if room.is_nan() { room } else { room.min(limit) }
}

/// Why the room of an end ends: the neighbour's end, or why there is none.
fn why_of(end: &Result<End, RoomEnd>) -> RoomEnd {
    match end {
        Ok(_) => RoomEnd::ShortNeighbour,
        Err(why) => *why,
    }
}

/// How far a bridge span ([`crate::roadnet::with_bridge_spans`]) may reach beyond the start and beyond the end of
/// stretch `i`: along the stretch that continues it there (at a crossing of exactly two stretches, plain road; a
/// filled bridge is plain road), as long as that road turns by at most [`SPAN_TURN_MAX_DEG`] in total from the
/// stretch's own heading at its end on, keeping [`GROW_KEEP_M`] of it. 0 at a junction, a dead end, another bridge or
/// a stretch not in the graph. A bridge model does not grow by this: it grows wherever the road under its deck stays
/// within [`GROW_SIDEWAYS_M`] of it ([`BridgeSite::room`]).
#[must_use]
pub fn straight_room(graph: &RoadGraph, stretch: usize) -> (f64, f64) {
    let (before, after) = ends_of(graph, stretch);
    (room_of(&before), room_of(&after))
}

/// The point `d` metres along `points` (the last point beyond its end, the first before its start).
fn point_at(points: &[(f64, f64)], d: f64) -> Option<(f64, f64)> {
    let total = polyline_length(points);
    let d = d.clamp(0.0, total.max(0.0));
    slice_points(points, d, total.max(d))
        .first()
        .copied()
        .or_else(|| points.last().copied())
}

/// The line of bridge stretch `i` with `room` of the road beyond its ends, and the length of the part before
/// it.
fn site_line(
    graph: &RoadGraph,
    i: usize,
    ends: (&Result<End, RoomEnd>, &Result<End, RoomEnd>),
    room: (f64, f64),
) -> (Vec<(f64, f64)>, f64) {
    let Some(bridge) = graph.stretches.get(i) else {
        return (Vec::new(), 0.0);
    };
    let mut line: Vec<(f64, f64)> = Vec::new();
    let mut before = 0.0;
    if let Ok(end) = ends.0 {
        let mut part = slice_points(&end.points, 0.0, room.0);
        part.reverse();
        before = polyline_length(&part);
        line.extend(part);
    }
    line.extend(bridge.points.iter().copied());
    if let Ok(end) = ends.1 {
        line.extend(slice_points(&end.points, 0.0, room.1));
    }
    line.dedup();
    (line, if before.is_finite() { before } else { 0.0 })
}

/// The original ground at `along` (from the bridge's start, `before` metres into `line`) and `across` (to the
/// left of the line), with `ground` the height at a map position.
fn ground_beside(
    line: &[(f64, f64)],
    before: f64,
    along: f64,
    across: f64,
    ground: &dyn Fn((f64, f64)) -> f64,
) -> f64 {
    let at = along + before;
    let Some(point) = point_at(line, at) else {
        return f64::NAN;
    };
    let normal = match (point_at(line, at - 0.5), point_at(line, at + 0.5)) {
        (Some(back), Some(ahead)) => {
            let (dx, dy) = (ahead.0 - back.0, ahead.1 - back.1);
            let length = dx.hypot(dy);
            (length > EPS_M && length.is_finite()).then(|| (-dy / length, dx / length))
        }
        _ => None,
    };
    let (nx, ny) = normal.unwrap_or((0.0, 0.0));
    ground((point.0 + across * nx, point.1 + across * ny))
}

/// What was done at one end of a bridge so that the road meets it on its own axis.
///
/// A bridge's deck lies node to node on its OpenStreetMap line, as a model on its ports and a grid on its
/// steps. A road that leaves the node turned away from the deck cannot arrive on the deck's heading at the node
/// (it would need an S-bend), so its last stretch before the node is made straight on the deck's axis.
#[derive(Debug, Clone, PartialEq)]
pub enum Lead {
    /// There is no neighbour to move (a junction, a node of bridges, a dead end): the road meets the deck as it
    /// is, and a miss is reported by the placement.
    Beyond(RoomEnd),
    /// The road beyond leaves within [`LEAD_MIN_TURN_DEG`] of the deck's heading (or, with no room for a lead,
    /// within [`LEAD_BLEND_DEG`]): it needs none, nothing is moved.
    Straight,
    /// The neighbour's first `replaced` metres are replaced by a straight of `straight` metres on the deck's
    /// axis from the node, and a line from its end to the neighbour's own path.
    Laid {
        /// The turn of the neighbour against the deck's heading, in degrees.
        turn_deg: f64,
        /// The length of the straight on the axis.
        straight: f64,
        /// How much of the neighbour's own line was replaced.
        replaced: f64,
    },
    /// The neighbour is too short for a lead: nothing is moved.
    NoRoom {
        /// The turn of the neighbour against the deck's heading, in degrees.
        turn_deg: f64,
        /// The room there was, in metres.
        room: f64,
    },
    /// The bridge is plain road: there is nothing to meet.
    Unbuilt,
}

impl fmt::Display for Lead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lead::Beyond(why) => write!(f, "no lead ({why})"),
            Lead::Straight => write!(f, "none needed"),
            Lead::Laid {
                turn_deg,
                straight,
                replaced,
            } => write!(
                f,
                "lead of {straight:.1} m for a turn of {turn_deg:.1} degrees ({replaced:.1} m replaced)"
            ),
            Lead::NoRoom { turn_deg, room } => write!(
                f,
                "no room for a lead ({room:.1} m) for a turn of {turn_deg:.1} degrees"
            ),
            Lead::Unbuilt => write!(f, "plain road"),
        }
    }
}

/// What an OpenStreetMap bridge became, for the build's report.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeFit {
    /// The OpenStreetMap bridge stretches it is made of, in order along it: more than one where bridge ways
    /// follow each other (they are one bridge).
    pub stretches: Vec<String>,
    /// Its stretch in the graph [`fit_bridges`] returns.
    pub stretch: String,
    /// Whether Náves added it over water, where OpenStreetMap has no bridge.
    pub added: bool,
    /// The middle of its line, in map metres.
    pub at: (f64, f64),
    /// The road's surface.
    pub family: Family,
    /// Its length before any growth.
    pub length: f64,
    /// The total turn of its own line, in degrees.
    pub own_turn_deg: f64,
    /// What it is built from.
    pub kind: BridgeKind,
    /// The length of the part; the bridge's length for a panel row, 0 for a fill.
    pub part_length: f64,
    /// How far the part reaches past the bridge's start and end, signed: a model that grows at one end only
    /// has 0 at the other; negative where a model is shorter than the bridge (centred on it); 0 for a panel row.
    pub grown: (f64, f64),
    /// Where the part's first end lies, in metres from the bridge's own start along it (the bridge's start in
    /// the stored direction of the stretch): `-grown.0`, so negative where the part grows past the start and
    /// positive where a short model is centred, or keeps to a node of bridges. The report, the post check and
    /// the placement all read this one place.
    pub part_start: f64,
    /// What was done at its start and at its end so that the road meets the deck on its axis.
    pub lead: (Lead, Lead),
    /// The total turn of the road it grew into at its start and at its end, in degrees.
    pub turn_deg: (f64, f64),
    /// The room along the road beyond its start and its end: the neighbour's length less [`GROW_KEEP_M`] and, where
    /// that road ends at a junction, less that junction's area, whatever its turns (see [`BridgeSite::room`]; a
    /// bridge span's room is [`straight_room`]).
    pub room: (f64, f64),
    /// Why that room ends, at its start and at its end.
    pub room_end: (RoomEnd, RoomEnd),
    /// Why it is not the part the table gives first.
    pub fallback: Vec<Fallback>,
    /// How far the part was slid along the bridge's line from where the table puts it, so that the roads
    /// below pass through its opening, in metres (positive towards the bridge's end); 0 if it was not.
    pub slid: f64,
    /// What the part got for each road below the bridge, in the order of the roads' stretches.
    pub below: Vec<BelowFit>,
    /// Whether the road around the part is an embankment held to [`BridgeFit::line`]: true for an embankment and for a
    /// part over what passes underneath (whose road before and after it is an embankment), false for a model across
    /// the whole bridge and for a panel row.
    pub on_embankment: bool,
    /// The line the road around the part and the ends of its deck are held to (see [`BridgeLine`]): its own line
    /// before any growth and the original ground at its two ends, with the stretches it ends up as (the bridge's own
    /// stretch, and `<id>/before` and `<id>/after` where the bridge was split). `None` for a bridge that is not on an
    /// embankment and for one whose ends have no ground data.
    pub line: Option<BridgeLine>,
}

impl BridgeFit {
    /// One line for the build's report and summary: the bridge, where it is, what it was built from and why not
    /// from the part the table gives first.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut line = format!(
            "bridge {} at ({:.0}, {:.0}), {:.1} m: {}",
            self.stretches.join("+"),
            self.at.0,
            self.at.1,
            self.length,
            self.kind
        );
        if !self.fallback.is_empty() {
            let why: Vec<String> = self.fallback.iter().map(ToString::to_string).collect();
            line = format!("{line} ({})", why.join("; "));
        }
        if self.slid.abs() > EPS_M {
            line = format!("{line}, slid {:.1} m for the road below", self.slid);
        }
        let missing: f64 = self.below.iter().map(|b| b.missing).sum();
        if missing > EPS_M {
            line =
                format!("{line}, {missing:.1} m of the opening the road below needs are missing");
        }
        line
    }
}

/// Makes the road beyond the end (`at_start`: the start) of bridge stretch `i` meet the deck on its axis; see
/// [`Lead`]. `steps` is how many steps a grid has (1 for a model): the deck's heading at its end is that of the
/// chord of the last step, as the placement lays it. `radius` is the tightest curve of the road's family.
///
/// The neighbour's line from the node outwards is `[node, a, q, ..]`: `a` on the deck's axis `d` metres out, with
/// `d = max(`[`LEAD_MIN_M`]`, 2 R tan(turn / 2))`, and `q` on its own path far enough along that the line from
/// `a` to `q` turns away from the path by at most [`LEAD_BLEND_DEG`] (limited to half the neighbour and to what
/// is left of it less [`GROW_KEEP_M`]); the points of the path before `q` are dropped. The turn then happens at
/// `a`, on plain road, where the pieces can curve it.
fn lead_in(
    graph: &mut RoadGraph,
    i: usize,
    at_start: bool,
    end: &Result<End, RoomEnd>,
    steps: usize,
    radius: f64,
) -> Lead {
    match end {
        Ok(end) => lead_beyond(graph, i, at_start, end, steps, radius).unwrap_or(Lead::Unbuilt),
        Err(why) => Lead::Beyond(*why),
    }
}

/// [`lead_in`] for a neighbour that exists; `None` where the line is not usable (no heading, not in the graph).
fn lead_beyond(
    graph: &mut RoadGraph,
    i: usize,
    at_start: bool,
    end: &End,
    steps: usize,
    radius: f64,
) -> Option<Lead> {
    let bridge = graph.stretches.get(i)?;
    let node_id = if at_start { bridge.start } else { bridge.end };
    // the deck's points with the end in question last
    let deck: Vec<(f64, f64)> = if at_start {
        bridge.points.iter().rev().copied().collect()
    } else {
        bridge.points.clone()
    };
    let total = polyline_length(&deck);
    let step = total / times(steps.max(1));
    let from = point_at(&deck, (total - step).max(0.0))?;
    let node = deck.last().copied()?;
    let out = heading(from, node)?;
    let own = end
        .points
        .windows(2)
        .find_map(|w| heading(*w.first()?, *w.get(1)?))?;
    let turn = turn_deg(out, own);
    if turn < LEAD_MIN_TURN_DEG {
        return Some(Lead::Straight);
    }
    let room = (end.length / 2.0).min(end.reach()).max(0.0);
    let half = turn.to_radians() / 2.0;
    let straight = (2.0 * radius * half.tan()).max(LEAD_MIN_M);
    let blend = LEAD_BLEND_DEG.to_radians();
    let wanted = straight * (turn.to_radians().sin() / blend.tan() + turn.to_radians().cos());
    let replaced = wanted.min(room);
    if !(straight.is_finite() && replaced >= straight + LEAD_MIN_M) {
        // a turn the pieces take within the tolerated heading miss needs no lead, room or none
        if turn <= LEAD_BLEND_DEG {
            return Some(Lead::Straight);
        }
        return Some(Lead::NoRoom {
            turn_deg: turn,
            room,
        });
    }
    let axis = (node.0 + straight * out.sin(), node.1 + straight * out.cos());
    let mut away = vec![node, axis];
    away.extend(slice_points(
        &end.points,
        replaced,
        end.length.max(replaced),
    ));
    let n = graph.stretches.get_mut(end.stretch)?;
    if n.start != node_id {
        away.reverse();
    }
    let before = crate::roadnet::polyline_length(&n.points);
    n.points = away;
    n.rescale(before);
    Some(Lead::Laid {
        turn_deg: turn,
        straight,
        replaced,
    })
}

/// The thickness of the deck of the bridge on stretch `s`, for the clearance over a road below: a panel grid is as
/// thick as one panel at its scale, a model as measured on it (`None` where it cannot be measured).
#[must_use]
pub fn deck_thickness(catalog: &PieceCatalog, s: &Stretch) -> Option<f64> {
    // a rail bridge is a chain of rail models, not measured: a fixed thickness
    if s.family.line_kind() == crate::catalog::LineKind::Rail {
        return Some(crate::rail::RAIL_BRIDGE_HANG_M);
    }
    match &s.bridge_kind {
        Some(BridgeKind::Panels { scale, .. }) => {
            panel_slab(catalog).map(|slab| slab.thickness * scale)
        }
        _ => crate::roadplace::bridge_model(catalog, s).and_then(|m| {
            (m.thickness_source != crate::catalog::ThicknessSource::Unknown)
                .then_some(m.deck_thickness)
        }),
    }
}

/// The thickness of the deck of the bridge of `c` over the road below it, for the clearance the height solve
/// keeps ([`clearance_thickness`]: 4.5 m under the deepest point over the centre line and 3 m over the road's
/// footprint, with the skew), not the deepest point of the part and not its crown. A panel grid is as thick as one panel at its scale. A
/// bridge that has no part of its own (over a dip) and a part whose interval is not on it get
/// [`deck_thickness`]. `None` where the part cannot be measured.
#[must_use]
pub fn crossing_thickness(catalog: &PieceCatalog, c: &BridgeOverRoad) -> Option<f64> {
    let upper = c.upper;
    let Some(BridgeKind::Model { count, .. }) = &upper.bridge_kind else {
        return deck_thickness(catalog, upper);
    };
    let model = crate::roadplace::bridge_model(catalog, upper)?;
    if model.thickness_source == crate::catalog::ThicknessSource::Unknown {
        return None;
    }
    let shape = model.shape();
    let chain = Chain {
        shape: &shape,
        count: *count,
    };
    let reach = below_interval(
        piece_width(catalog, c.lower.family),
        c.crossing.angle,
        &shape,
    );
    // where the road lies on the part: from the part's first end, which is `bridge_offset` into the stretch
    let at = c.crossing.upper_s - upper.bridge_offset;
    Some(clearance_thickness(&chain, at, &reach).unwrap_or(model.deck_thickness))
}

/// Whether stretch `s` can be joined with a bridge that follows it.
fn joinable(s: &Stretch) -> bool {
    s.bridge && !s.tunnel && !s.roundabout && s.start != s.end && s.bridge_kind.is_none()
}

/// For each stretch of `graph`, the joinable bridges it meets at a node of exactly two stretches, and that node. The
/// nodes are read from the stretches' own ends ([`crossings_of`]), not from `graph.crossings`: a graph whose crossings
/// were not made again after its stretches changed neither joins bridges that do not meet nor loses a join.
fn bridge_links(graph: &RoadGraph) -> Vec<Vec<(usize, i64)>> {
    let mut links: Vec<Vec<(usize, i64)>> = vec![Vec::new(); graph.stretches.len()];
    for c in &crossings_of(&graph.stretches) {
        if let &[a, b] = c.stretches.as_slice()
            && a != b
            && graph.stretches.get(a).is_some_and(joinable)
            && graph.stretches.get(b).is_some_and(joinable)
        {
            if let Some(l) = links.get_mut(a) {
                l.push((b, c.node));
            }
            if let Some(l) = links.get_mut(b) {
                l.push((a, c.node));
            }
        }
    }
    links
}

/// `graph` with bridge stretches that follow each other (joined at nodes of exactly two stretches, both
/// bridges) made one stretch, and for each stretch of the result that is a bridge the ids it was made of.
///
/// The joined stretch has the id of the lower of its two outer stretches (so the objects of that way keep
/// their ids and its edits apply; edits of the other ways are orphaned), the surface of its longest part (the
/// first among equals), the highest layer and is drivable if any part is; it runs from the lower of its two
/// outer nodes. A ring of bridges is left as it is. The joins are found on the stretches' own ends.
fn join_bridges(graph: &RoadGraph) -> (RoadGraph, Vec<(String, Vec<String>)>) {
    let n = graph.stretches.len();
    let links = bridge_links(graph);
    let mut used = vec![false; n];
    let mut out: Vec<Stretch> = Vec::new();
    let mut members: Vec<(String, Vec<String>)> = Vec::new();
    // walk each chain from its end with the lower id; stretches are in the order of their ids
    for i in 0..n {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        if used.get(i).copied().unwrap_or(true) {
            continue;
        }
        let degree = links.get(i).map_or(0, Vec::len);
        if degree >= 2 {
            // inside a chain, or on a ring: taken when its chain is walked; a ring stays as it is
            continue;
        }
        if let Some(u) = used.get_mut(i) {
            *u = true;
        }
        let mut chain = vec![i];
        let mut previous = i;
        let mut at = i;
        while let Some(&(next, _)) = links
            .get(at)
            .and_then(|l| l.iter().find(|(o, _)| *o != previous && *o != at))
        {
            if used.get(next).copied().unwrap_or(true) {
                break;
            }
            if let Some(u) = used.get_mut(next) {
                *u = true;
            }
            chain.push(next);
            previous = at;
            at = next;
        }
        if chain.len() == 1 {
            if s.bridge {
                members.push((s.id.clone(), vec![s.id.clone()]));
            }
            out.push(s.clone());
            continue;
        }
        let Some(joined) = join(graph, &chain) else {
            continue;
        };
        members.push((
            joined.id.clone(),
            chain
                .iter()
                .filter_map(|&k| graph.stretches.get(k).map(|s| s.id.clone()))
                .collect(),
        ));
        out.push(joined);
    }
    // the rest: stretches on a ring of bridges
    for (i, s) in graph.stretches.iter().enumerate() {
        if !used.get(i).copied().unwrap_or(true) {
            if s.bridge {
                members.push((s.id.clone(), vec![s.id.clone()]));
            }
            out.push(s.clone());
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    members.sort_by(|a, b| a.0.cmp(&b.0));
    let crossings = crossings_of(&out);
    (
        RoadGraph {
            stretches: out,
            crossings,
        },
        members,
    )
}

/// The stretches `chain` (in order, each meeting the next at a node) as one stretch; `None` for no stretches.
fn join(graph: &RoadGraph, chain: &[usize]) -> Option<Stretch> {
    let parts: Vec<&Stretch> = chain
        .iter()
        .filter_map(|&k| graph.stretches.get(k))
        .collect();
    let first = parts.first()?;
    // the node where the first part meets the second: the first part runs towards it
    let shared = parts.get(1).map_or(first.end, |second| {
        if first.end == second.start || first.end == second.end {
            first.end
        } else {
            first.start
        }
    });
    let mut node = if first.end == shared {
        first.start
    } else {
        first.end
    };
    let start = node;
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut longest: Option<(f64, Family, RoadLook)> = None;
    for part in &parts {
        let mut p = part.points.clone();
        let next = if part.start == node {
            part.end
        } else {
            p.reverse();
            part.start
        };
        if !p.is_empty() && points.last() == p.first() {
            p.remove(0);
        }
        points.extend(p);
        node = next;
        let len = polyline_length(&part.points);
        if longest.is_none_or(|(l, ..)| len > l + EPS_M) {
            longest = Some((len, part.family, part.look));
        }
    }
    let end = node;
    let first_oneway = if first.start == start {
        first.oneway
    } else {
        first.oneway.reversed()
    };
    let (family, look) = longest.map_or((first.family, first.look), |l| (l.1, l.2));
    let mut joined = Stretch {
        oneway: first_oneway,
        // the first part is the outer stretch with the lower id (see `join_bridges`)
        id: first.id.clone(),
        family,
        look,
        drivable: parts.iter().any(|p| p.drivable),
        layer: parts.iter().map(|p| p.layer).max().unwrap_or(first.layer),
        use_sidepath: parts.iter().any(|p| p.use_sidepath),
        // of the parts of the family it takes, a tertiary one keeps the whole a tertiary road
        small_street: parts
            .iter()
            .filter(|p| p.family == family)
            .all(|p| p.small_street),
        paved_m: parts.iter().map(|p| p.paved_m).sum(),
        unpaved_m: parts.iter().map(|p| p.unpaved_m).sum(),
        held: parts.iter().any(|p| p.held),
        plan: parts.iter().any(|p| p.plan),
        points,
        start,
        end,
        ways: crate::roadnet::union_ways(parts.iter().copied()),
        ..(*first).clone()
    };
    if joined.start > joined.end {
        joined.turn_around();
    }
    Some(joined)
}

/// The roads that cross below bridge stretch `i` of `graph`, as the fit needs them.
fn roads_below(graph: &RoadGraph, i: usize) -> Vec<Below> {
    crossings_under(graph, i)
        .iter()
        .filter_map(|c| {
            let lower = graph.stretches.get(c.lower)?;
            Some(Below {
                station: c.upper_s,
                angle: c.angle,
                family: lower.family,
                at: c.at,
                lower: lower.id.clone(),
            })
        })
        .collect()
}

/// The rails that cross below the bridge line `points`, as the fit needs them (see [`fit_bridges_with_rails`]): where the
/// lines cross, the angle and the rail's family; a rail that is a bridge or a tunnel passes over or under on its own.
fn rails_below(points: &[(f64, f64)], rails: &crate::roadnet::Rails) -> Vec<Below> {
    let mut found = Vec::new();
    for rail in rails.stretches.iter().filter(|r| !r.bridge && !r.tunnel) {
        for (at, upper_s, _, angle) in crate::roadnet::line_crossings(points, &rail.points) {
            found.push(Below {
                station: upper_s,
                angle,
                family: rail.family,
                at,
                lower: rail.id.clone(),
            });
        }
    }
    found.sort_by(|a, b| a.station.total_cmp(&b.station).then(a.lower.cmp(&b.lower)));
    found
}

/// Whether a point of `points`, or a segment of it, lies within the box from `lo` to `hi`: a segment by the box its
/// two ends span, so a long straight that only passes through is not missed.
fn near_box(points: &[(f64, f64)], lo: (f64, f64), hi: (f64, f64)) -> bool {
    let inside = |x: f64, y: f64| x >= lo.0 && x <= hi.0 && y >= lo.1 && y <= hi.1;
    if let [only] = points {
        return inside(only.0, only.1);
    }
    points.windows(2).any(|w| {
        let [a, b] = w else { return false };
        a.0.max(b.0) >= lo.0 && a.0.min(b.0) <= hi.0 && a.1.max(b.1) >= lo.1 && a.1.min(b.1) <= hi.1
    })
}

/// The roads beside bridge stretch `i` of `graph`, for [`BridgeSite::others`]: every plain road that comes within
/// [`NEAR_ROAD_M`] of the site's `line` with a point or a segment, except the bridge's own stretch, the stretches it
/// grows into at its two ends (`before` and `after`) and the roads that cross below it (`below`, whose clearance
/// [`crate::bridgefit`] keeps). A bridge or a tunnel beside it is left out: the ground below a deck is cut, and a
/// tunnel's road runs inside the terrain, so neither holds ground that a deck could stand in. The original ground at
/// each point of a road beside it is taken from `ground` (see [`NearRoad::heights`]).
fn roads_beside(
    graph: &RoadGraph,
    i: usize,
    ends: (&Result<End, RoomEnd>, &Result<End, RoomEnd>),
    below: &[Below],
    line: &[(f64, f64)],
    ground: &dyn Fn((f64, f64)) -> f64,
) -> Vec<NearRoad> {
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &(x, y) in line {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    if !(lo.0.is_finite() && lo.1.is_finite() && hi.0.is_finite() && hi.1.is_finite()) {
        return Vec::new();
    }
    let lo = (lo.0 - NEAR_ROAD_M, lo.1 - NEAR_ROAD_M);
    let hi = (hi.0 + NEAR_ROAD_M, hi.1 + NEAR_ROAD_M);
    let grow_into: Vec<usize> = [ends.0, ends.1]
        .into_iter()
        .filter_map(|end| end.as_ref().ok().map(|e| e.stretch))
        .collect();
    graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(k, s)| {
            *k != i
                // a bridge or a tunnel is no ground held beside the deck: the ground below its own deck is cut, and
                // so is the ground over a tunnel, so only plain road can stand in a deck's earthwork (and two
                // bridges of a road drawn twice, a dual carriageway, stand side by side)
                && !s.bridge
                && !s.tunnel
                && !grow_into.contains(k)
                && !below.iter().any(|b| b.lower == s.id)
                && near_box(&s.points, lo, hi)
        })
        .map(|(_, s)| NearRoad {
            id: s.id.clone(),
            points: s.points.clone(),
            heights: s.points.iter().map(|&p| ground(p)).collect(),
            family: s.family,
        })
        .collect()
}

/// The water a bridge may have under it, for [`fit_bridges_with_water`]: the lines of
/// [`crate::features::bridge_water_lines`] (streams, rivers, canals, ditches and drains) and the water areas of the
/// project.
pub struct BridgeWater<'a> {
    /// The water lines of the map, in map metres.
    pub lines: &'a [crate::features::WaterLine],
    /// Whether a point of the map lies in a water area (see [`crate::validate::water_test`]).
    pub in_water: &'a dyn Fn((f64, f64)) -> bool,
    /// The lines among them, or parts of them, that are the upper course of a river ([`crate::water::upper`]).
    pub upper: &'a [Vec<(f64, f64)>],
}

/// The intervals under a bridge on `points` (`length` metres long) that water passes through, in metres from its
/// start along it, clamped to `[0, length]` and joined into one: every line of `water` that crosses the bridge gives
/// its crossing point ± half the water's width plus [`WATER_MARGIN_M`], and the water area gives the first and last
/// sample every [`GROUND_STEP_M`] that lies in it, widened by [`WATER_MARGIN_M`]. Empty where no water is under it,
/// for a bridge of no length, and for water that runs along the bridge (that is no crossing).
pub(crate) fn water_crossings(
    points: &[(f64, f64)],
    length: f64,
    water: &BridgeWater<'_>,
) -> Vec<(f64, f64)> {
    if !(length.is_finite() && length > EPS_M && polyline_length(points) > EPS_M) {
        return Vec::new();
    }
    let mut runs: Vec<(f64, f64)> = Vec::new();
    for line in water.lines {
        let half = clean(line.width()) / 2.0 + WATER_MARGIN_M;
        runs.extend(
            crate::roadnet::line_crossings(points, &line.points)
                .into_iter()
                .map(|(_, station, _, _)| (station - half, station + half)),
        );
    }
    let in_water = water.in_water;
    let mut wet: Option<(f64, f64)> = None;
    let mut at = 0.0;
    while at <= length + EPS_M {
        if point_at(points, at).is_some_and(in_water) {
            wet = Some(wet.map_or((at, at), |(first, _)| (first, at)));
        }
        at += GROUND_STEP_M;
    }
    if let Some((first, last)) = wet {
        runs.push((first - WATER_MARGIN_M, last + WATER_MARGIN_M));
    }
    // clamped to the bridge, less what is empty, and joined into one interval: from the first start to the last end
    let mut joined: Option<(f64, f64)> = None;
    for (from, to) in runs {
        let (from, to) = (from.clamp(0.0, length), to.clamp(0.0, length));
        if from.is_finite() && to.is_finite() && to - from > EPS_M {
            joined = Some(joined.map_or((from, to), |(start, end)| (start.min(from), end.max(to))));
        }
    }
    joined.map(|run| vec![run]).unwrap_or_default()
}

/// The water lines that cross a bridge on `points` (`length` metres long) and whether a water area lies on its
/// line: the lines of `water` that cross it, in order along the bridge (equal stations in the order of `water`), each
/// with its kind, its width, where it crosses and its heading there; and whether any sample every [`GROUND_STEP_M`]
/// along the bridge lies in a water area. Nothing for a bridge of no length.
pub(crate) fn water_under(
    points: &[(f64, f64)],
    length: f64,
    water: &BridgeWater<'_>,
) -> (Vec<WaterUnder>, bool) {
    if !(length.is_finite() && length > EPS_M && polyline_length(points) > EPS_M) {
        return (Vec::new(), false);
    }
    let mut found: Vec<WaterUnder> = Vec::new();
    for line in water.lines {
        for (at, station, along_water, _) in crate::roadnet::line_crossings(points, &line.points) {
            let Some(heading) = line_heading(&line.points, along_water) else {
                continue;
            };
            found.push(WaterUnder {
                kind: line.kind,
                width: clean(line.width()),
                station,
                at,
                heading,
                upper_course: water
                    .upper
                    .iter()
                    .any(|line| crate::water::upper::runs_through(line, at)),
            });
        }
    }
    found.sort_by(|a, b| a.station.total_cmp(&b.station));
    let in_water = water.in_water;
    let mut wet = false;
    let mut at = 0.0;
    while at <= length + EPS_M && !wet {
        wet = point_at(points, at).is_some_and(in_water);
        at += GROUND_STEP_M;
    }
    (found, wet)
}

/// The unit heading of `points` at the distance `along` from its start (the last segment's past its end); `None`
/// for a line with no length.
fn line_heading(points: &[(f64, f64)], along: f64) -> Option<(f64, f64)> {
    let mut run = 0.0;
    let mut last = None;
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy);
        if l <= EPS_M || !l.is_finite() {
            continue;
        }
        last = Some((dx / l, dy / l));
        run += l;
        if run >= along {
            break;
        }
    }
    last
}

/// Every OpenStreetMap bridge of `graph` built from the part `choose` gives it, a model grown along the road as
/// far as it needs, and for every bridge what it became and why.
///
/// Bridge stretches that follow each other are first made one stretch ([`BridgeFit::stretches`] names them).
/// Then, in the order of the stretches, each bridge's [`BridgeSite`] is measured (its length and own turn, the room
/// along the road beyond and the line with that road for the sideways limit, why that room ends, whether it touches a
/// node of bridges, and the original ground from `ground`, a height at a map position) and `choose` decides. A
/// model's growth past each end (where
/// it is positive, never into the road's last [`GROW_KEEP_M`], and for a model never into the area of a junction
/// that road ends at) is
/// moved from the road beside it to
/// the bridge, so a later bridge sees the road that is left. The nodes stay where they are in the graph, only
/// their points move. A panel row covers the bridge and does not grow, except over a road below (see [`choose`]). Every stretch that was a bridge gets its
/// [`Stretch::bridge_kind`].
///
/// A bridge built from panels or from a model stays a bridge in the result (`bridge` is true); a filled one is
/// plain road (`bridge` is false).
///
/// A bridge with nothing under it keeps its own stretch. One that is built on an embankment with a part over what
/// passes underneath ([`BridgeKind::Model`] or [`BridgeKind::Curve`] with [`Choice::on_embankment`]) is split into
/// `<id>/before` (road), `<id>` (the part) and `<id>/after` (road), so that the dips stage fills the road before and
/// after the part up to the [`BridgeFit::line`] like any road.
#[must_use]
pub fn fit_bridges(
    graph: &RoadGraph,
    choose: &dyn Fn(&BridgeSite) -> Choice,
    ground: &dyn Fn((f64, f64)) -> f64,
) -> (RoadGraph, Vec<BridgeFit>) {
    fit_bridges_with_water(
        graph,
        choose,
        ground,
        &BridgeWater {
            lines: &[],
            in_water: &|_| false,
            upper: &[],
        },
        &[],
    )
}

/// [`fit_bridges`] with the water that may pass under a bridge: a water line that crosses it, or a water area on its
/// line, is something underneath it (see [`underneath`]), so it gets a part over the crossing instead of an
/// embankment filled over the water. `levelled` are the crossings that [`crate::roadnet::level_low_crossings`] made
/// level: the pieces of a bridge that keeps its line there (see [`crate::roadnet::Levelled::line`]) are held to the
/// line of the whole bridge instead of the ground at their own ends, so the road does not dip to the lower road's
/// ground at the crossing.
///
/// A crossing that cannot be measured (a line with no length, a bridge with no length) is left out.
#[must_use]
pub fn fit_bridges_with_water(
    graph: &RoadGraph,
    choose: &dyn Fn(&BridgeSite) -> Choice,
    ground: &dyn Fn((f64, f64)) -> f64,
    water: &BridgeWater<'_>,
    levelled: &[Levelled],
) -> (RoadGraph, Vec<BridgeFit>) {
    fit_bridges_with_rails(
        graph,
        choose,
        ground,
        water,
        levelled,
        &crate::roadnet::Rails::default(),
    )
}

/// Whether the bridge `id`, or one of the stretches it was joined from (`members`), is one of `spanned`.
fn spans_any(id: &str, members: &[(String, Vec<String>)], spanned: &BTreeSet<String>) -> bool {
    spanned.contains(id)
        || members
            .iter()
            .any(|(joined, ids)| joined == id && ids.iter().any(|id| spanned.contains(id)))
}

/// Whether the bridge `id` is made of stretches of `set` alone.
fn all_of(id: &str, members: &[(String, Vec<String>)], set: &BTreeSet<String>) -> bool {
    members.iter().find(|(joined, _)| joined == id).map_or_else(
        || set.contains(id),
        |(_, ids)| ids.iter().all(|id| set.contains(id)),
    )
}

/// The shortest bridge, in metres, that [`clear_of_level_rails`] leaves.
const CLEAR_KEEP_M: f64 = 1.0;

/// How many times [`clear_of_level_rails`] looks for water on the metres a bridge gives back (after the first place).
const FREE_SAMPLES: u32 = 20;

/// How a road bridge `i` of `g` ends clear of the railways of `rails` that its road crosses at one height beyond its ends
/// (R62): where such a track is closer to an end than [`BRIDGE_CLEAR_OF_TRACK_M`] (square to the track, at the road's
/// line), the bridge gives the metres it needs back to the road beyond, unless that would leave water under it uncovered
/// or the bridge shorter than [`CLEAR_KEEP_M`]. Gives the metres given at its start and at its end, and how far it may
/// still grow at each end (infinite where no such track is beyond it).
fn clear_of_level_rails(
    g: &mut RoadGraph,
    i: usize,
    rails: &crate::roadnet::Rails,
    water: &BridgeWater<'_>,
) -> ((f64, f64), (f64, f64)) {
    let mut given = (0.0, 0.0);
    let mut limit = (f64::INFINITY, f64::INFINITY);
    for at_start in [true, false] {
        let (before, after) = ends_of(g, i);
        let Ok(end) = (if at_start { before } else { after }) else {
            continue;
        };
        let Some(bridge) = g.stretches.get(i) else {
            break;
        };
        let mut inward = bridge.points.clone();
        if !at_start {
            inward.reverse();
        }
        let Some(free) = level_rail_limit(&inward, &end.points, rails) else {
            continue;
        };
        if free >= 0.0 {
            if at_start {
                limit.0 = free;
            } else {
                limit.1 = free;
            }
            continue;
        }
        let t = -free;
        let length = polyline_length(&inward);
        // the water under the bridge stays under it: no crossing of a water line and no wet place within the metres given
        let wet = water.lines.iter().any(|line| {
            crate::roadnet::line_crossings(&inward, &line.points)
                .iter()
                .any(|c| c.1 <= t + EPS_M)
        }) || (0..=FREE_SAMPLES)
            .map(|k| t * f64::from(k) / f64::from(FREE_SAMPLES))
            .any(|d| point_at(&inward, d).is_some_and(water.in_water));
        if wet || length - t < CLEAR_KEEP_M {
            continue;
        }
        crate::roadnet::shrink_into(g, i, at_start, end.stretch, t);
        if at_start {
            (given.0, limit.0) = (t, 0.0);
        } else {
            (given.1, limit.1) = (t, 0.0);
        }
    }
    (given, limit)
}

/// How far from a bridge's end (its line `inward` from that end inwards, the road beyond `outward` from it outwards) the
/// road may reach before it comes closer than [`BRIDGE_CLEAR_OF_TRACK_M`] to a railway of `rails` (not a bridge, not a
/// tunnel) that crosses the road beyond; negative where that place lies on the bridge. `None` where no railway crosses
/// the road beyond.
fn level_rail_limit(
    inward: &[(f64, f64)],
    outward: &[(f64, f64)],
    rails: &crate::roadnet::Rails,
) -> Option<f64> {
    const STEP_M: f64 = 0.1;
    let on_bridge = polyline_length(inward);
    let at = |d: f64| {
        if d >= 0.0 {
            point_at(outward, d)
        } else {
            point_at(inward, -d)
        }
    };
    let mut found: Option<f64> = None;
    for rail in rails.stretches.iter().filter(|r| !r.bridge && !r.tunnel) {
        for crossing in crate::roadnet::line_crossings(outward, &rail.points) {
            // from the crossing back towards the bridge, to the first place clear of the track
            let mut d = crossing.1;
            while d > -on_bridge
                && at(d).is_none_or(|p| {
                    crate::roadnet::distance_to_line(&rail.points, p) < BRIDGE_CLEAR_OF_TRACK_M
                })
            {
                d -= STEP_M;
            }
            found = Some(found.map_or(d, |f: f64| f.min(d)));
        }
    }
    found
}

/// [`fit_bridges_with_water`] with the railways: a rail of `rails` (not a bridge, not a tunnel) that passes under a bridge
/// is a line below it like a road, in [`BridgeSite::below`], so that the part is laid where the track passes through its
/// opening and no pier stands on it. The rails themselves are not changed; with none, the result is that of
/// [`fit_bridges_with_water`].
#[must_use]
pub fn fit_bridges_with_rails(
    graph: &RoadGraph,
    choose: &dyn Fn(&BridgeSite) -> Choice,
    ground: &dyn Fn((f64, f64)) -> f64,
    water: &BridgeWater<'_>,
    levelled: &[Levelled],
    rails: &crate::roadnet::Rails,
) -> (RoadGraph, Vec<BridgeFit>) {
    let _span = tracing::debug_span!("fn.bridgekind.fit_bridges_with_rails").entered();
    fit(
        graph,
        choose,
        ground,
        water,
        levelled,
        rails,
        &BTreeSet::new(),
        &BTreeSet::new(),
    )
}

/// [`fit_bridges_with_rails`] on a graph that got bridge stretches after the first fit (the bridges Náves adds over
/// rivers, see [`crate::water::bridges::road_cuts`]): only the stretches without a kind are fitted, a bridge made of
/// stretches of `dry` alone is left as it is (a span over no water, see [`crate::roadnet::WaterCut`]), and one with a
/// stretch of `spanned` must be spanned from end to end, as what passes underneath it fills it (the cut of a river's
/// bed and banks).
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the inputs of the fit and what of the graph it fits"
)]
pub fn fit_spanning_bridges(
    graph: &RoadGraph,
    choose: &dyn Fn(&BridgeSite) -> Choice,
    ground: &dyn Fn((f64, f64)) -> f64,
    water: &BridgeWater<'_>,
    levelled: &[Levelled],
    rails: &crate::roadnet::Rails,
    spanned: &BTreeSet<String>,
    dry: &BTreeSet<String>,
) -> (RoadGraph, Vec<BridgeFit>) {
    let _span = tracing::debug_span!("fn.bridgekind.fit_spanning_bridges").entered();
    fit(graph, choose, ground, water, levelled, rails, spanned, dry)
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the steps of one bridge's fit, in the order they are taken"
)]
fn fit(
    graph: &RoadGraph,
    choose: &dyn Fn(&BridgeSite) -> Choice,
    ground: &dyn Fn((f64, f64)) -> f64,
    water: &BridgeWater<'_>,
    levelled: &[Levelled],
    rails: &crate::roadnet::Rails,
    spanned: &BTreeSet<String>,
    dry: &BTreeSet<String>,
) -> (RoadGraph, Vec<BridgeFit>) {
    let (mut g, members) = join_bridges(graph);
    // the line of the whole bridge, for every piece of a levelled crossing that keeps its height
    let mut kept: BTreeMap<&str, &LevelledLine> = BTreeMap::new();
    for crossing in levelled {
        let Some(line) = &crossing.line else { continue };
        for piece in &crossing.pieces {
            kept.insert(piece.as_str(), line);
        }
    }
    let mut fits = Vec::new();
    for i in 0..g.stretches.len() {
        let Some(s) = g.stretches.get(i) else {
            continue;
        };
        if !s.bridge || s.tunnel || s.bridge_kind.is_some() || all_of(&s.id, &members, dry) {
            continue;
        }
        // a railway that the road crosses at one height beyond an end: the bridge ends clear of its block (R62)
        let (given, limit) = clear_of_level_rails(&mut g, i, rails, water);
        let Some(s) = g.stretches.get(i) else {
            continue;
        };
        let length = polyline_length(&s.points);
        let length = if length.is_finite() { length } else { f64::NAN };
        let own_turn = line_turn(&s.points);
        let (before, after) = ends_of(&g, i);
        // how far a panel grid may be lengthened into the road beside the bridge, and how far a model may grow:
        // only a model keeps a junction's area free at its far end
        let reach = (
            capped(reach_of(&before), limit.0),
            capped(reach_of(&after), limit.1),
        );
        let room = (
            capped(model_room_of(&before), limit.0),
            capped(model_room_of(&after), limit.1),
        );
        let room_end = (why_of(&before), why_of(&after));
        let (line, offset) = site_line(&g, i, (&before, &after), room);
        let beside = |along: f64, across: f64| ground_beside(&line, offset, along, across, ground);
        let mut below = roads_below(&g, i);
        below.extend(rails_below(&s.points, rails));
        let others = roads_beside(&g, i, (&before, &after), &below, &line, ground);
        let under = water_under(&s.points, length, water);
        let site = BridgeSite {
            length,
            family: s.family,
            added: spans_any(&s.id, &members, spanned),
            room,
            at_bridge_node: room_end.0 == RoomEnd::BridgeNode || room_end.1 == RoomEnd::BridgeNode,
            points: &s.points,
            line: &line,
            line_offset: offset,
            crossings: if spans_any(&s.id, &members, spanned) {
                vec![(0.0, length)]
            } else {
                water_crossings(&s.points, length, water)
            },
            waters: under.0,
            in_water_area: under.1,
            ground: &beside,
            below,
            others,
            reach,
        };
        let at = point_at(&s.points, length / 2.0).unwrap_or_default();
        let (id, family) = (s.id.clone(), s.family);
        // the bridge's own line before any growth, and the original ground at its two ends: the line its road and
        // the ends of its deck are held to (see `BridgeLine`)
        let own_points = s.points.clone();
        let mut choice = choose(&site);
        if given.0 > EPS_M || given.1 > EPS_M {
            choice
                .fallback
                .push(Fallback::ClearOfLevelCrossing { by: given });
        }
        // a model grows, and so does a panel grid over a road below (see `choose`); a fill and a grid elsewhere
        // have no growth
        // whatever `choose` says, a part never reaches closer than GROW_KEEP_M to the road's end: a model keeps a
        // junction's area free through its own room (`site.room`), a grid does not grow that far
        choice.grown = (choice.grown.0.min(reach.0), choice.grown.1.min(reach.1));
        let turn = |end: &Result<End, RoomEnd>, d: f64| {
            end.as_ref().map_or(0.0, |e| turn_over(&e.turns, d))
        };
        let turn_deg = (turn(&before, choice.grown.0), turn(&after, choice.grown.1));
        if let Ok(end) = &before {
            grow_into(&mut g, i, true, end.stretch, choice.grown.0);
        }
        if let Ok(end) = &after {
            grow_into(&mut g, i, false, end.stretch, choice.grown.1);
        }
        if let Some(s) = g.stretches.get_mut(i) {
            // a panel grid, a model and a chain along a curve are bridges; a fill and an embankment are plain road
            s.bridge = has_part(&choice.kind);
            // a short model lies this far from the stretch's start (growth is already in the stretch)
            s.bridge_offset = (-choice.grown.0).max(0.0);
            s.bridge_kind = Some(choice.kind.clone());
        }
        let lead = leads(&mut g, i, &choice);
        // the ground at the bridge's two ends, before any growth: what its line runs between. A piece of a levelled
        // crossing whose bridge keeps its height is held to the line of the whole bridge instead, whose height the
        // ground at its own end at the crossing is not.
        let (points, heights) = kept.get(id.as_str()).map_or_else(
            || (own_points, (beside(0.0, 0.0), beside(length, 0.0))),
            |whole| (whole.points.clone(), whole.heights),
        );
        let line = bridge_line(choice.on_embankment, points, heights, &id);
        g.crossings = crossings_of(&g.stretches);
        let stretches = members
            .iter()
            .find(|(m, _)| *m == id)
            .map_or_else(|| vec![id.clone()], |(_, ids)| ids.clone());
        let added = spans_any(&id, &members, spanned);
        fits.push(BridgeFit {
            added,
            stretches,
            stretch: id,
            at,
            family,
            length,
            own_turn_deg: own_turn,
            kind: choice.kind,
            part_length: choice.length,
            grown: choice.grown,
            part_start: 0.0 - choice.grown.0,
            lead,
            turn_deg,
            room,
            room_end,
            fallback: choice.fallback,
            slid: choice.slid,
            below: choice.below,
            on_embankment: choice.on_embankment,
            line,
        });
    }
    split_embankment_parts(&mut g, &mut fits);
    (g, fits)
}

/// Whether `kind` is a part of its own (panels, a model or a chain along a curve) and not plain road.
fn has_part(kind: &BridgeKind) -> bool {
    matches!(
        kind,
        BridgeKind::Panels { .. } | BridgeKind::Model { .. } | BridgeKind::Curve { .. }
    )
}

/// What is done at each end of the bridge `i` so that the road beyond meets its deck on the deck's axis: nothing for
/// plain road (a fill and an embankment), which has no deck to meet.
fn leads(g: &mut RoadGraph, i: usize, choice: &Choice) -> (Lead, Lead) {
    if matches!(
        choice.kind,
        BridgeKind::Fill | BridgeKind::Embankment | BridgeKind::Culvert { .. }
    ) {
        return (Lead::Unbuilt, Lead::Unbuilt);
    }
    // a grid has as many steps, a chain as many models: the deck's end heading is that of its last one
    let steps = match &choice.kind {
        BridgeKind::Panels { count, .. } | BridgeKind::Curve { count, .. } => *count,
        _ => 1,
    };
    let ends = ends_of(g, i);
    (
        lead_in(g, i, true, &ends.0, steps, choice.lead_radius),
        lead_in(g, i, false, &ends.1, steps, choice.lead_radius),
    )
}

/// The [`BridgeLine`] of a bridge `points` long whose road is an embankment, for the stretch `id`: `None` for a
/// bridge that is not on an embankment, for one of no length and for one whose ends have no ground data (there is no
/// line to be held to then).
fn bridge_line(
    on_embankment: bool,
    points: Vec<(f64, f64)>,
    heights: (f64, f64),
    id: &str,
) -> Option<BridgeLine> {
    let length = polyline_length(&points);
    (on_embankment
        && length.is_finite()
        && length > EPS_M
        && heights.0.is_finite()
        && heights.1.is_finite())
    .then(|| BridgeLine {
        points,
        heights,
        stretches: std::collections::BTreeSet::from([id.to_string()]),
    })
}

/// Splits every bridge on an embankment with a part over what passes underneath (a [`BridgeKind::Model`] or a
/// [`BridgeKind::Curve`] whose [`BridgeFit::on_embankment`] is set) at the ends of its part, in the stretch's own
/// stored direction: `<id>/before` (road, `bridge = false`, [`BridgeKind::Embankment`]), `<id>` (the part, from its
/// own start) and `<id>/after` (road, like `before`). A part of no length is dropped, and the ids are only those the
/// bridge ends up as.
///
/// The bridge's own stretch keeps its id (so the report, the bridge replacements of `edits/objects.toml` and the
/// placement find the part), and the new ends are nodes above all others, in the order of the bridges. The road
/// pieces carry the embankment mark so that the height solve holds them to the [`BridgeLine`], and the dips stage
/// then fills the ground up to them like any road.
fn split_embankment_parts(g: &mut RoadGraph, fits: &mut [BridgeFit]) {
    for fit in fits.iter_mut() {
        if !(fit.on_embankment
            && matches!(
                fit.kind,
                BridgeKind::Model { .. } | BridgeKind::Curve { .. }
            ))
        {
            continue;
        }
        let Some(i) = g.stretches.iter().position(|s| s.id == fit.stretch) else {
            continue;
        };
        let Some(bridge) = g.stretches.get(i).cloned() else {
            continue;
        };
        let total = polyline_length(&bridge.points);
        let from = bridge.bridge_offset;
        if !(total.is_finite() && total > EPS_M && from.is_finite() && fit.part_length.is_finite())
        {
            continue;
        }
        let from = from.clamp(0.0, total);
        let to = (from + fit.part_length).clamp(0.0, total);
        // a part that is the whole stretch is no split
        if from <= EPS_M && total - to <= EPS_M {
            continue;
        }
        let mut next = crate::roadnet::first_free_node(g);
        let before = (from > EPS_M).then(|| {
            let node = next;
            next = next.saturating_add(1);
            Stretch {
                id: format!("{}/before", bridge.id),
                points: slice_points(&bridge.points, 0.0, from),
                start: bridge.start,
                end: node,
                bridge: false,
                bridge_kind: Some(BridgeKind::Embankment),
                bridge_offset: 0.0,
                ..bridge.clone()
            }
            .rescaled(total)
        });
        let after = (total - to > EPS_M).then(|| {
            let node = next;
            next = next.saturating_add(1);
            Stretch {
                id: format!("{}/after", bridge.id),
                points: slice_points(&bridge.points, to, total),
                start: node,
                end: bridge.end,
                bridge: false,
                bridge_kind: Some(BridgeKind::Embankment),
                bridge_offset: 0.0,
                ..bridge.clone()
            }
            .rescaled(total)
        });
        let part = Stretch {
            points: slice_points(&bridge.points, from, to),
            start: before.as_ref().map_or(bridge.start, |b| b.end),
            end: after.as_ref().map_or(bridge.end, |a| a.start),
            bridge_offset: 0.0,
            ..bridge.clone()
        }
        .rescaled(total);
        let mut ids = std::collections::BTreeSet::from([bridge.id.clone()]);
        if let Some(s) = g.stretches.get_mut(i) {
            *s = part;
        }
        if let Some(before) = before {
            ids.insert(before.id.clone());
            g.stretches.push(before);
        }
        if let Some(after) = after {
            ids.insert(after.id.clone());
            g.stretches.push(after);
        }
        if let Some(line) = &mut fit.line {
            line.stretches = ids;
        }
    }
    g.stretches.sort_by(|a, b| a.id.cmp(&b.id));
    g.crossings = crossings_of(&g.stretches);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_joined_bridge_is_small_if_all_its_parts_of_the_family_it_takes_are() {
        use crate::features::{Feature, FeatureKind, Oneway, Source};
        use crate::roadnet::build_graph;

        let joined = |second: (Family, bool)| {
            // the second way is on another layer, so that the graph keeps the two apart
            let road =
                |way: i64, from: f64, nodes: &[i64], layer: i8, (family, small_street)| Feature {
                    id: format!("osm/way/{way}/0"),
                    way_id: way,
                    source: Source::Osm,
                    kind: FeatureKind::Road {
                        service: false,
                        family,
                        drivable: true,
                        bridge: true,
                        tunnel: false,
                        roundabout: false,
                        layer,
                        use_sidepath: false,
                        oneway: Oneway::No,
                        paving: None,
                        held: false,
                        plan: false,
                        earthwork: true,
                        link: false,
                        unclassified: false,
                        small_street,
                        look: crate::catalog::RoadLook::Own,
                    },
                    points: vec![(from, 0.0), (from + 10.0, 0.0)],
                    nodes: nodes.to_vec(),
                };
            let graph = build_graph(&[
                road(1, 0.0, &[1, 2], 1, (Family::Asf3, true)),
                road(2, 10.0, &[2, 3], 2, second),
            ]);
            assert_eq!(graph.stretches.len(), 2);
            join(&graph, &[0, 1]).map(|s| s.small_street)
        };
        assert_eq!(joined((Family::Asf3, true)), Some(true));
        assert_eq!(joined((Family::Asf3, false)), Some(false));
        // the first part is as long as the second, so the whole takes its family and only that family is asked
        assert_eq!(joined((Family::Grav, false)), Some(true));
    }

    #[test]
    fn a_limit_caps_a_room_but_keeps_a_nan_one() {
        // no limit (no level crossing near the end): the room as it was, also a NaN one from a non-finite line
        assert!((capped(12.5, f64::INFINITY) - 12.5).abs() < 1e-12);
        assert!(capped(f64::NAN, f64::INFINITY).is_nan());
        assert!(capped(f64::NAN, 3.0).is_nan());
        assert!((capped(12.5, 3.0) - 3.0).abs() < 1e-12);
        assert!((capped(f64::INFINITY, 3.0) - 3.0).abs() < 1e-12);
    }

    #[test]
    fn a_point_is_measured_along_the_deck_and_to_its_left() {
        let (a, u) = ((10.0, 5.0), (1.0, 0.0));
        let (along, across) = along_across((14.0, 8.0), a, u);
        assert!((along - 4.0).abs() < 1e-12 && (across - 3.0).abs() < 1e-12);
    }

    /// A road beside the bridge with the stretch id `id`, its `points` all at the same ground `height`.
    fn beside(id: &str, points: &[(f64, f64)], height: f64) -> NearRoad {
        NearRoad {
            id: id.to_string(),
            points: points.to_vec(),
            heights: vec![height; points.len()],
            family: Family::Asf3,
        }
    }

    #[test]
    fn a_road_beside_a_sloped_deck_is_clear_at_its_own_station() {
        // a 25 m bridge far out on the map (x around 1700, y around 6700), its deck falling half a metre from
        // its start to its end: the deck is at 10.26 m in its middle
        let line = [(1700.0, 6700.0), (1725.0, 6700.0)];
        let (start, part, deck) = (0.0, 25.0, (10.5, 10.0));
        let flat = |_: f64, _: f64| 0.0;
        let catalog = crate::catalog::testing::synthetic_catalog();
        let model = catalog
            .bridges()
            .iter()
            .find(|m| m.model.contains("bridge_metal_25"))
            .expect("the synthetic catalog has a 25 m bridge");
        let site = |others: Vec<NearRoad>| BridgeSite {
            length: part,
            family: Family::Asf3,
            room: (0.0, 0.0),
            added: false,
            at_bridge_node: false,
            points: &line,
            line: &[],
            line_offset: 0.0,
            crossings: Vec::new(),
            waters: Vec::new(),
            in_water_area: false,
            ground: &flat,
            below: Vec::new(),
            others,
            reach: (0.0, 0.0),
        };
        // a road coming down beside the bridge into its footprint, its ground at the deck's level there
        let segment = [(1712.0, 6720.0), (1712.0, 6670.0)];
        let at_level = site(vec![beside("1:1-2", &segment, 10.26)]);
        let clear = deck_clear(&catalog, &at_level, model, start, part, deck);
        assert!(clear.is_none(), "{clear:?}");
        // the same road's ground a metre above the deck's: it keeps a model off the bridge
        let a_metre_above = site(vec![beside("1:1-2", &segment, 11.26)]);
        let found = deck_clear(&catalog, &a_metre_above, model, start, part, deck);
        let (above, road) = found.expect("a road a metre above the deck keeps a model off it");
        assert!((above - 1.0).abs() < 0.05, "{above}");
        assert_eq!(road.id, "1:1-2");
        // a road of one point over the deck is measured at its own station too
        let point = [(1712.0, 6700.0)];
        for (height, want) in [(10.26, None), (11.26, Some(1.0))] {
            let one = site(vec![beside("2:3-4", &point, height)]);
            let clear = deck_clear(&catalog, &one, model, start, part, deck);
            match want {
                None => assert!(clear.is_none(), "{clear:?}"),
                Some(above) => {
                    let (got, _) =
                        clear.expect("a road a metre above the deck keeps a model off it");
                    assert!((got - above).abs() < 0.05, "{got}");
                }
            }
        }
    }

    #[test]
    fn a_road_enters_the_deck_only_where_it_is_over_it() {
        // a 25 m deck, 9.5 m to either side of its axis
        let (length, half) = (25.0, 9.5);
        let over = |p0: (f64, f64), p1: (f64, f64)| enters_deck(p0, p1, length, half).is_some();
        // square across the middle, and along it just inside and just outside
        assert!(over((12.0, -20.0), (12.0, 20.0)));
        assert!(over((1.0, 9.0), (24.0, 9.0)));
        assert!(!over((1.0, 12.0), (24.0, 12.0)));
        // across the deck's end, and past it: the ends are soft by DECK_CLEAR_M
        assert!(!over((25.0, -20.0), (25.0, 20.0)));
        assert!(!over((30.0, -20.0), (30.0, 20.0)));
        // a single point over the deck, and one beside it
        assert!(over((5.0, 1.0), (5.0, 1.0)));
        assert!(!over((5.0, 12.0), (5.0, 12.0)));
        // along one of its sides
        assert!(!over((1.0, 9.5), (24.0, 9.5)));
        // numbers that are not numbers enter nothing
        assert!(!over((f64::NAN, 0.0), (5.0, 0.0)));
        assert!(!over((0.0, 0.0), (f64::INFINITY, 0.0)));
        // where it comes in, as the share of the segment that is over the deck: a road square across the middle
        // enters it where it crosses the footprint's side, 10.5 m of 40 m from its start, and one running along the
        // deck's axis where it crosses the soft end, a metre of 25 m from its start
        let at = |p0: (f64, f64), p1: (f64, f64)| enters_deck(p0, p1, length, half);
        assert!(
            at((12.0, -20.0), (12.0, 20.0)).is_some_and(|l| (l - 0.2625).abs() < 1e-12),
            "{:?}",
            at((12.0, -20.0), (12.0, 20.0))
        );
        assert!(
            at((0.0, 0.0), (25.0, 0.0)).is_some_and(|l| (l - 0.04).abs() < 1e-12),
            "{:?}",
            at((0.0, 0.0), (25.0, 0.0))
        );
        // a point over the deck is over it from its own start
        assert_eq!(at((5.0, 1.0), (5.0, 1.0)), Some(0.0));
    }

    #[test]
    fn a_part_takes_the_missing_length_evenly_or_from_the_side_with_room() {
        assert_eq!(place(10.0, 6.0, (5.0, 5.0)), Some((2.0, 2.0)));
        assert_eq!(place(10.0, 6.0, (0.5, 5.0)), Some((0.5, 3.5)));
        assert_eq!(place(10.0, 6.0, (5.0, 1.0)), Some((3.0, 1.0)));
        assert_eq!(place(10.0, 6.0, (1.0, 1.0)), None);
        assert_eq!(place(4.0, 6.0, (0.0, 0.0)), Some((-1.0, -1.0)));
        assert_eq!(place(f64::NAN, 6.0, (1.0, 1.0)), None);
    }

    #[test]
    fn the_ground_beside_a_line_is_to_its_left() {
        // a line running east: left is north
        let line = [(0.0, 0.0), (10.0, 0.0)];
        let north = |p: (f64, f64)| p.1;
        assert!((ground_beside(&line, 0.0, 5.0, 2.0, &north) - 2.0).abs() < 1e-9);
        assert!((ground_beside(&line, 0.0, 5.0, -3.0, &north) + 3.0).abs() < 1e-9);
        assert!(ground_beside(&[], 0.0, 5.0, 2.0, &north).is_nan());
        // a line of one point: no direction, the point itself
        assert!((ground_beside(&[(1.0, 4.0)], 0.0, 0.0, 2.0, &north) - 4.0).abs() < 1e-9);
    }

    #[test]
    fn samples_cover_a_post_and_are_bounded() {
        assert_eq!(samples(0.0, 2.5), vec![0.0, 2.5, 1.0, 2.0]);
        assert_eq!(samples(1.0, 1.0), vec![1.0, 1.0]);
        assert_eq!(samples(0.0, 1e9).len(), MAX_POST_SAMPLES);
        assert!((turn_over(&[(2.0, 1.0), (4.0, 3.0)], 3.0) - 3.0).abs() < 1e-12);
        assert!(turn_over(&[(2.0, 1.0)], 0.0).abs() < 1e-12);
        assert!((line_turn(&[(0.0, 0.0), (1.0, 0.0), (2.0, 1.0)]) - 45.0).abs() < 1e-9);
    }

    #[test]
    fn turns_are_measured_the_short_way_round() {
        assert!((turn_deg(0.0, 0.1_f64.to_radians()) - 0.1).abs() < 1e-9);
        assert!((turn_deg(3.1, -3.1) - (TAU - 6.2).to_degrees()).abs() < 1e-9);
        assert!((turn_deg(0.0, PI) - 180.0).abs() < 1e-9);
        assert_eq!(heading((0.0, 0.0), (0.0, 0.0)), None);
        assert_eq!(heading((0.0, 0.0), (f64::NAN, 1.0)), None);
    }

    #[test]
    fn whole_numbers_are_bounded() {
        assert_eq!(whole(3.0), Some(3));
        assert_eq!(whole(-1.0), None);
        assert_eq!(whole(f64::NAN), None);
        assert_eq!(whole(1e9), None);
        assert!(times(usize::MAX).is_infinite());
    }

    /// A water line from `(x, -10)` to `(x, 10)`: square across the line `(0, 0)..(40, 0)` at `x`.
    fn across(x: f64, kind: crate::features::WaterKind) -> crate::features::WaterLine {
        crate::features::WaterLine {
            way: 0,
            points: vec![(x, -10.0), (x, 10.0)],
            kind,
            width_m: None,
            intermittent: false,
        }
    }

    fn no_area(_: (f64, f64)) -> bool {
        false
    }

    /// The water of `lines` on a map with no water area.
    fn water_of(lines: &[crate::features::WaterLine]) -> BridgeWater<'_> {
        BridgeWater {
            lines,
            in_water: &no_area,
            upper: &[],
        }
    }

    #[test]
    fn water_crossings_are_clamped_and_joined() {
        let line = [(0.0, 0.0), (40.0, 0.0)];
        // a stream 0.2 m from the start: its half width and the margin reach past the start, where the crossing ends
        let near = [across(0.2, crate::features::WaterKind::Stream)];
        assert_eq!(
            water_crossings(&line, 40.0, &water_of(&near)),
            vec![(0.0, 2.2)]
        );
        // two streams under one bridge are one interval, from the first start to the last end
        let two = [
            across(10.0, crate::features::WaterKind::Stream),
            across(30.0, crate::features::WaterKind::Canal),
        ];
        assert_eq!(
            water_crossings(&line, 40.0, &water_of(&two)),
            vec![(8.0, 34.0)]
        );
        // a water line along the bridge is no crossing, and neither is one beside it
        let along = [crate::features::WaterLine {
            way: 0,
            points: vec![(0.0, 0.0), (40.0, 0.0)],
            kind: crate::features::WaterKind::River,
            width_m: None,
            intermittent: false,
        }];
        assert_eq!(water_crossings(&line, 40.0, &water_of(&along)), Vec::new());
        assert_eq!(water_crossings(&line, 40.0, &water_of(&[])), Vec::new());
        // a water area from the first to the last sample in it, with the margin
        let area = |p: (f64, f64)| (12.0..=20.0).contains(&p.0);
        let wet = BridgeWater {
            lines: &[],
            in_water: &area,
            upper: &[],
        };
        assert_eq!(water_crossings(&line, 40.0, &wet), vec![(11.0, 21.0)]);
        // a bridge with no length has no crossing, and nothing is not a number
        assert_eq!(water_crossings(&line, 0.0, &water_of(&near)), Vec::new());
        assert_eq!(water_crossings(&[], f64::NAN, &water_of(&near)), Vec::new());
    }

    /// A plain road of `family` through `nodes`.
    fn plain(
        way: i64,
        family: Family,
        nodes: &[i64],
        points: &[(f64, f64)],
    ) -> crate::features::Feature {
        crate::features::Feature {
            id: format!("osm/way/{way}/0"),
            way_id: way,
            source: crate::features::Source::Osm,
            kind: crate::features::FeatureKind::Road {
                service: false,
                family,
                drivable: true,
                bridge: false,
                tunnel: false,
                roundabout: false,
                layer: 0,
                use_sidepath: false,
                oneway: crate::features::Oneway::No,
                paving: None,
                held: false,
                plan: false,
                earthwork: true,
                link: false,
                unclassified: false,
                small_street: false,
                look: crate::catalog::RoadLook::Own,
            },
            points: points.to_vec(),
            nodes: nodes.to_vec(),
        }
    }

    /// A bridge of 20 m along y = 0 from x = 0, with `before` and `after` metres of plain road on either side of it.
    /// The road before it ends at a dead end, the road after it at a node where two arms meet it too if `junction`,
    /// else at a dead end. Every road is of `family`.
    fn bridge_between(
        before: f64,
        after: f64,
        junction: bool,
        family: Family,
    ) -> Vec<crate::features::Feature> {
        let mut features = vec![
            plain(1, family, &[1, 2], &[(-before, 0.0), (0.0, 0.0)]),
            plain(2, family, &[2, 3], &[(0.0, 0.0), (20.0, 0.0)]),
            plain(3, family, &[3, 4], &[(20.0, 0.0), (20.0 + after, 0.0)]),
        ];
        if let Some(bridge) = features.get_mut(1) {
            bridge.kind = crate::features::FeatureKind::Road {
                service: false,
                family,
                drivable: true,
                bridge: true,
                tunnel: false,
                roundabout: false,
                layer: 1,
                use_sidepath: false,
                oneway: crate::features::Oneway::No,
                paving: None,
                held: false,
                plan: false,
                earthwork: true,
                link: false,
                unclassified: false,
                small_street: false,
                look: crate::catalog::RoadLook::Own,
            };
        }
        if junction {
            let end = 20.0 + after;
            for (way, y) in [(11, 50.0), (12, -50.0)] {
                features.push(plain(way, family, &[4, way], &[(end, 0.0), (end, y)]));
            }
        }
        features
    }

    #[test]
    fn a_model_keeps_a_junctions_area_free_where_the_road_it_grows_into_ends_there() {
        // a 7.3 m road on either side; the one after the bridge ends at a junction of three stretches, the one
        // before it at a dead end. The junction keeps its hold (4 m) plus half the widest piece there (3.5 m of an
        // Asf3 road): 7.3 - 1 - 7.5 leaves nothing
        let g = crate::roadnet::build_graph(&bridge_between(7.3, 7.3, true, Family::Asf3));
        let bridge = g.stretches.iter().position(|s| s.bridge).unwrap();
        let (before, after) = ends_of(&g, bridge);
        assert!(
            (model_room_of(&before) - 6.3).abs() < 1e-9,
            "{}",
            model_room_of(&before)
        );
        assert!(
            model_room_of(&after).abs() < 1e-9,
            "{}",
            model_room_of(&after)
        );
        // a panel grid over a road below is lengthened into the same road as before, whatever junction it ends at:
        // the neighbour less the metre a grown part keeps
        assert!(
            (reach_of(&before) - 6.3).abs() < 1e-9,
            "{}",
            reach_of(&before)
        );
        assert!(
            (reach_of(&after) - 6.3).abs() < 1e-9,
            "{}",
            reach_of(&after)
        );
        // the same road ending at a dead end keeps the metre it kept before
        let dead = crate::roadnet::build_graph(&bridge_between(7.3, 7.3, false, Family::Asf3));
        let bridge = dead.stretches.iter().position(|s| s.bridge).unwrap();
        let (_, after) = ends_of(&dead, bridge);
        assert!(
            (model_room_of(&after) - 6.3).abs() < 1e-9,
            "{}",
            model_room_of(&after)
        );
        assert!(
            (reach_of(&after) - 6.3).abs() < 1e-9,
            "{}",
            reach_of(&after)
        );
        // the formula is not just a clamp: a 30 m road at the junction keeps 30 - 1 - 7.5 for a model and 30 - 1
        // for a grid
        let long = crate::roadnet::build_graph(&bridge_between(7.3, 30.0, true, Family::Asf3));
        let bridge = long.stretches.iter().position(|s| s.bridge).unwrap();
        let (_, after) = ends_of(&long, bridge);
        assert!(
            (model_room_of(&after) - 21.5).abs() < 1e-9,
            "{}",
            model_room_of(&after)
        );
        assert!(
            (reach_of(&after) - 29.0).abs() < 1e-9,
            "{}",
            reach_of(&after)
        );
        // the room a dip span may reach into the same road does not change
        assert!((room_of(&after) - 29.0).abs() < 1e-9, "{}", room_of(&after));
    }
}
