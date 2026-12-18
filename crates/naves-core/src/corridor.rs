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
mod measure;
mod solve;

use serde::{Deserialize, Serialize};

pub use crate::railclear::STEP_M;
pub use bank::{
    BANK_TIE_CONFLICT, BankExcess, BankTie, TIE_SNAP_M, TIE_STEP_M, TieEnd, bank_ties, road_sided,
    slope_strips, snap_to, tie_conflict_message,
};
pub use measure::{END_CONTACT_M, Ground, Run, conflicts, crossings, neighbours};
pub use solve::{CorridorError, Params, ROOM_SLACK_M, Solution, TAPER_M, solve};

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

/// The most the room between two members grows for the height difference of their surfaces, in metres (spec 4.2): beyond it
/// the ground between them is shaped to one slope where that is cheap and the heights are brought together where it is not
/// (spec 6).
pub const SLOPE_ROOM_MAX_M: f64 = 6.0;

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
    OnlyAccess,
    /// No line the railway fit can take: the move breaks the tightest arc or the grade change of the set.
    RailFitBreaks,
    /// The platform of a station ([`Extra`]): the room it needs cannot be made on its side.
    Platform,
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
        }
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
/// at [`SLOPE_ROOM_MAX_M`].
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
    let (side_a, side_b) = if b_is_left_of_a {
        (Side::Left, Side::Right)
    } else {
        (Side::Right, Side::Left)
    };
    a.half_at(along_a, side_a)
        + length_m(a.margin_m)
        + length_m(b.margin_m)
        + b.half_at(along_b, side_b)
        + slope_room(a, b, dz)
}

/// The width of the ground between two neighbours takes where their surfaces stand `dz` apart, in metres (spec 4.2): the
/// height difference over the slope that sets it, and no more than [`SLOPE_ROOM_MAX_M`].
fn slope_room(a: &Member, b: &Member, dz: f64) -> f64 {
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
        Some(slope) if slope.is_finite() && slope > 0.0 => (dz.abs() / slope).min(SLOPE_ROOM_MAX_M),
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
