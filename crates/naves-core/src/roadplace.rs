// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Places the whole road network: the chains of through roads in rank order, junction pieces where side
//! roads meet them, side roads that start at the junction's ports, end caps at dead ends.
//!
//! The solve is hierarchical rather than joint: a through road is fitted first and decides where a
//! junction sits; a side road then starts at a port of that junction and is closed against whatever else
//! is already fixed. A road that is edited therefore cannot move one that was placed before it.
//!
//! Heading and coordinate conventions are those of [`crate::roadfit`].

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

use crate::bridgekind::BridgeKind;
use crate::catalog::{BridgeModel, Family, Junction, PieceCatalog, PieceKind, Port, RoadPiece};
use crate::overlay_end::{
    CapShape, EndUnder, MIN_UNDER_M, SHOWS_TOLERATED_M, best_cap_depth, best_line_depth, cap_along,
    cap_fits, cap_miss, cap_short, default_depth, exposure, exposure_cap, fit_depths,
    meeting_angle_deg, shortfall,
};
use crate::roadfit::{
    EndGoal, FitError, FitPiece, GAP_CLOSED_M, GAP_TOLERATED_M, KINK_TOLERATED_DEG, Pose, fit_line,
};
use crate::roadnet::{
    Chain, JunctionAngles, Ring, RoadGraph, Stretch, T_BEND_REACH_M, chains_with, junction_angles,
    overlay_rank, rings, slice_points,
};

/// The file name of a model path, with its extension (`kr_t_city_city.p3d`).
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Two junctions on one road must be at least this far apart (the length of a junction piece).
/// A road that meets a bridge's end turned away from the deck's heading by more than this, in degrees, is a kink
/// (a finding) even where its position is right.
pub const HEADING_MISS_DEG: f64 = 5.0;
/// The least distance between two junctions on one road: the length of a junction piece (its ports lie half of it from the
/// centre).
pub(crate) const JUNCTION_SPACING_M: f64 = 12.5;
/// A junction piece has to sit this close to the crossing it replaces.
const JUNCTION_TOLERANCE_M: f64 = 3.0;
/// The steps in which a junction is tried along its through road when a road cannot close against it.
pub const JUNCTION_SHIFT_STEP_M: f64 = 6.25;
/// The furthest a junction is moved from its crossing.
pub const JUNCTION_SHIFT_MAX_M: f64 = 25.0;
/// The number of steps up to [`JUNCTION_SHIFT_MAX_M`] on each side.
const JUNCTION_SHIFT_STEPS: u32 = 4;
/// The centre line of the road an end lies under is taken this far from the crossing along each of its arms.
const TOP_REACH_M: f64 = 20.0;
/// Where roads meet without a junction piece, the surface of the lower road is this far below the surface of
/// the higher road, so that the two do not flicker where they overlap.
pub const OVERLAY_DROP_M: f64 = 0.05;
/// A deck slides this far along its line, at most [`BRIDGE_SLIDE_STEPS`] times each way, to let the road close on it.
const BRIDGE_SLIDE_STEP_M: f64 = 0.25;
/// The furthest a bridge model is turned about an end that something fixed, towards the straight line of its
/// bridge: a port the road starts at, or the port a run ends at.
pub const BRIDGE_PIVOT_MAX_DEG: f64 = 10.0;
/// A deck whose end lies further than this from the start of its line is not pinned by the road there: it is
/// [`JUNCTION_TOLERANCE_M`] that says how far a junction piece may lie from its crossing.
const BRIDGE_PIN_MAX_M: f64 = 3.0;
/// See [`BRIDGE_SLIDE_STEP_M`]: 2.5 m each way at most, a tenth of a bridge model. The line puts the deck's ends on
/// the banks; a deck slid by metres has one end over the gap and the other on the ground beyond (research 9.6).
const BRIDGE_SLIDE_STEPS: u32 = 10;
/// A deck is laid on its chord only if the road, fitted to the deck's own place, arrives within this of the
/// chord's heading: the arcs leave a degree or two, a larger error is a road that turns into the bridge (a span
/// on a curve), and forcing it onto the chord puts a tight turn right before the deck (research 9.6).
const BRIDGE_TURN_MAX_DEG: f64 = 2.5;
/// A bridge model shorter than this is not used: a length near zero would ask for endless pieces.
pub const MIN_BRIDGE_M: f64 = 1.0;
/// A bridge model may be this much narrower than the piece of its road, in metres; wider is always fine. Bridges
/// are never scaled.
pub const BRIDGE_NARROWER_M: f64 = 1.0;
/// Which bridge model serves which roads, by the model's file name: the one table to change.
pub const BRIDGE_MODELS: [(&str, &[Family]); 5] = [
    ("bridge_wood2", &[Family::Grav, Family::Mud]),
    ("bridge_wood_25", &[Family::Grav, Family::Mud]),
    ("bridge_concrete3", &[Family::Asf3]),
    ("bridge_metal_25", &[Family::Asf1, Family::City]),
    ("bridge_stone_25", &[Family::Asf2, Family::Asf3]),
];

/// The file name of a model path, lower case, without folder and extension.
pub(crate) fn model_name(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.strip_suffix(".p3d")
        .unwrap_or(name)
        .to_ascii_lowercase()
}

/// Every bridge model for a road of `family`: the models [`BRIDGE_MODELS`] names for it whose deck is at most
/// [`BRIDGE_NARROWER_M`] narrower than the family's piece (wider is always fine), shortest first, then by
/// model path. Never scaled. A model whose length is not finite or below [`MIN_BRIDGE_M`], or whose width is
/// not finite or not positive, is never offered (the catalog is untrusted); a road width that is not finite
/// counts as 0.
#[must_use]
pub fn bridge_for(catalog: &PieceCatalog, family: Family) -> Vec<&BridgeModel> {
    let width = catalog
        .pieces(family)
        .first()
        .map_or(0.0, |p| p.width)
        .max(0.0);
    let width = if width.is_finite() { width } else { 0.0 };
    let mut fitting: Vec<&BridgeModel> = catalog
        .bridges()
        .iter()
        .filter(|b| {
            let name = model_name(&b.model);
            BRIDGE_MODELS
                .iter()
                .any(|(model, families)| *model == name && families.contains(&family))
        })
        .filter(|b| {
            b.length.is_finite() && b.length >= MIN_BRIDGE_M && b.width.is_finite() && b.width > 0.0
        })
        .filter(|b| b.width + BRIDGE_NARROWER_M + 1e-6 >= width)
        .collect();
    fitting.sort_by(|a, b| a.length.total_cmp(&b.length).then(a.model.cmp(&b.model)));
    fitting
}

/// The longest model of [`bridge_for`] (the first in model order among equals): what a bridge over a dip gets
/// (an OpenStreetMap bridge gets the model [`crate::bridgekind::fit_bridges`] chose, see [`bridge_model`]).
#[must_use]
pub fn longest_bridge(catalog: &PieceCatalog, family: Family) -> Option<&BridgeModel> {
    bridge_for(catalog, family)
        .into_iter()
        .reduce(|best, b| if b.length > best.length { b } else { best })
}

/// The bridge model laid on bridge stretch `stretch`: the model its [`Stretch::bridge_kind`] names (a model, or
/// one of the chords of a chain along a curve), else (a bridge over a dip, or a stretch whose bridges were not
/// fitted) [`longest_bridge`]. `None` where the catalog has no such model.
#[must_use]
pub fn bridge_model<'a>(catalog: &'a PieceCatalog, stretch: &Stretch) -> Option<&'a BridgeModel> {
    match &stretch.bridge_kind {
        Some(BridgeKind::Model { model, .. } | BridgeKind::Curve { model, .. }) => {
            catalog.bridges().iter().find(|b| &b.model == model)
        }
        _ => longest_bridge(catalog, stretch.family),
    }
}

/// The identity of a placed object along a stretch: it does not change with the direction a chain is
/// walked, nor with the other roads.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slot {
    /// The stretch id, or `<lower id>|<higher id>` for a junction between two stretches.
    pub stretch: String,
    /// The position along the stretch in its stored direction; `u32::MAX` and `u32::MAX - 1` are the end
    /// caps at its stored end and start.
    pub index: u32,
}

/// What a placed object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacedKind {
    /// A straight or an arc.
    Piece,
    /// A T or X junction.
    Junction,
    /// A bridge model.
    Bridge,
    /// A dead end.
    EndCap,
}

/// One object of the network.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedRoad {
    /// Its identity.
    pub slot: Slot,
    /// What it is.
    pub kind: PlacedKind,
    /// The surface.
    pub family: Family,
    /// Whether a vehicle has to be able to drive it.
    pub drivable: bool,
    /// Model path.
    pub model: String,
    /// Position and rotation of the model's origin.
    pub origin: Pose,
    /// Where the road enters, in the direction of the chain.
    pub start: Pose,
    /// Where the road leaves.
    pub end: Pose,
    /// Width of the road.
    pub width: f64,
    /// Uniform scale of the model: 1 for everything the placement lays except the panels of a bridge.
    pub scale: f64,
    /// How many objects of this model lie side by side across the road, centred on the line: 1, except for a
    /// step of a panel grid (`road.width` is then the grid's width).
    pub abreast: usize,
}

/// A stretch whose fit did not meet what it had to.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadGap {
    /// The stretch id.
    pub stretch: String,
    /// Where it should have met.
    pub at: (f64, f64),
    /// The distance by which it misses.
    pub gap_m: f64,
    /// The heading difference there.
    pub heading_error_deg: f64,
    /// Nothing could be placed on the stretch (its end is free, so it has nothing to miss): `gap_m` is the
    /// length of the part and `at` its start.
    pub nothing_placed: bool,
    /// The road ends under another road and stops short of it: `gap_m` is how far its end lies from the edge of
    /// that road and `at` the end (`heading_error_deg` is 0 then, it means nothing).
    pub short_of_road: bool,
}

/// A place where roads meet without a junction piece and the higher road runs on over the lower one: the
/// lower road ends (or is interrupted) under the higher road's edge, `OVERLAY_DROP_M` below its surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    /// The crossing, in map metres.
    pub at: (f64, f64),
    /// The ids of the stretches of the lower roads that end or are interrupted here.
    pub lower: Vec<String>,
}

/// The end of a road under another one (see [`Overlay`]) that either shows beside the other road or, where the end is
/// an end cap, lies with its opaque edge inside it (see [`crate::overlay_end`]).
#[derive(Debug, Clone, PartialEq)]
pub struct EndShowing {
    /// The stretch whose end it is.
    pub stretch: String,
    /// The end, in map metres.
    pub at: (f64, f64),
    /// How far its corner reaches past the band in which it would be hidden, in metres.
    pub shows_m: f64,
    /// The angle at which the two roads meet there, in degrees (0 to 90).
    pub angle_deg: f64,
}

/// A junction piece that was not used because the roads do not meet the way the piece is built, with what was
/// measured there (see [`crate::roadnet::junction_angles`]): the roads are overlaid instead.
#[derive(Debug, Clone, PartialEq)]
pub struct JunctionRefused {
    /// The crossing, in map metres.
    pub at: (f64, f64),
    /// The piece that was not used, by its file name without the folder (`kr_t_city_city.p3d`).
    pub model: String,
    /// The stretch of the through road before the crossing.
    pub through: String,
    /// The stretches of the side arms, in the order of `angles.arm_deg`.
    pub sides: Vec<String>,
    /// What was measured.
    pub angles: JunctionAngles,
}

/// A short tunnel that a bridge crosses and that is built as an underpass below it (see
/// [`crate::roadnet::open_underpasses`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Underpass {
    /// The stretch of the tunnel, which is an ordinary road below the bridge now.
    pub stretch: String,
    /// The bridge it passes under; empty where the graph has no bridge over it (then it is reported where its own
    /// line starts).
    pub bridge: String,
    /// Where the underpass crosses under the bridge, in map metres: the place the finding names.
    pub at: (f64, f64),
}

/// A road that meets the end of a bridge turned away from the deck's heading, at the deck's port.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadKink {
    /// The id of the bridge stretch.
    pub stretch: String,
    /// The port, in map metres.
    pub at: (f64, f64),
    /// How far the road's heading is from the deck's, in degrees.
    pub heading_error_deg: f64,
}

/// Everything that is placed, and what could not be.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlacedNetwork {
    /// The objects, chain by chain in driving order.
    pub roads: Vec<PlacedRoad>,
    /// Stretches that miss what they had to meet.
    pub gaps: Vec<RoadGap>,
    /// Roads that meet the end of a bridge turned away from its deck (a kink, apart from the position gaps).
    pub kinks: Vec<RoadKink>,
    /// Crossings where roads meet without a junction piece and no road can lie on top of the others (no
    /// through road passes: the roads all end there).
    pub joins_without_junction: Vec<(f64, f64)>,
    /// Crossings where roads meet without a junction piece and the lower roads end under the higher one.
    pub overlays: Vec<Overlay>,
    /// Ends of roads under other roads that no depth hides wholly, by position.
    pub ends_showing: Vec<EndShowing>,
    /// Crossings where the game has a junction piece for the pair of road types but the roads do not meet it the
    /// way it is built: no piece is used and the roads are overlaid as above (see [`JunctionRefused`]).
    pub junctions_refused: Vec<JunctionRefused>,
    /// Tunnel stretches that got no pieces, with their first point.
    pub tunnels_omitted: Vec<(String, (f64, f64))>,
    /// Indices into `roads`, in driving order, one list per placed run of a chain.
    pub chains: Vec<Vec<usize>>,
    /// Things worth knowing that did not stop the placement.
    pub warnings: Vec<String>,
    /// Parts of roads left out because a higher road runs along them (one road drawn twice in the source).
    pub duplicates: Vec<crate::roadnet::DroppedDuplicate>,
    /// Short tunnels that a bridge crosses and that are built as plain roads below it, with the bridge and where
    /// they cross under it (set by the build before the placement, like `duplicates`; see
    /// [`crate::roadnet::open_underpasses`]).
    pub underpasses: Vec<Underpass>,
    /// Bridges that were levelled into a crossing with a road they crossed, with the road and the height they stood
    /// above it (set by the build before the placement, like `duplicates`; see
    /// [`crate::roadnet::level_low_crossings`]).
    pub levelled: Vec<crate::roadnet::Levelled>,
    /// The ramps that the levelled crossings made unnecessary and that were dropped, with the crossing each served (set
    /// by the build before the placement, like `duplicates`; see [`crate::roadnet::drop_levelled_ramps`]).
    pub ramps: Vec<crate::roadnet::RampDropped>,
    /// What the clean-up of the graph did (set by the build after the placement, like `duplicates`).
    pub clean: crate::netclean::CleanReport,
    /// What the smoothing of the graph did (set by the build after the placement, like `duplicates`); `None`
    /// when the stage is off.
    pub smooth: Option<crate::smooth::SmoothReport>,
    /// What road planning did to the graph (set by the build after the placement, like `duplicates`); `None` when
    /// the stage is off.
    pub reroute: Option<crate::reroute::RerouteReport>,
    /// What the lot stage found and decided (set by the build after the placement, like `duplicates`); `None` when
    /// the stage is off.
    pub lots: Option<crate::lot::LotReport>,
    /// What every OpenStreetMap bridge was built from (set by the build after the placement, like
    /// `duplicates`).
    pub bridge_fits: Vec<crate::bridgekind::BridgeFit>,
    /// The roundabouts that are placed as a closed loop (the others, smaller than `ROUNDABOUT_KEEP_M` or than the tightest arc of their
    /// family, are ordinary crossings).
    pub rings: Vec<crate::roadnet::Ring>,
}

/// Why the network could not be placed.
#[derive(Debug, thiserror::Error)]
pub enum PlaceError {
    /// The fit failed for input that cannot be fitted.
    #[error("cannot fit road pieces to stretch {stretch}: {source}")]
    Fit {
        /// The stretch id.
        stretch: String,
        /// Why not.
        source: FitError,
    },
}

/// How far the junctions are moved along their through roads, by the `(chain, link)` of their plan.
type Shifts = BTreeMap<(usize, usize), f64>;

/// A stretch end: the stretch and whether the end is its stored start.
type Arm = (usize, bool);

/// What [`Placer::analyse`] knows about a crossing it is about to plan a junction piece for.
struct Crossing<'a> {
    /// Where the crossing is, in map metres.
    at: (f64, f64),
    /// The heading of the through road at the crossing.
    through_heading: f64,
    /// The arclength of the crossing on the chain's line.
    s_cross: f64,
    /// The chain's line.
    line: &'a Polyline,
    /// The side arms at the crossing, in the order of the stretches they belong to.
    sides: &'a [Arm],
}

/// A junction piece that replaces a crossing of a through road.
struct Plan<'a> {
    chain: usize,
    /// Between link `link` and link `link + 1`.
    link: usize,
    point: (f64, f64),
    junction: Cow<'a, Junction>,
    /// The side arms and whether each leaves to the right of the direction of travel.
    sides: Vec<(Arm, bool)>,
}

/// An X junction turned by 90 degrees: its side ports become the through ports and the other way round.
fn swapped(j: &Junction) -> Junction {
    let turn = |p: &Port| Port {
        heading: wrap(p.heading + PI),
        ..*p
    };
    let mut ports = j.side_ports.iter();
    let (Some(a), Some(b)) = (ports.next(), ports.next()) else {
        return j.clone();
    };
    Junction {
        model: j.model.clone(),
        through: j.side,
        side: j.through,
        start: turn(a),
        end: *b,
        side_ports: vec![turn(&j.start), j.end],
    }
}

fn wrap(a: f64) -> f64 {
    let r = a.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}

fn rotate(dx: f64, dz: f64, theta: f64) -> (f64, f64) {
    let (s, c) = theta.sin_cos();
    (dx * c + dz * s, -dx * s + dz * c)
}

fn pose_of(port: &Port) -> Pose {
    Pose {
        x: port.x,
        y: port.z,
        heading: port.heading,
    }
}

/// Where a model sits: its origin and rotation.
#[derive(Clone, Copy)]
struct Frame {
    origin: Pose,
}

impl Frame {
    /// The frame in which the model port `entry` lies at `at`.
    fn through(entry: &Pose, at: Pose) -> Frame {
        let theta = wrap(at.heading - entry.heading);
        let (dx, dy) = rotate(entry.x, entry.y, theta);
        Frame {
            origin: Pose {
                x: at.x - dx,
                y: at.y - dy,
                heading: theta,
            },
        }
    }

    fn pose(&self, model: &Pose) -> Pose {
        let (dx, dy) = rotate(model.x, model.y, self.origin.heading);
        Pose {
            x: self.origin.x + dx,
            y: self.origin.y + dy,
            heading: wrap(model.heading + self.origin.heading),
        }
    }
}

/// The end cap `cap` placed with its opaque edge at `join`, and where its faded edge lands: `along` is +1 for a cap at
/// the end of a run, whose faded edge goes on ahead, and -1 for one at its start, whose faded edge lies behind it, on
/// the road the run ends under (the catalog's caps run from their opaque edge to their faded one).
fn cap_at(cap: &RoadPiece, join: Pose, along: f64) -> (FitPiece, Pose) {
    let (piece, exit) = if along < 0.0 {
        let back = cap.reversed();
        let exit = pose_of(&back.start);
        (back, exit)
    } else {
        (cap.clone(), pose_of(&cap.end))
    };
    let entry = if along < 0.0 {
        pose_of(&piece.end)
    } else {
        pose_of(&piece.start)
    };
    let frame = Frame::through(&entry, join);
    let placed = FitPiece {
        model: piece.model.clone(),
        origin: frame.origin,
        start: frame.pose(&pose_of(&piece.start)),
        end: frame.pose(&pose_of(&piece.end)),
    };
    (placed, frame.pose(&exit))
}

/// The line of a run of links, with the arclength at which each link starts.
struct Polyline {
    points: Vec<(f64, f64)>,
    cum: Vec<f64>,
    link_start: Vec<f64>,
}

impl Polyline {
    fn total(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    /// The pose on the line at arclength `s`, heading along it.
    fn pose_at(&self, s: f64) -> Pose {
        let s = s.clamp(0.0, self.total());
        for (i, pair) in self.points.windows(2).enumerate() {
            let (Some(&s0), Some(&s1)) = (self.cum.get(i), self.cum.get(i + 1)) else {
                continue;
            };
            let [a, b] = pair else { continue };
            if s <= s1 && s1 > s0 {
                let t = (s - s0) / (s1 - s0);
                return Pose {
                    x: a.0 + t * (b.0 - a.0),
                    y: a.1 + t * (b.1 - a.1),
                    heading: (b.0 - a.0).atan2(b.1 - a.1),
                };
            }
        }
        let last = self.points.last().copied().unwrap_or_default();
        Pose {
            x: last.0,
            y: last.1,
            heading: 0.0,
        }
    }

    /// The part between two arclengths.
    fn slice(&self, from: f64, to: f64) -> Vec<(f64, f64)> {
        let (from, to) = (from.max(0.0), to.min(self.total()));
        let start = self.pose_at(from);
        let mut out = vec![(start.x, start.y)];
        for (p, &s) in self.points.iter().zip(&self.cum) {
            if s > from + 1e-9 && s < to - 1e-9 {
                out.push(*p);
            }
        }
        let end = self.pose_at(to);
        out.push((end.x, end.y));
        out
    }

    /// The arclength of the point of the line nearest to `at`.
    fn project(&self, at: (f64, f64)) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for (i, pair) in self.points.windows(2).enumerate() {
            let (Some(&s0), Some(&s1)) = (self.cum.get(i), self.cum.get(i + 1)) else {
                continue;
            };
            let [a, b] = pair else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = (at.0 - a.0 - t * dx).hypot(at.1 - a.1 - t * dy);
            if d < best.0 {
                best = (d, s0 + t * (s1 - s0));
            }
        }
        best.1
    }

    fn link_of(&self, s: f64) -> usize {
        self.link_start
            .iter()
            .rposition(|&start| start <= s + 1e-9)
            .unwrap_or(0)
    }
}

/// How a part of a placement unit ended, for [`next_pose`].
#[derive(Clone, Copy)]
enum PartEnd {
    /// The part between two forced elements was fitted: the pose its pieces end in, the pose it was meant to end in
    /// (where the line is at the next junction) and how many pieces it got.
    Fitted {
        end: Pose,
        goal: Pose,
        pieces: usize,
    },
    /// The junction after the part could not be placed. `reached` is the goal the part before it was fitted to, if
    /// there was one.
    JunctionDropped { reached: Option<Pose> },
}

/// The pose the next part of a placement unit starts from. A part that missed its goal by more than
/// [`JUNCTION_TOLERANCE_M`] or got no pieces does not carry its stale pose on: the next part starts where the line
/// is (the goal), so a miss stays in the part where it happened. Where the junction after a part is dropped, the
/// line goes on from the goal the part was fitted to; if there was none, the pose stays.
fn next_pose(pose: Pose, outcome: PartEnd) -> Pose {
    match outcome {
        PartEnd::Fitted { end, goal, pieces } => {
            let missed = (end.x - goal.x).hypot(end.y - goal.y) > JUNCTION_TOLERANCE_M;
            if missed || pieces == 0 { goal } else { end }
        }
        PartEnd::JunctionDropped { reached } => reached.unwrap_or(pose),
    }
}

/// A forced element of a run.
enum Event {
    /// A junction piece, by index into the plans.
    Junction(usize),
    /// A run of bridge models along link `k` of the chain.
    Bridge(usize),
}

impl Junction {
    /// Half the length of the junction along the through road.
    fn half_length(&self) -> f64 {
        (self.end.x - self.start.x).hypot(self.end.z - self.start.z) / 2.0
    }
}

/// What placing a bridge produced: the road fitted up to it and the bridge models.
struct PlacedBridge {
    fit: Vec<FitPiece>,
    items: Vec<Item>,
}

/// Something placed, before its slot is known.
struct Item {
    road: PlacedRoad,
    /// Arclength on the run (a junction: of its crossing).
    s: f64,
    link: Option<usize>,
}

/// The analysis of the network and the state of the placement.
struct Placer<'a> {
    graph: &'a RoadGraph,
    catalog: &'a PieceCatalog,
    chains: Vec<Chain>,
    /// For each stretch, the chain that holds it.
    chain_of: Vec<usize>,
    /// Whether a chain is a placed roundabout: it lies on top of every road that meets it and closes on itself.
    ring_chain: Vec<bool>,
    /// The live (not tunnel) stretch ends at each node.
    arms_at: BTreeMap<i64, Vec<Arm>>,
    plans: Vec<Plan<'a>>,
    /// The first plan of each (chain, link), by index into `plans`.
    plan_index: BTreeMap<(usize, usize), usize>,
    /// Chains that have to be placed before a chain.
    needs: Vec<Vec<usize>>,
    /// Poses fixed by placed junctions: where a side arm starts, heading away from the through road.
    fixed: BTreeMap<Arm, Pose>,
    /// The default depth of the end of a side arm that ends on a through road without junction, used for the length
    /// check; the depth the end is placed at is searched (see [`crate::overlay_end::best_line_depth`]), except for a
    /// start of a part whose far end is fitted to a fixed port, which keeps this depth.
    trim: BTreeMap<Arm, f64>,
    /// The road that a trimmed arm ends under: its end has to lie wholly under it (see [`crate::overlay_end`]).
    under: BTreeMap<Arm, EndUnder>,
    /// Link boundaries `(chain, k)` between link `k` and `k + 1` where the chain is interrupted: it is the
    /// lower road at an overlay and the higher road lies across it.
    cuts: BTreeSet<(usize, usize)>,
    overlay_points: BTreeSet<(u64, u64)>,
    /// The crossings already listed in [`PlacedNetwork::junctions_refused`], so that a crossing that two chains
    /// meet at is listed once.
    refused_points: BTreeSet<(u64, u64)>,
    out: PlacedNetwork,
    joins: BTreeSet<(u64, u64)>,
    /// How far each junction is moved along its through road, by `(chain, link)` of its plan.
    shifts: Shifts,
    /// The junction a fixed side arm starts at.
    fixed_from: BTreeMap<Arm, (usize, usize)>,
    /// The shifts found for junctions whose side road did not close, by `(chain, link)` of their plan: what
    /// the next placement is asked to do.
    found: Shifts,
    /// How far the through road's fit ended from the goal before each junction, by `(chain, link)`.
    through_gaps: Shifts,
}

fn bits(p: (f64, f64)) -> (u64, u64) {
    (p.0.to_bits(), p.1.to_bits())
}

impl<'a> Placer<'a> {
    fn new(graph: &'a RoadGraph, catalog: &'a PieceCatalog, shifts: Shifts) -> Self {
        // a ring smaller than the tightest arc of its family cannot be laid out: its stretches are roads (the
        // build has collapsed the rings below `ROUNDABOUT_KEEP_M` before, see `collapse_small_rings`)
        let rings: Vec<Ring> = rings(graph)
            .into_iter()
            .filter(|r| {
                catalog
                    .tightest_arc(r.family)
                    .is_some_and(|tightest| r.radius >= tightest)
            })
            .collect();
        let chains = chains_with(graph, &rings);
        let ring_stretches: BTreeSet<usize> = rings
            .iter()
            .flat_map(|r| r.stretches.iter().copied())
            .collect();
        let ring_chain: Vec<bool> = chains
            .iter()
            .map(|c| {
                !c.links.is_empty() && c.links.iter().all(|l| ring_stretches.contains(&l.stretch))
            })
            .collect();
        let mut chain_of = vec![0; graph.stretches.len()];
        for (c, chain) in chains.iter().enumerate() {
            for link in &chain.links {
                if let Some(slot) = chain_of.get_mut(link.stretch) {
                    *slot = c;
                }
            }
        }
        let mut arms_at: BTreeMap<i64, Vec<Arm>> = BTreeMap::new();
        for (i, s) in graph.stretches.iter().enumerate() {
            if s.tunnel {
                continue;
            }
            arms_at.entry(s.start).or_default().push((i, true));
            arms_at.entry(s.end).or_default().push((i, false));
        }
        let needs = vec![Vec::new(); chains.len()];
        Placer {
            graph,
            catalog,
            chains,
            chain_of,
            ring_chain,
            arms_at,
            plans: Vec::new(),
            plan_index: BTreeMap::new(),
            needs,
            fixed: BTreeMap::new(),
            trim: BTreeMap::new(),
            under: BTreeMap::new(),
            cuts: BTreeSet::new(),
            overlay_points: BTreeSet::new(),
            refused_points: BTreeSet::new(),
            out: PlacedNetwork {
                rings,
                ..PlacedNetwork::default()
            },
            joins: BTreeSet::new(),
            shifts,
            fixed_from: BTreeMap::new(),
            found: BTreeMap::new(),
            through_gaps: BTreeMap::new(),
        }
    }

    fn is_ring(&self, chain: usize) -> bool {
        self.ring_chain.get(chain).copied().unwrap_or(false)
    }

    /// Whether the chain `d` ends at the node the arm `arm` leaves: the arm is one of its two end arms.
    fn ends_at(&self, d: usize, arm: Arm) -> bool {
        self.chains.get(d).is_some_and(|chain| {
            let start = chain.links.first().map(|l| (l.stretch, !l.reversed));
            let end = chain.links.last().map(|l| (l.stretch, l.reversed));
            start == Some(arm) || end == Some(arm)
        })
    }

    /// Whether the road of chain `side` lies on top of the road of chain `through` where they meet without a
    /// junction piece: a ring over everything, else [`overlay_rank`]. It decides a crossing where both roads run
    /// on; a road that ends on a road that runs on lies under it whatever its rank.
    fn lies_over(&self, side: usize, through: usize) -> bool {
        match (self.is_ring(side), self.is_ring(through)) {
            (true, false) => true,
            (false, true) => false,
            _ => self
                .chains
                .get(side)
                .zip(self.chains.get(through))
                .is_some_and(|(a, b)| overlay_rank(a, b, self.graph) == Ordering::Less),
        }
    }

    fn join(&mut self, point: (f64, f64)) {
        if self.joins.insert(bits(point)) {
            self.out.joins_without_junction.push(point);
        }
    }

    /// The line of links `first..=last` of chain `c`.
    fn polyline(&self, c: usize, first: usize, last: usize) -> Polyline {
        let mut points: Vec<(f64, f64)> = Vec::new();
        let mut link_start = Vec::new();
        let mut cum: Vec<f64> = Vec::new();
        let mut total = 0.0;
        for link in self
            .chains
            .get(c)
            .map(|ch| ch.links.get(first..=last).unwrap_or_default())
            .unwrap_or_default()
        {
            let Some(s) = self.graph.stretches.get(link.stretch) else {
                continue;
            };
            let ordered: Vec<(f64, f64)> = if link.reversed {
                s.points.iter().rev().copied().collect()
            } else {
                s.points.clone()
            };
            link_start.push(total);
            for p in ordered {
                if let Some(prev) = points.last() {
                    let d = (p.0 - prev.0).hypot(p.1 - prev.1);
                    if d < 1e-9 {
                        continue;
                    }
                    total += d;
                }
                points.push(p);
                cum.push(total);
            }
        }
        Polyline {
            points,
            cum,
            link_start,
        }
    }

    /// Where a stretch end leaves its node, as a heading.
    fn leaving_heading(&self, arm: Arm) -> f64 {
        let Some(s) = self.graph.stretches.get(arm.0) else {
            return 0.0;
        };
        let along: Vec<(f64, f64)> = if arm.1 {
            s.points.clone()
        } else {
            s.points.iter().rev().copied().collect()
        };
        let from = along.first().copied().unwrap_or_default();
        let target = along
            .iter()
            .copied()
            .find(|p| (p.0 - from.0).hypot(p.1 - from.1) >= 4.0)
            .or_else(|| along.last().copied())
            .unwrap_or(from);
        (target.0 - from.0).atan2(target.1 - from.1)
    }

    fn family_width(&self, family: Family) -> f64 {
        self.catalog.pieces(family).first().map_or(0.0, |p| p.width)
    }

    /// Whether a junction at the crossing of stretches `a` and `b` would sit beside a bridge or a tunnel, which
    /// keeps the crossing off the junction's list.
    fn beside_bridge(&self, a: usize, b: usize) -> bool {
        [a, b].iter().any(|i| {
            self.graph
                .stretches
                .get(*i)
                .is_some_and(|s| s.tunnel || s.bridge)
        })
    }

    /// Decides junctions, joins without a junction, trims and the order of the chains.
    fn analyse(&mut self) {
        let mut seen_nodes: BTreeSet<i64> = BTreeSet::new();
        for c in 0..self.chains.len() {
            let Some(chain) = self.chains.get(c).cloned() else {
                continue;
            };
            let line = self.polyline(c, 0, chain.links.len().saturating_sub(1));
            let mut last_junction: Option<f64> = None;
            // a ring has one more crossing: where it closes
            let closed = self.is_ring(c);
            let crossings = if closed {
                chain.links.len()
            } else {
                chain.links.len().saturating_sub(1)
            };
            for i in 0..crossings {
                let next = (i + 1) % chain.links.len().max(1);
                let (Some(a), Some(b)) = (chain.links.get(i), chain.links.get(next)) else {
                    continue;
                };
                let exit: Arm = (a.stretch, a.reversed);
                let entry: Arm = (b.stretch, !b.reversed);
                let node = self.node_of(exit);
                seen_nodes.insert(node);
                let sides: Vec<Arm> = self
                    .arms_at
                    .get(&node)
                    .map(|v| {
                        v.iter()
                            .copied()
                            .filter(|x| *x != exit && *x != entry)
                            .collect()
                    })
                    .unwrap_or_default();
                if sides.is_empty() {
                    continue;
                }
                let s_cross = if next == 0 {
                    line.total()
                } else {
                    line.link_start.get(next).copied().unwrap_or(0.0)
                };
                let point = line.pose_at(s_cross);
                let at = (point.x, point.y);
                let too_close = last_junction.is_some_and(|l| s_cross - l < JUNCTION_SPACING_M);
                let beside_bridge = self.beside_bridge(a.stretch, b.stretch);
                let crossing = Crossing {
                    at,
                    through_heading: point.heading,
                    s_cross,
                    line: &line,
                    sides: &sides,
                };
                let plan = if too_close || beside_bridge || closed {
                    None
                } else {
                    self.plan_crossing(c, i, &chain, &crossing)
                };
                if let Some(plan) = plan {
                    last_junction = Some(s_cross);
                    for (arm, _) in &plan.sides {
                        let d = self.chain_of.get(arm.0).copied().unwrap_or(c);
                        if d != c
                            && let Some(n) = self.needs.get_mut(d)
                            && !n.contains(&c)
                        {
                            n.push(c);
                        }
                    }
                    self.plan_index
                        .entry((plan.chain, plan.link))
                        .or_insert(self.plans.len());
                    self.plans.push(plan);
                } else {
                    self.overlay_at(c, i, at, &sides, true);
                    if self.refused_points.contains(&bits(at)) {
                        self.split_where_refused(c, i, &sides);
                    }
                }
            }
        }
        // crossings that no chain passes through and where three or more roads meet
        let loose: Vec<(i64, Vec<Arm>)> = self
            .arms_at
            .iter()
            .filter(|(n, arms)| !seen_nodes.contains(n) && arms.len() >= 3)
            .map(|(n, a)| (*n, a.clone()))
            .collect();
        for (_, arms) in loose {
            if let Some(p) = arms.first().and_then(|a| self.arm_point(*a)) {
                self.join(p);
            }
        }
        self.out
            .joins_without_junction
            .sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        self.out
            .overlays
            .sort_by(|a, b| a.at.0.total_cmp(&b.at.0).then(a.at.1.total_cmp(&b.at.1)));
        self.out
            .junctions_refused
            .sort_by(|a, b| a.at.0.total_cmp(&b.at.0).then(a.at.1.total_cmp(&b.at.1)));
    }

    fn node_of(&self, arm: Arm) -> i64 {
        self.graph
            .stretches
            .get(arm.0)
            .map_or(0, |s| if arm.1 { s.start } else { s.end })
    }

    fn arm_point(&self, arm: Arm) -> Option<(f64, f64)> {
        let s = self.graph.stretches.get(arm.0)?;
        if arm.1 {
            s.points.first()
        } else {
            s.points.last()
        }
        .copied()
    }

    /// Notes that the end of `arm` lies under a road of half width `half` whose arms at the node are `top`: it
    /// stops [`default_depth`] from the crossing unless the placement finds a depth at which it is hidden better
    /// (see [`crate::overlay_end`]). A bridge is not shortened.
    fn end_under(&mut self, arm: Arm, half: f64, top: &[Arm]) {
        if self.graph.stretches.get(arm.0).is_some_and(|s| s.bridge) {
            return;
        }
        self.trim.insert(arm, default_depth(half));
        let top_family = top
            .first()
            .and_then(|a| self.graph.stretches.get(a.0))
            .map(|s| s.family);
        let top = self.top_line(top);
        self.under.insert(
            arm,
            EndUnder {
                top,
                top_half: half,
                top_family,
            },
        );
    }

    /// Reports the end `end` of `stretch` under the road `under` if it shows by more than [`SHOWS_TOLERATED_M`].
    ///
    /// No square end under a road shows by more than [`exposure_cap`]; what shows more lies away from that road,
    /// and is reported as a road that does not reach it (a `road_gap`), not as an end that shows.
    fn end_shows(
        &mut self,
        stretch: usize,
        end: Pose,
        shows: f64,
        lower_half: f64,
        under: &EndUnder,
    ) {
        if shows > exposure_cap(lower_half, under) {
            let short = shortfall(end, under);
            if short.is_finite()
                && let Some(id) = self.stretch_id(stretch)
            {
                self.out.gaps.push(RoadGap {
                    stretch: id,
                    at: (end.x, end.y),
                    gap_m: short,
                    heading_error_deg: 0.0,
                    nothing_placed: false,
                    short_of_road: true,
                });
            }
        } else if shows > SHOWS_TOLERATED_M
            && shows.is_finite()
            && let Some(id) = self.stretch_id(stretch)
        {
            self.out.ends_showing.push(EndShowing {
                stretch: id,
                at: (end.x, end.y),
                shows_m: shows,
                angle_deg: meeting_angle_deg(end, under),
            });
        }
    }

    /// Reports the end of `stretch` that its end cap `cap` ends under the road `under`, the cap's opaque edge at
    /// `join` and `along` as in [`cap_fits`]: a `road_gap` where the line that places the cap (its visible line, or
    /// its fully faded edge for a dirt or gravel road) does not reach that road at all. That line is where a driver
    /// sees the road end, and a cap that brings it onto the road it ends under is what the maps have, so a capped end
    /// is nothing else to report: its opaque part lying on that road is intended (it continues the road), the faded
    /// tail behind that line is nearly nothing, and its height there is what `overlay_end_above` reads.
    fn cap_end_gap(
        &mut self,
        stretch: usize,
        join: Pose,
        under: &EndUnder,
        cap: CapShape,
        along: f64,
    ) {
        let Some(id) = self.stretch_id(stretch) else {
            return;
        };
        let anchor = cap_along(join, cap.anchor_m(), along);
        if let Some(short) = cap_short(anchor, under)
            && short > 0.0
        {
            self.out.gaps.push(RoadGap {
                stretch: id,
                at: (anchor.x, anchor.y),
                gap_m: short,
                heading_error_deg: 0.0,
                nothing_placed: false,
                short_of_road: true,
            });
        }
    }

    /// Reports the start noted by the search for its depth (`pending`: its pose, how far it shows and the road above)
    /// only if the run got pieces: a run without any has no end that shows.
    fn start_shows(
        &mut self,
        stretch: usize,
        pending: Option<(Pose, f64, EndUnder)>,
        has_pieces: bool,
        lower_half: f64,
    ) {
        if has_pieces && let Some((pose, shows, under)) = pending {
            self.end_shows(stretch, pose, shows, lower_half, &under);
        }
    }

    /// The first [`TOP_REACH_M`] of `arm`, from its node outwards.
    fn arm_reach(&self, arm: Arm) -> Vec<(f64, f64)> {
        self.arm_line(arm)
            .map(|along| slice_points(&along, 0.0, TOP_REACH_M))
            .unwrap_or_default()
    }

    /// The centre line near the node of the road whose arms there are `arms`: of two or more arms the pair that
    /// continue each other best (leaving in the most nearly opposite directions), joined through the node; of one
    /// arm, that arm alone.
    fn top_line(&self, arms: &[Arm]) -> Vec<(f64, f64)> {
        let mut best: Option<(f64, Arm, Arm)> = None;
        for (i, p) in arms.iter().enumerate() {
            for q in arms.iter().skip(i + 1) {
                let turn = wrap(self.leaving_heading(*p) - self.leaving_heading(*q)).abs();
                let off = PI - turn;
                if best.is_none_or(|(b, _, _)| off < b) {
                    best = Some((off, *p, *q));
                }
            }
        }
        match (best, arms.first()) {
            (Some((_, p, q)), _) => {
                let mut line: Vec<(f64, f64)> = self.arm_reach(p).into_iter().rev().collect();
                line.extend(self.arm_reach(q).into_iter().skip(1));
                line
            }
            (None, Some(p)) => self.arm_reach(*p),
            (None, None) => Vec::new(),
        }
    }

    /// Where a junction piece was refused at a node that chain `c` comes back to (a road round a turning circle:
    /// one of the side arms is the chain's own), the run is split at the crossing between links `boundary` and
    /// `boundary + 1`, and the stretch that comes back ends under the road that runs on, as its other end does.
    /// Without the piece the run would pass through the node twice, and its pieces would be fitted along a line
    /// that runs into itself, which loses its way after the first time round: at the Berchtesgaden example a
    /// street of 100 m got no pieces at all.
    fn split_where_refused(&mut self, c: usize, boundary: usize, sides: &[Arm]) {
        let Some(chain) = self.chains.get(c) else {
            return;
        };
        let next = (boundary + 1) % chain.links.len().max(1);
        let (Some(a), Some(b)) = (chain.links.get(boundary), chain.links.get(next)) else {
            return;
        };
        let (exit, entry): (Arm, Arm) = ((a.stretch, a.reversed), (b.stretch, !b.reversed));
        let half = self
            .graph
            .stretches
            .get(a.stretch)
            .map_or(0.0, |s| self.family_width(s.family) / 2.0);
        let own: Vec<Arm> = sides
            .iter()
            .copied()
            .filter(|arm| self.chain_of.get(arm.0) == Some(&c))
            .collect();
        for arm in own {
            self.cuts.insert((c, boundary));
            for end in [exit, entry] {
                if end.0 == arm.0 {
                    let top: Vec<Arm> = self
                        .arms_at
                        .get(&self.node_of(end))
                        .map(|arms| arms.iter().copied().filter(|a| *a != end).collect())
                        .unwrap_or_default();
                    self.end_under(end, half, &top);
                }
            }
        }
    }

    fn stretch_id(&self, stretch: usize) -> Option<String> {
        self.graph.stretches.get(stretch).map(|s| s.id.clone())
    }

    /// Roads that meet at a crossing of the chain `c` (between its links `boundary` and `boundary + 1`)
    /// where the game has no junction piece: the road that lies on top runs on, the others end under its
    /// edge. Where the side roads are all the higher ones and cross the chain, the chain is interrupted
    /// (`may_cut`); otherwise the chain runs on and every side road ends under it, whatever its rank: a road
    /// that ends on a road that runs on never lies on top of it.
    fn overlay_at(
        &mut self,
        c: usize,
        boundary: usize,
        at: (f64, f64),
        sides: &[Arm],
        may_cut: bool,
    ) {
        let Some(chain) = self.chains.get(c).cloned() else {
            return;
        };
        let next = (boundary + 1) % chain.links.len().max(1);
        let (Some(a), Some(b)) = (chain.links.get(boundary), chain.links.get(next)) else {
            return;
        };
        let exit: Arm = (a.stretch, a.reversed);
        let entry: Arm = (b.stretch, !b.reversed);
        let half_of = |this: &Self, stretch: usize| {
            this.graph
                .stretches
                .get(stretch)
                .map_or(0.0, |s| this.family_width(s.family) / 2.0)
        };
        let outranks = |this: &Self, arm: Arm| {
            let d = this.chain_of.get(arm.0).copied().unwrap_or(c);
            d != c && this.lies_over(d, c)
        };
        let plain = |this: &Self, stretch: usize| {
            this.graph
                .stretches
                .get(stretch)
                .is_some_and(|s| !s.bridge && !s.tunnel)
        };
        let mut lower: Vec<String> = Vec::new();
        // the higher roads cross only when they leave on opposite sides; two on one side are a fork,
        // and cutting the chain there would leave a hole on the far side
        let through = self.leaving_heading(entry);
        let side_of = |this: &Self, arm: Arm| (this.leaving_heading(arm) - through).sin() > 0.0;
        let crossing = sides.len() == 2
            && sides
                .first()
                .zip(sides.get(1))
                .is_some_and(|(p, q)| side_of(self, *p) != side_of(self, *q))
            && sides.iter().all(|arm| outranks(self, *arm))
            && plain(self, a.stretch)
            && plain(self, b.stretch);
        if may_cut && crossing {
            // the higher road crosses: this road stops under its edge on both sides
            let half = sides
                .iter()
                .map(|arm| half_of(self, arm.0))
                .fold(0.0, f64::max);
            for arm in [exit, entry] {
                self.end_under(arm, half, sides);
            }
            self.cuts.insert((c, boundary));
            lower.extend(
                [self.stretch_id(a.stretch), self.stretch_id(b.stretch)]
                    .into_iter()
                    .flatten(),
            );
        } else {
            // this road runs on: the side roads end on it, under its edge whatever their rank
            let half = half_of(self, a.stretch);
            let mut under = false;
            for arm in sides {
                self.end_under(*arm, half, &[exit, entry]);
                let d = self.chain_of.get(arm.0).copied().unwrap_or(c);
                if d == c {
                    // the other end of this very chain (a ring): it is not another road
                } else if self.ends_at(d, *arm) || !outranks(self, *arm) {
                    lower.extend(self.stretch_id(arm.0));
                } else {
                    // a higher road that runs on too: this chain lies under it
                    under = true;
                }
            }
            if under {
                lower.extend(
                    [self.stretch_id(a.stretch), self.stretch_id(b.stretch)]
                        .into_iter()
                        .flatten(),
                );
            }
        }
        lower.sort();
        lower.dedup();
        if self.overlay_points.insert(bits(at)) {
            self.out.overlays.push(Overlay { at, lower });
        }
    }

    /// The plan for the crossing at link boundary `boundary` of chain `c`, or `None` where the piece does not fit
    /// the roads: the piece is then recorded in [`PlacedNetwork::junctions_refused`] and the crossing is overlaid
    /// by the caller, as a crossing of a pair without a piece is.
    fn plan_crossing(
        &mut self,
        c: usize,
        boundary: usize,
        chain: &Chain,
        crossing: &Crossing<'_>,
    ) -> Option<Plan<'a>> {
        match self.plan_junction(c, boundary, chain, crossing) {
            Ok(plan) => Some(plan),
            Err(refused) => {
                if let Some(refused) = refused
                    && self.refused_points.insert(bits(crossing.at))
                {
                    self.out.junctions_refused.push(refused);
                }
                None
            }
        }
    }

    fn plan_junction(
        &self,
        chain_index: usize,
        link: usize,
        chain: &Chain,
        crossing: &Crossing<'_>,
    ) -> Result<Plan<'a>, Option<JunctionRefused>> {
        let Crossing {
            at,
            through_heading,
            s_cross,
            line,
            sides,
        } = *crossing;
        let Some(before_crossing) = chain.links.get(link) else {
            return Err(None);
        };
        let Some(through) = self.graph.stretches.get(before_crossing.stretch) else {
            return Err(None);
        };
        let through_family = through.family;
        let arm_side = |arm: Arm| (self.leaving_heading(arm) - through_heading).sin() > 0.0;
        let family_of = |arm: Arm| self.graph.stretches.get(arm.0).map(|s| s.family);
        let junction = match sides {
            [one] => {
                let Some(side) = family_of(*one) else {
                    return Err(None);
                };
                match self.catalog.t_junction(through_family, side) {
                    Some(j) => Cow::Borrowed(j),
                    None => return Err(None),
                }
            }
            [one, two] => {
                let (Some(a), Some(b)) = (family_of(*one), family_of(*two)) else {
                    return Err(None);
                };
                if a != b || arm_side(*one) == arm_side(*two) {
                    return Err(None);
                }
                match self.catalog.x_junction(through_family, a) {
                    Some(j) => Cow::Borrowed(j),
                    // an X looks the same either way round: the piece with the roles swapped,
                    // turned so that its through ports lie on the crossing arms
                    None => match self.catalog.x_junction(a, through_family) {
                        Some(j) => Cow::Owned(swapped(j)),
                        None => return Err(None),
                    },
                }
            }
            _ => return Err(None),
        };
        // the piece is only used where the roads meet it the way it is built: a square through road and side
        // arms at its ports. Where they do not, the crossing is overlaid as a pair without a piece is.
        if let Some(angles) = self.crossing_angles(line, s_cross, sides)
            && !angles.fits()
        {
            return Err(Some(JunctionRefused {
                at,
                model: file_name(&junction.model).to_string(),
                through: self.stretch_id(before_crossing.stretch).unwrap_or_default(),
                sides: sides
                    .iter()
                    .map(|arm| self.stretch_id(arm.0).unwrap_or_default())
                    .collect(),
                angles,
            }));
        }
        Ok(Plan {
            chain: chain_index,
            link,
            point: at,
            junction,
            sides: sides.iter().map(|a| (*a, arm_side(*a))).collect(),
        })
    }

    /// The angles a junction piece would have to fit where the chain's line `line` is crossed at arclength
    /// `s_cross`, with `sides` its arms; `None` where the crossing cannot be measured (a road without a
    /// direction).
    fn crossing_angles(
        &self,
        line: &Polyline,
        s_cross: f64,
        sides: &[Arm],
    ) -> Option<JunctionAngles> {
        // the through road seen from the crossing outwards: the way it comes in, then the way it goes on
        let mut before = line.slice(s_cross - T_BEND_REACH_M, s_cross);
        before.reverse();
        let after = line.slice(s_cross, s_cross + T_BEND_REACH_M);
        let arms: Vec<Vec<(f64, f64)>> = sides
            .iter()
            .map(|arm| self.arm_line(*arm))
            .collect::<Option<Vec<_>>>()?;
        let arms: Vec<&[(f64, f64)]> = arms.iter().map(Vec::as_slice).collect();
        junction_angles(&before, &after, &arms)
    }

    /// The line of `arm` from its node outwards (its first point is the node).
    fn arm_line(&self, arm: Arm) -> Option<Vec<(f64, f64)>> {
        let stretch = self.graph.stretches.get(arm.0)?;
        Some(if arm.1 {
            stretch.points.clone()
        } else {
            stretch.points.iter().rev().copied().collect()
        })
    }

    fn plan_at(&self, chain: usize, link: usize) -> Option<usize> {
        self.plan_index.get(&(chain, link)).copied()
    }

    fn live_arms(&self, node: i64) -> usize {
        self.arms_at.get(&node).map_or(0, Vec::len)
    }

    fn pieces(&self, family: Family) -> &[RoadPiece] {
        self.catalog.pieces(family)
    }

    fn cap(&self, family: Family) -> Option<&RoadPiece> {
        self.pieces(family)
            .iter()
            .find(|p| p.kind == PieceKind::EndCap)
    }

    /// Places chain `c` after the chains it depends on.
    fn place_chain(&mut self, c: usize, state: &mut [u8]) -> Result<(), PlaceError> {
        if state.get(c).copied().unwrap_or(2) != 0 {
            return Ok(());
        }
        if let Some(s) = state.get_mut(c) {
            *s = 1;
        }
        for d in self.needs.get(c).cloned().unwrap_or_default() {
            self.place_chain(d, state)?;
        }
        let links = self.chains.get(c).map_or(0, |ch| ch.links.len());
        let mut first = 0;
        while first < links {
            let tunnel = |k: usize| {
                self.chains
                    .get(c)
                    .and_then(|ch| ch.links.get(k))
                    .and_then(|l| self.graph.stretches.get(l.stretch))
                    .is_some_and(|s| s.tunnel)
            };
            if tunnel(first) {
                if let Some(s) = self
                    .chains
                    .get(c)
                    .and_then(|ch| ch.links.get(first))
                    .and_then(|l| self.graph.stretches.get(l.stretch))
                {
                    let at = s.points.first().copied().unwrap_or_default();
                    self.out.tunnels_omitted.push((s.id.clone(), at));
                }
                first += 1;
                continue;
            }
            let mut last = first;
            while last + 1 < links && !tunnel(last + 1) && !self.cuts.contains(&(c, last)) {
                last += 1;
            }
            self.place_unit(c, first, last)?;
            first = last + 1;
        }
        if let Some(s) = state.get_mut(c) {
            *s = 2;
        }
        Ok(())
    }

    fn report_gap(&mut self, stretch: &str, goal: Pose, end: Pose) {
        let gap = (end.x - goal.x).hypot(end.y - goal.y);
        if gap > GAP_TOLERATED_M {
            self.out.gaps.push(RoadGap {
                stretch: stretch.to_string(),
                at: (goal.x, goal.y),
                gap_m: gap,
                heading_error_deg: wrap(end.heading - goal.heading).abs().to_degrees(),
                nothing_placed: false,
                short_of_road: false,
            });
        }
    }

    /// Reports a part with a free end that got no pieces although it is at least as long as the shortest piece
    /// of its family: a gap as long as the part, at its start.
    fn report_unplaced(&mut self, stretch: &str, family: Family, path: &[(f64, f64)]) {
        let length: f64 = path
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some((b.0 - a.0).hypot(b.1 - a.1)),
                _ => None,
            })
            .sum();
        let shortest = self
            .pieces(family)
            .iter()
            .filter(|p| p.kind != PieceKind::EndCap)
            .map(|p| (p.end.x - p.start.x).hypot(p.end.z - p.start.z))
            .fold(f64::INFINITY, f64::min);
        if let Some(&(x, y)) = path.first()
            && length >= shortest
        {
            self.out.gaps.push(RoadGap {
                stretch: stretch.to_string(),
                at: (x, y),
                gap_m: length,
                heading_error_deg: 0.0,
                nothing_placed: true,
                short_of_road: false,
            });
        }
    }

    /// Reports a road that meets a bridge's end more than [`HEADING_MISS_DEG`] off the deck's heading, at the
    /// bridge `stretch`'s port `goal`: a kink (not a gap, not counted when junctions are moved).
    fn report_kink(&mut self, stretch: &str, goal: Pose, end: Pose) {
        let heading_error = wrap(end.heading - goal.heading).abs().to_degrees();
        if heading_error > HEADING_MISS_DEG {
            self.out.kinks.push(RoadKink {
                stretch: stretch.to_string(),
                at: (goal.x, goal.y),
                heading_error_deg: heading_error,
            });
        }
    }

    fn fit_part(
        &mut self,
        path: &[(f64, f64)],
        pose: Pose,
        goal: EndGoal,
        family: Family,
        stretch: &str,
    ) -> Result<(Vec<FitPiece>, Pose), PlaceError> {
        let (pieces, end) = self.fit_quiet(path, pose, goal, family, stretch)?;
        if let EndGoal::Fixed(g) = goal {
            self.report_gap(stretch, g, end);
        }
        Ok((pieces, end))
    }

    /// [`Self::fit_part`] without reporting the gap a missed fixed goal is. Where the goal is the cut the depth
    /// search chose, and no port that is already in the network, a miss is not a `road_gap`: the fit is judged by
    /// the exposure of its end, and the search keeps the best of them.
    fn fit_quiet(
        &self,
        path: &[(f64, f64)],
        pose: Pose,
        goal: EndGoal,
        family: Family,
        stretch: &str,
    ) -> Result<(Vec<FitPiece>, Pose), PlaceError> {
        let fit =
            fit_line(path, pose, goal, self.pieces(family)).map_err(|source| PlaceError::Fit {
                stretch: stretch.to_string(),
                source,
            })?;
        let end = fit.pieces.last().map_or(pose, |p| p.end);
        Ok((fit.pieces, end))
    }

    /// Places a run of links without tunnels.
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over the parts of a run, kept together"
    )]
    fn place_unit(&mut self, c: usize, first: usize, last: usize) -> Result<(), PlaceError> {
        let line = self.polyline(c, first, last);
        let links: Vec<_> = self
            .chains
            .get(c)
            .map(|ch| ch.links.get(first..=last).unwrap_or_default().to_vec())
            .unwrap_or_default();
        let (Some(head), Some(tail)) = (links.first(), links.last()) else {
            return Ok(());
        };
        let Some(first_stretch) = self.graph.stretches.get(head.stretch) else {
            return Ok(());
        };
        let family = first_stretch.family;
        let drivable = first_stretch.drivable;
        let entry_arm: Arm = (head.stretch, !head.reversed);
        let exit_arm: Arm = (tail.stretch, tail.reversed);
        let (start_node, end_node) = (self.node_of(entry_arm), self.node_of(exit_arm));
        let whole_ring = self.is_ring(c)
            && first == 0
            && self
                .chains
                .get(c)
                .is_some_and(|ch| ch.links.len() == links.len());
        let ring = start_node == end_node
            && (whole_ring || (links.len() == 1 && self.live_arms(start_node) == 2));
        let total = line.total();
        let trim_start = self.trim.get(&entry_arm).copied().unwrap_or(0.0);
        let trim_end = self.trim.get(&exit_arm).copied().unwrap_or(0.0);
        let fixed_start = self.fixed.get(&entry_arm).copied();
        let fixed_end = self.fixed.get(&exit_arm).copied();
        let cap_start = fixed_start.is_none() && start_node >= 0 && self.live_arms(start_node) == 1;
        let cap_end = fixed_end.is_none() && end_node >= 0 && self.live_arms(end_node) == 1;
        let width = self.pieces(family).first().map_or(0.0, |p| p.width);
        let only_roads = links.iter().all(|l| {
            self.graph
                .stretches
                .get(l.stretch)
                .is_some_and(|s| !s.bridge)
        });
        if only_roads
            && !ring
            && fixed_start.is_none()
            && fixed_end.is_none()
            && trim_start + trim_end > 0.0
            && total - trim_start - trim_end < width / 2.0
        {
            // what is left of the road between the roads it ends under is hardly longer than a piece is wide
            let id = self
                .graph
                .stretches
                .get(head.stretch)
                .map(|s| s.id.clone())
                .unwrap_or_default();
            self.out.warnings.push(format!(
                "stretch {id} is {total:.1} m long and ends under other roads: it is shorter than half its width and not placed"
            ));
            return Ok(());
        }

        // a start under another road is placed exactly: where the family's end cap puts the line that places it on
        // that road, or, without a cap, at the depth where its end shows least, searched on the line itself (a start
        // is nothing but a pose, there is no fit to try depths with); a part whose far end is fitted to a fixed port
        // keeps the default depth, because another start moves the piece lattice and the part then misses the port (a
        // `road_gap`)
        let cap = self.cap(family).cloned();
        let cap_shape = cap.as_ref().map(|cap| CapShape::of(family, cap.chord()));
        let mut start_shows: Option<(Pose, f64, EndUnder)> = None;
        // the road under which the cap at the start of this run lies, where the family has one
        let mut capped_start: Option<EndUnder> = None;
        let trim_start = match (self.under.get(&entry_arm).cloned(), fixed_start) {
            (Some(under), None) => {
                // the cap's opaque edge: as deep as the cap has to go to put the line that places it on the road
                // above, leaving half the road's width of it behind
                let room = total - width / 2.0;
                let capped = cap_shape.filter(|_| fixed_end.is_none()).and_then(|cap| {
                    let (_, depth) =
                        best_cap_depth(room, cap, -1.0, &under, |depth| line.pose_at(depth))?;
                    let join = line.pose_at(depth);
                    cap_fits(join, cap, -1.0, &under).then_some((0.0, depth))
                });
                if let Some((_, depth)) = capped {
                    capped_start = Some(under);
                    depth
                } else if fixed_end.is_some() {
                    // reported only if the run gets pieces (see below)
                    start_shows = Some((
                        line.pose_at(trim_start),
                        exposure(line.pose_at(trim_start), width / 2.0, &under),
                        under,
                    ));
                    trim_start
                } else {
                    match best_line_depth(under.top_half.min(total), width / 2.0, &under, |depth| {
                        line.pose_at(depth)
                    }) {
                        Some((depth, shows)) => {
                            start_shows = Some((line.pose_at(depth), shows, under));
                            depth
                        }
                        None => trim_start,
                    }
                }
            }
            _ => trim_start,
        };
        let mut items: Vec<Item> = Vec::new();
        let start_pose = fixed_start.unwrap_or_else(|| line.pose_at(trim_start));
        let mut pose = start_pose;
        // a side road starts at a port, half a junction away from the crossing at the end of its line
        let mut s_cur = if fixed_start.is_some() {
            JUNCTION_SPACING_M / 2.0
        } else {
            trim_start
        };
        let make = |piece: &FitPiece, kind: PlacedKind, s: f64, link: Option<usize>| Item {
            road: PlacedRoad {
                slot: Slot {
                    stretch: String::new(),
                    index: 0,
                },
                kind,
                family,
                drivable,
                model: piece.model.clone(),
                origin: piece.origin,
                start: piece.start,
                end: piece.end,
                width,
                scale: 1.0,
                abreast: 1,
            },
            s,
            link,
        };
        // the cap at the start: reversed, so that its opaque edge meets the road, its faded edge behind it
        let mut start_cap: Option<(Pose, Pose, EndUnder)> = None;
        if (cap_start || capped_start.is_some())
            && let Some(cap) = cap.as_ref()
        {
            let (piece, faded) = cap_at(cap, start_pose, -1.0);
            items.push(make(&piece, PlacedKind::EndCap, 0.0, Some(0)));
            if let Some(under) = capped_start {
                start_cap = Some((start_pose, faded, under));
            }
        }
        // the forced elements of the run, in order: junctions and bridges
        let crossings = self.crossings(c, first, last, &line);
        let mut events: Vec<(f64, Event)> = (first..last)
            .filter_map(|k| self.plan_at(c, k))
            .filter_map(|plan_id| {
                let plan = self.plans.get(plan_id)?;
                let s_cross = crossings.get(&plan_id).copied()?;
                Some((
                    s_cross - plan.junction.half_length(),
                    Event::Junction(plan_id),
                ))
            })
            .collect();
        for k in first..=last {
            if self.bridge_chord(c, k).is_some_and(|chord| chord > 0.0)
                && let Some(s0) = line.link_start.get(k - first)
            {
                events.push((*s0, Event::Bridge(k)));
            }
        }
        events.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut dropped: Vec<usize> = Vec::new();
        let starts: Vec<f64> = events.iter().map(|e| e.0).collect();
        for (i, (s_event, event)) in events.into_iter().enumerate() {
            let plan_id = match event {
                Event::Junction(plan_id) => plan_id,
                Event::Bridge(k) => {
                    // the port the run ends at, for the last forced element of a run that ends at a junction
                    let exit_port = fixed_end.filter(|_| i + 1 == starts.len());
                    let placed = self.place_bridge(
                        &line,
                        (c, first),
                        k - first,
                        family,
                        drivable,
                        &mut pose,
                        &mut s_cur,
                        exit_port,
                        starts.get(i + 1).copied().unwrap_or_else(|| line.total()) - s_event - 1.0,
                    )?;
                    for p in &placed.fit {
                        let s = line.project((
                            f64::midpoint(p.start.x, p.end.x),
                            f64::midpoint(p.start.y, p.end.y),
                        ));
                        items.push(make(p, PlacedKind::Piece, s, None));
                    }
                    for mut item in placed.items {
                        item.link = Some(k - first);
                        items.push(item);
                    }
                    continue;
                }
            };
            let Some((k, junction)) = self
                .plans
                .get(plan_id)
                .map(|p| (p.link, p.junction.clone()))
            else {
                continue;
            };
            let s_cross = crossings.get(&plan_id).copied().unwrap_or(0.0);
            let half = junction.half_length();
            let s_goal = s_cross - half;
            let stretch_id = links
                .get(k - first)
                .and_then(|l| self.graph.stretches.get(l.stretch))
                .map(|s| s.id.clone())
                .unwrap_or_default();
            let mut reached: Option<Pose> = None;
            if s_goal - s_cur > 1.0 {
                let path = line.slice(s_cur, s_goal);
                let goal = line.pose_at(s_goal);
                reached = Some(goal);
                let (pieces, end) =
                    self.fit_part(&path, pose, EndGoal::Fixed(goal), family, &stretch_id)?;
                if let Some(plan) = self.plans.get(plan_id) {
                    let key = (plan.chain, plan.link);
                    self.through_gaps
                        .insert(key, (end.x - goal.x).hypot(end.y - goal.y));
                }
                for p in &pieces {
                    let s = line.project((
                        f64::midpoint(p.start.x, p.end.x),
                        f64::midpoint(p.start.y, p.end.y),
                    ));
                    items.push(make(p, PlacedKind::Piece, s, None));
                }
                // a part that missed its goal (or got no pieces) does not carry its stale pose on: the next part
                // starts where the line is, and the failure stays in the part where it happened
                pose = next_pose(
                    pose,
                    PartEnd::Fitted {
                        end,
                        goal,
                        pieces: pieces.len(),
                    },
                );
                s_cur = s_goal;
            }
            // place the junction at the end of the fit
            let Some(plan) = self.plans.get(plan_id) else {
                continue;
            };
            let crossing = line
                .link_start
                .get(k + 1 - first)
                .copied()
                .unwrap_or(s_cross);
            let at = if (s_cross - crossing).abs() < 1e-9 {
                plan.point
            } else {
                let moved = line.pose_at(s_cross);
                (moved.x, moved.y)
            };
            let placed = Self::place_junction(plan, at, pose, line.pose_at(s_cross).heading);
            if let Some((frame, flipped, exit)) = placed {
                let (entry_port, exit_port) = if flipped {
                    (flip(&junction.end), flip(&junction.start))
                } else {
                    (pose_of(&junction.start), pose_of(&junction.end))
                };
                let piece = FitPiece {
                    model: junction.model.clone(),
                    origin: frame.origin,
                    start: frame.pose(&entry_port),
                    end: frame.pose(&exit_port),
                };
                items.push(make(&piece, PlacedKind::Junction, s_cross, Some(k - first)));
                // the side ports become the fixed starts of the side roads
                let ports = self.side_poses(plan_id, &frame);
                let key = (plan.chain, plan.link);
                for (arm, port) in ports {
                    self.fixed.insert(arm, port);
                    self.fixed_from.insert(arm, key);
                }
                pose = exit;
                s_cur = s_cross + half;
            } else {
                dropped.push(plan_id);
                pose = next_pose(pose, PartEnd::JunctionDropped { reached });
            }
        }
        for plan_id in dropped {
            if let Some(plan) = self.plans.get(plan_id) {
                let at = plan.point;
                let sides: Vec<Arm> = plan.sides.iter().map(|s| s.0).collect();
                let boundary = plan.link;
                // this chain is placed already: it cannot be interrupted any more
                self.overlay_at(c, boundary, at, &sides, false);
            }
        }
        // the last part
        let stretch_id = self
            .graph
            .stretches
            .get(tail.stretch)
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let (mut path, goal) = if ring {
            (line.slice(s_cur, total), EndGoal::Fixed(start_pose))
        } else if let Some(port) = fixed_end {
            // arrive at the port of a junction on the road at the other end
            let s_end = (total - JUNCTION_SPACING_M / 2.0)
                .max(s_cur + 1.0)
                .min(total);
            let mut path = line.slice(s_cur, s_end);
            path.push((port.x, port.y));
            let arrive = Pose {
                heading: wrap(port.heading + PI),
                ..port
            };
            (path, EndGoal::Fixed(arrive))
        } else {
            let s_end = (total - trim_end).max(s_cur);
            (line.slice(s_cur, s_end), EndGoal::Free)
        };
        if trim_end > 0.0
            && let Some(under) = self.under.get(&exit_arm).cloned()
            && !ring
            && fixed_end.is_none()
            && path.len() >= 2
        {
            let whole = path.clone();
            let half = width / 2.0;
            // the maps end the road with the family's fading cap, the line that places it on the road above and its
            // opaque part on it too, continuing the road; where the cap does not fit, the road is cut square under
            // that road as before
            let capped = self.capped_end(&line, pose, s_cur, &stretch_id, family, &under, half)?;
            if let Some((pieces, cap_piece, faded)) = capped {
                for p in &pieces {
                    let s = line.project((
                        f64::midpoint(p.start.x, p.end.x),
                        f64::midpoint(p.start.y, p.end.y),
                    ));
                    items.push(make(p, PlacedKind::Piece, s, None));
                }
                items.push(make(
                    &cap_piece,
                    PlacedKind::EndCap,
                    total,
                    Some(links.len() - 1),
                ));
                // the line that places the cap is where the run ends: that is what is judged, not its opaque edge
                if let Some(cap) = cap_shape {
                    self.cap_end_gap(tail.stretch, cap_piece.start, &under, cap, 1.0);
                }
                pose = faded;
                path = Vec::new();
            } else {
                // the road arrives under another one: the pieces cannot be steered to a metre, so the cut is
                // moved until the end of the last piece lies wholly under the road above. The depth is searched on the
                // line first, then the part is fitted at that depth and at the depths next to it, once with a free end
                // and once closed onto the cut, and the fit whose end shows least wins (see `overlay_end`)
                let most = under.top_half.min((total - s_cur).max(MIN_UNDER_M));
                let searched =
                    best_line_depth(most, half, &under, |depth| line.pose_at(total - depth));
                let depths =
                    searched.map_or_else(Vec::new, |(finest, _)| fit_depths(finest, most, &under));
                // a stop rule: an end within `SHOWS_TOLERATED_M` of the line's own best shows as little as one can
                // ask for, so the search stops there and costs at most that much reported exposure against the best
                // fit (a fit's end can sit sideways of the line, so it may show even less than the line's best)
                let floor = searched.map_or(f64::INFINITY, |(_, shows)| shows + SHOWS_TOLERATED_M);
                let mut best: Option<(f64, Vec<FitPiece>, Pose)> = None;
                for depth in depths {
                    let s_end = (total - depth).max(s_cur);
                    let mut trial = line.slice(s_cur, s_end);
                    trial.dedup();
                    if trial.len() < 2 {
                        continue;
                    }
                    let cut = line.pose_at(s_end);
                    for goal in [EndGoal::Free, EndGoal::Fixed(cut)] {
                        let (pieces, end) =
                            self.fit_quiet(&trial, pose, goal, family, &stretch_id)?;
                        let violation = exposure(end, half, &under);
                        if best.as_ref().is_none_or(|(v, _, _)| violation < *v) {
                            best = Some((violation, pieces, end));
                        }
                        if violation <= 0.0 {
                            break;
                        }
                    }
                    if best.as_ref().is_some_and(|(v, _, _)| *v <= floor) {
                        break;
                    }
                }
                if let Some((shows, pieces, end)) = best {
                    if !pieces.is_empty() {
                        self.end_shows(tail.stretch, end, shows, width / 2.0, &under);
                    }
                    if pieces.is_empty() {
                        self.report_unplaced(&stretch_id, family, &whole);
                    }
                    for p in &pieces {
                        let s = line.project((
                            f64::midpoint(p.start.x, p.end.x),
                            f64::midpoint(p.start.y, p.end.y),
                        ));
                        items.push(make(p, PlacedKind::Piece, s, None));
                    }
                    pose = end;
                    path = Vec::new();
                }
            }
        }
        if path.len() >= 2 && path.windows(2).any(|p| matches!(p, [a, b] if a != b)) {
            path.dedup();
            let before = pose;
            let (pieces, end) = self.fit_part(&path, pose, goal, family, &stretch_id)?;
            if pieces.is_empty() && matches!(goal, EndGoal::Free) {
                self.report_unplaced(&stretch_id, family, &path);
            }
            if let EndGoal::Fixed(arrive) = goal
                && fixed_end.is_some()
                && !ring
            {
                let gap = (end.x - arrive.x).hypot(end.y - arrive.y);
                if gap > GAP_TOLERATED_M {
                    self.repair_port(exit_arm, &path, before, family, gap);
                }
            }
            for p in &pieces {
                let s = line.project((
                    f64::midpoint(p.start.x, p.end.x),
                    f64::midpoint(p.start.y, p.end.y),
                ));
                items.push(make(p, PlacedKind::Piece, s, None));
            }
            pose = end;
        }
        if cap_end && let Some(cap) = self.cap(family).cloned() {
            {
                let frame = Frame::through(&pose_of(&cap.start), pose);
                let piece = FitPiece {
                    model: cap.model.clone(),
                    origin: frame.origin,
                    start: frame.pose(&pose_of(&cap.start)),
                    end: frame.pose(&pose_of(&cap.end)),
                };
                items.push(make(
                    &piece,
                    PlacedKind::EndCap,
                    total,
                    Some(links.len() - 1),
                ));
            }
        }
        let has_pieces = items.iter().any(|i| i.road.kind == PlacedKind::Piece);
        self.start_shows(head.stretch, start_shows, has_pieces, width / 2.0);
        if has_pieces
            && let Some((join, _, under)) = start_cap
            && let Some(cap) = cap_shape
        {
            self.cap_end_gap(head.stretch, join, &under, cap, -1.0);
        }
        self.finish_unit(&links, &line, items);
        Ok(())
    }

    /// Ends the run at the road `under` with the family's end cap, the line that places it on that road where the caps
    /// of its surface belong (see [`crate::overlay_end`]): the cap's opaque edge is cut at the depth the search finds,
    /// the run fitted to that cut and closed onto it. The pieces the run gets, the cap and the place of its faded
    /// edge. `None` where the family has no cap, where the geometry leaves no room for one before the crossing, or
    /// where nothing fits: the caller then cuts a square end under that road, as a family without a cap ends.
    #[expect(clippy::too_many_arguments, reason = "the state of one run, passed on")]
    fn capped_end(
        &mut self,
        line: &Polyline,
        pose: Pose,
        s_cur: f64,
        stretch: &str,
        family: Family,
        under: &EndUnder,
        half: f64,
    ) -> Result<Option<(Vec<FitPiece>, FitPiece, Pose)>, PlaceError> {
        let Some(cap) = self.cap(family).cloned() else {
            return Ok(None);
        };
        let total = line.total();
        let shape = CapShape::of(family, cap.chord());
        let most = total - s_cur - half;
        let Some((_, finest)) =
            best_cap_depth(most, shape, 1.0, under, |depth| line.pose_at(total - depth))
        else {
            return Ok(None);
        };
        let depths = fit_depths(finest, most, under);
        // a stop rule: a cap that misses what the maps do by less than the tolerance of a showing end is placed as
        // it is, so that a fit's end landing beside the line does not cost a dozen more fits
        let mut best: Option<(f64, Vec<FitPiece>, FitPiece, Pose)> = None;
        for depth in depths {
            let s_end = (total - depth).max(s_cur);
            let mut trial = line.slice(s_cur, s_end);
            trial.dedup();
            if trial.len() < 2 {
                continue;
            }
            let cut = line.pose_at(s_end);
            for goal in [EndGoal::Free, EndGoal::Fixed(cut)] {
                let (pieces, end) = self.fit_quiet(&trial, pose, goal, family, stretch)?;
                let (cap_piece, faded) = cap_at(&cap, end, 1.0);
                let miss = cap_miss(end, shape, 1.0, under);
                if best.as_ref().is_none_or(|(before, ..)| miss < *before) {
                    best = Some((miss, pieces, cap_piece, faded));
                }
                if miss <= SHOWS_TOLERATED_M {
                    break;
                }
            }
            if best
                .as_ref()
                .is_some_and(|(miss, ..)| *miss <= SHOWS_TOLERATED_M)
            {
                break;
            }
        }
        let Some((_, pieces, cap_piece, faded)) = best else {
            return Ok(None);
        };
        // a cap that would not put the line that places it on the road above is no cap: the road is cut square
        // instead
        if pieces.is_empty() || !cap_fits(cap_piece.start, shape, 1.0, under) {
            return Ok(None);
        }
        Ok(Some((pieces, cap_piece, faded)))
    }

    /// The straight distance between the ends of link `k` of chain `c`, if it is a bridge.
    fn bridge_chord(&self, c: usize, k: usize) -> Option<f64> {
        let link = self.chains.get(c)?.links.get(k)?;
        let stretch = self.graph.stretches.get(link.stretch)?;
        if !stretch.bridge || stretch.tunnel {
            return None;
        }
        let (first, last) = (stretch.points.first()?, stretch.points.last()?);
        Some((last.0 - first.0).hypot(last.1 - first.1))
    }

    /// What the stretch of link `k` of chain `c` says about its bridge, copied out so that the placement may borrow
    /// the placer mutably: its id, how far into it its part starts (`bridge_offset`), its kind and whether the run
    /// walks it against its stored direction.
    fn link_bridge(
        &self,
        (c, first): (usize, usize),
        k: usize,
    ) -> (String, f64, Option<BridgeKind>, bool) {
        let chained = self.chains.get(c).and_then(|ch| ch.links.get(first + k));
        let reversed = chained.is_some_and(|l| l.reversed);
        match chained.and_then(|l| self.graph.stretches.get(l.stretch)) {
            Some(s) => (
                s.id.clone(),
                s.bridge_offset,
                s.bridge_kind.clone(),
                reversed,
            ),
            None => (String::new(), 0.0, None, reversed),
        }
    }

    /// Fits the road up to link `k` of the run (which starts at link `first` of chain `c`) and lays the bridge models along its chord.
    /// `exit_port` is the port the run ends at, given only where the run ends at a junction and this is its last
    /// forced element: where no road fits between the deck and that port, the deck is turned towards it.
    #[expect(clippy::too_many_arguments, reason = "the state of one run, passed on")]
    #[expect(
        clippy::too_many_lines,
        reason = "the cases of a deck's heading, in order"
    )]
    fn place_bridge(
        &mut self,
        line: &Polyline,
        (c, first): (usize, usize),
        k: usize,
        family: Family,
        drivable: bool,
        pose: &mut Pose,
        s_cur: &mut f64,
        exit_port: Option<Pose>,
        deck_limit: f64,
    ) -> Result<PlacedBridge, PlaceError> {
        let mut out = PlacedBridge {
            fit: Vec::new(),
            items: Vec::new(),
        };
        let s0 = line.link_start.get(k).copied().unwrap_or(0.0);
        let s1 = line
            .link_start
            .get(k + 1)
            .copied()
            .unwrap_or_else(|| line.total());
        let (p0, p1) = (line.pose_at(s0), line.pose_at(s1));
        let heading = (p1.x - p0.x).atan2(p1.y - p0.y);
        let chord = (p1.x - p0.x).hypot(p1.y - p0.y);
        let (id, offset, kind, reversed) = self.link_bridge((c, first), k);
        if let Some(BridgeKind::Panels {
            count,
            abreast,
            scale,
        }) = kind
        {
            let grid = (count, abreast, scale);
            return self.place_panels(line, k, (family, drivable), grid, (pose, s_cur), &id);
        }
        if let Some(BridgeKind::Curve { model, count }) = &kind
            && let Some(placed) = self.place_curve(
                line,
                k,
                (family, drivable),
                (model.as_str(), *count),
                offset,
                (pose, s_cur),
                &id,
                reversed,
            )?
        {
            return Ok(placed);
        }
        let fitted = match &kind {
            Some(BridgeKind::Model { count, .. } | BridgeKind::Curve { count, .. }) => Some(*count),
            _ => None,
        };
        let model = match &kind {
            Some(BridgeKind::Model { model, .. } | BridgeKind::Curve { model, .. }) => {
                self.catalog.bridges().iter().find(|b| &b.model == model)
            }
            _ => longest_bridge(self.catalog, family),
        };
        let Some(model) = model else {
            return Ok(out);
        };
        let length = model.length;
        let (count, shift) = match fitted {
            Some(count) => {
                let count = f64::from(u32::try_from(count).unwrap_or(u32::MAX)).max(1.0);
                let part = count * length;
                (
                    count,
                    Self::offset_in_link(offset, (s1 - s0) - part, reversed),
                )
            }
            None => ((chord / length).round().max(1.0), 0.0),
        };
        // a model lies on the straight line of its bridge, shifted along it where it is shorter than it
        let s0 = s0 + shift;
        let mut p0 = Pose {
            x: p0.x + shift * heading.sin(),
            y: p0.y + shift * heading.cos(),
            heading,
        };
        let beside = (pose.x - p0.x).hypot(pose.y - p0.y);
        // the road stands beside the start of the deck's line rather than on it and there is no room for an
        // approach: the deck hangs off a port at its entry, which the branch below turns it about
        let at_entry = s0 - *s_cur <= 1.0 && (1.0..=BRIDGE_PIN_MAX_M).contains(&beside);
        // the run ends at a junction port and there is no room for a road between the deck and the port: the
        // deck is turned about the start of its line towards the port, to close on it from its own side
        if let Some(port) = exit_port
            && !at_entry
            && line.total() - (s0 + count * length) <= JUNCTION_SPACING_M / 2.0 + 1.0
        {
            let aim = (port.x - p0.x).atan2(port.y - p0.y);
            let limit = BRIDGE_PIVOT_MAX_DEG.to_radians();
            let turn = wrap(aim - heading).clamp(-limit, limit);
            let turned = wrap(heading + turn);
            if turned.is_finite() {
                p0.heading = turned;
            }
        }
        let heading = p0.heading;
        // the model lies the way round the stretch is stored: its first port at the stretch's start
        let (entry, exit) = if reversed {
            (flip(&model.end), flip(&model.start))
        } else {
            (pose_of(&model.start), pose_of(&model.end))
        };
        if s0 - *s_cur > 1.0 {
            // the deck lies on its line; the approach closes on the deck's port
            let (pieces, end, port) = self.fit_approach(
                line,
                (*s_cur, s0),
                (p0, heading),
                (count * length, deck_limit),
                *pose,
                family,
                &id,
            )?;
            out.fit = pieces;
            *pose = port.unwrap_or(end);
            self.report_kink(&id, p0, *pose);
        } else if beside < 1.0 {
            self.report_kink(&id, p0, *pose);
            pose.heading = heading;
        } else if beside <= BRIDGE_PIN_MAX_M {
            // no room for an approach, and the road stands beside the start of the deck's line rather than on it:
            // the deck hangs off a port that does not point along its line, so it is turned about the port
            // towards its own line, by `BRIDGE_PIVOT_MAX_DEG` at most
            let end = (
                p0.x + count * length * heading.sin(),
                p0.y + count * length * heading.cos(),
            );
            let limit = BRIDGE_PIVOT_MAX_DEG.to_radians();
            let turn =
                wrap((end.0 - pose.x).atan2(end.1 - pose.y) - pose.heading).clamp(-limit, limit);
            let turned = Pose {
                heading: wrap(pose.heading + turn),
                ..*pose
            };
            if turned.heading.is_finite() {
                self.report_kink(&id, turned, *pose);
                *pose = turned;
            }
        }
        out.items = Self::lay_models(model, count, (entry, exit), (family, drivable), (pose, s0));
        *s_cur = if fitted.is_some() {
            (s0 + count * length).min(s1)
        } else {
            s1
        };
        Ok(out)
    }

    /// `count` copies of `model` end to end from `pose` (a model's first port at the pose, `entry` and `exit`
    /// being the ports in the order the road is driven), `s0` being the arclength of the first.
    fn lay_models(
        model: &BridgeModel,
        count: f64,
        (entry, exit): (Pose, Pose),
        (family, drivable): (Family, bool),
        (pose, s0): (&mut Pose, f64),
    ) -> Vec<Item> {
        let mut items = Vec::new();
        let mut laid = 0.0;
        while laid < count {
            let frame = Frame::through(&entry, *pose);
            let start = frame.pose(&entry);
            let end = frame.pose(&exit);
            items.push(Item {
                road: PlacedRoad {
                    slot: Slot {
                        stretch: String::new(),
                        index: 0,
                    },
                    kind: PlacedKind::Bridge,
                    family,
                    drivable,
                    model: model.model.clone(),
                    origin: frame.origin,
                    start,
                    end,
                    width: model.width,
                    scale: 1.0,
                    abreast: 1,
                },
                s: s0 + laid * model.length,
                link: None,
            });
            *pose = end;
            laid += 1.0;
        }
        items
    }

    /// How far from the start of the link, in driving direction, a model `gap` shorter than the stretch starts:
    /// where [`crate::bridgekind::fit_bridges`] put it (`offset` from the stored start), counted from the other
    /// end where the link is walked against the stored direction.
    fn offset_in_link(offset: f64, gap: f64, reversed: bool) -> f64 {
        if !(gap > 0.0 && gap.is_finite()) {
            return 0.0;
        }
        let stored = offset.clamp(0.0, gap);
        if reversed { gap - stored } else { stored }
    }

    /// Lays a grid of `count` steps along link `k` of the run, each `abreast` panels of their own size: a step is
    /// one panel long (`slab.along`) and the grid, `count` of them, is centred on the bridge's link, so that it
    /// reaches past each end by what the bridge lacks of a whole number of panels. Where the road before the link
    /// is shorter than that reach, the grid starts where the road does and the rest goes past the link's end. Each
    /// step runs chord to chord on the line's heading there. The road is fitted up to the start of the grid; the
    /// grid has no road under it.
    fn place_panels(
        &mut self,
        line: &Polyline,
        k: usize,
        (family, drivable): (Family, bool),
        (count, abreast, scale): (usize, usize, f64),
        (pose, s_cur): (&mut Pose, &mut f64),
        id: &str,
    ) -> Result<PlacedBridge, PlaceError> {
        let mut out = PlacedBridge {
            fit: Vec::new(),
            items: Vec::new(),
        };
        let Some(slab) = crate::bridgekind::panel_slab(self.catalog) else {
            return Ok(out);
        };
        let s0 = line.link_start.get(k).copied().unwrap_or(0.0);
        let s1 = line
            .link_start
            .get(k + 1)
            .copied()
            .unwrap_or_else(|| line.total());
        let count = count.max(1);
        let steps = f64::from(u32::try_from(count).unwrap_or(u32::MAX));
        let step = slab.along;
        if !(step.is_finite() && step > 0.0) {
            return Ok(out);
        }
        // the grid is a whole number of steps long but centred on the link: what the link lacks reaches into the
        // road at both ends, unless there is less road than that before it
        let over = (steps * step - (s1 - s0)) / 2.0;
        let start = if s0 - over < *s_cur {
            *s_cur
        } else {
            s0 - over
        };
        // every step runs chord to chord: from the line's point at its start to the one at its end, on the
        // heading of that chord; the grid's two ends are ports with the heading of the first and last step
        let chord = |i: usize| {
            let n = f64::from(u32::try_from(i).unwrap_or(u32::MAX));
            let (from, to) = (
                line.pose_at(start + n * step),
                line.pose_at(start + (n + 1.0) * step),
            );
            let heading = (to.x - from.x).atan2(to.y - from.y);
            (Pose { heading, ..from }, Pose { heading, ..to })
        };
        let first_step = chord(0).0;
        let last_step = chord(count - 1).1;
        if start - *s_cur > 1.0 {
            // the approach is fitted to the grid's start on its own heading (with a lead that is the deck's axis),
            // so that it closes in position; what turn is left is a kink
            let path = line.slice(*s_cur, start);
            let arrive = match path.as_slice() {
                [.., a, b] if a != b => Pose {
                    heading: (b.0 - a.0).atan2(b.1 - a.1),
                    ..first_step
                },
                _ => first_step,
            };
            let (pieces, end) = self.fit_part(&path, *pose, EndGoal::Fixed(arrive), family, id)?;
            self.report_kink(id, first_step, end);
            out.fit = pieces;
            *pose = end;
        } else {
            // no approach: the road is where the chain is, and the grid starts on the line; say so if they differ
            self.report_gap(id, first_step, *pose);
            self.report_kink(id, first_step, *pose);
        }
        let turn = if slab.along_x { PI / 2.0 } else { 0.0 };
        let width =
            f64::from(u32::try_from(abreast.max(1)).unwrap_or(u32::MAX)) * slab.across * scale;
        for i in 0..count {
            let (from, to) = chord(i);
            if (to.x - from.x).hypot(to.y - from.y) < 1e-6 {
                // a step past the end of the line has no chord to lie on: nothing to lay
                continue;
            }
            let n = f64::from(u32::try_from(i).unwrap_or(u32::MAX));
            out.items.push(Item {
                road: PlacedRoad {
                    slot: Slot {
                        stretch: String::new(),
                        index: 0,
                    },
                    kind: PlacedKind::Bridge,
                    family,
                    drivable,
                    model: slab.model.clone(),
                    origin: Pose {
                        x: f64::midpoint(from.x, to.x),
                        y: f64::midpoint(from.y, to.y),
                        heading: wrap(from.heading + turn),
                    },
                    start: from,
                    end: to,
                    width,
                    scale,
                    abreast: abreast.max(1),
                },
                s: start + (n + 0.5) * step,
                link: None,
            });
        }
        *pose = last_step;
        *s_cur = start + steps * step;
        Ok(out)
    }

    /// Lays the chain of `count` copies of `model` chord by chord along link `k` of the run, the first of them
    /// `offset` metres into the link (counted in the direction the run walks it, as the stretch's own start is
    /// stored): the stations come from [`crate::bridgekind::chord_stations`], so that every deck is a straight
    /// chord of the bridge's line and the next one starts at the port the one before it ends at, turned by at most
    /// [`crate::bridgekind::CHAIN_JOINT_MAX_DEG`]. The road is fitted up to the first deck.
    ///
    /// `None` where the line is too short or too bent for the chain here: the caller then lays the decks on the
    /// link's own chord and reports the kink.
    #[expect(clippy::too_many_arguments, reason = "the state of one run, passed on")]
    fn place_curve(
        &mut self,
        line: &Polyline,
        k: usize,
        (family, drivable): (Family, bool),
        (model_path, count): (&str, usize),
        offset: f64,
        (pose, s_cur): (&mut Pose, &mut f64),
        id: &str,
        reversed: bool,
    ) -> Result<Option<PlacedBridge>, PlaceError> {
        let Some(model) = self
            .catalog
            .bridges()
            .iter()
            .find(|b| b.model == model_path)
        else {
            return Ok(None);
        };
        let count = count.max(1);
        let chord = model.length;
        let s0 = line.link_start.get(k).copied().unwrap_or(0.0);
        let s1 = line
            .link_start
            .get(k + 1)
            .copied()
            .unwrap_or_else(|| line.total());
        let steps = f64::from(u32::try_from(count).unwrap_or(u32::MAX));
        let start = s0 + Self::offset_in_link(offset, (s1 - s0) - steps * chord, reversed);
        let Some(stations) =
            crate::bridgekind::chord_stations(&line.slice(s0, s1), start - s0, chord, count)
        else {
            return Ok(None);
        };
        // every chord: where it starts and where it ends, both on the line, on the heading of the chord
        let mut chords: Vec<(Pose, Pose)> = Vec::with_capacity(count);
        for i in 0..count {
            let (Some(&from_s), Some(&to_s)) = (stations.get(i), stations.get(i + 1)) else {
                return Ok(None);
            };
            let (from, to) = (line.pose_at(s0 + from_s), line.pose_at(s0 + to_s));
            let heading = (to.x - from.x).atan2(to.y - from.y);
            if !heading.is_finite() {
                return Ok(None);
            }
            chords.push((Pose { heading, ..from }, Pose { heading, ..to }));
        }
        let (Some(&(first, _)), Some(&(_, last))) = (chords.first(), chords.last()) else {
            return Ok(None);
        };
        let mut out = PlacedBridge {
            fit: Vec::new(),
            items: Vec::new(),
        };
        let first_station = s0 + stations.first().copied().unwrap_or(0.0);
        if first_station - *s_cur > 1.0 {
            // the approach is fitted to the first deck on the chord's heading, so that it closes in position; what
            // turn is left is a kink
            let path = line.slice(*s_cur, first_station);
            let arrive = match path.as_slice() {
                [.., a, b] if a != b => Pose {
                    heading: (b.0 - a.0).atan2(b.1 - a.1),
                    ..first
                },
                _ => first,
            };
            let (pieces, end) = self.fit_part(&path, *pose, EndGoal::Fixed(arrive), family, id)?;
            self.report_kink(id, first, end);
            out.fit = pieces;
            *pose = end;
        } else {
            // no approach: the road is where the chain is, and the chain starts on the line; say so if they differ
            self.report_gap(id, first, *pose);
            self.report_kink(id, first, *pose);
        }
        // the decks lie the way round the stretch is stored: the first at the stretch's start
        let (entry, exit) = if reversed {
            (flip(&model.end), flip(&model.start))
        } else {
            (pose_of(&model.start), pose_of(&model.end))
        };
        for (i, &(from, _)) in chords.iter().enumerate() {
            let station = s0 + stations.get(i).copied().unwrap_or(0.0);
            let mut chord_pose = from;
            out.items.extend(Self::lay_models(
                model,
                1.0,
                (entry, exit),
                (family, drivable),
                (&mut chord_pose, station),
            ));
        }
        *pose = last;
        *s_cur = s0 + stations.last().copied().unwrap_or(0.0);
        Ok(Some(out))
    }

    /// Fits the road from `pose` up to the port of a deck that starts at `deck` (a point on the line of the
    /// bridge, with the heading of its chord) at `s0`, `from_to` being where on the line the fit runs.
    /// A fit ends a degree or two off a heading, and a deck laid along that heading leaves its line (3.5 m
    /// over 100 m in the test of research 9.6): so the deck is laid on its line and slides along it in
    /// [`BRIDGE_SLIDE_STEP_M`] steps, the shorter slide first and `+` before `-`, until the approach ends
    /// within [`GAP_CLOSED_M`] and [`KINK_TOLERATED_DEG`] of the port. `reach` is the length of the deck and
    /// the room after its start on the line (the deck does not slide into what follows). Returns the pieces,
    /// the pose where they end and, if they closed on the port, the port, which is where the deck starts then.
    /// If no slide closes, or the fit to the deck's own place arrives more than [`BRIDGE_TURN_MAX_DEG`] off the
    /// chord (the road turns into the bridge), that fit is returned and the deck starts where it ends, as
    /// before: a deck moved further would stand on other ground.
    #[expect(
        clippy::too_many_arguments,
        reason = "the state of one approach, passed on"
    )]
    fn fit_approach(
        &mut self,
        line: &Polyline,
        from_to: (f64, f64),
        deck: (Pose, f64),
        reach: (f64, f64),
        pose: Pose,
        family: Family,
        stretch: &str,
    ) -> Result<(Vec<FitPiece>, Pose, Option<Pose>), PlaceError> {
        let (s_cur, s0) = from_to;
        let (p0, heading) = (deck.0, deck.1);
        let at = |slide: f64| Pose {
            x: p0.x + slide * heading.sin(),
            y: p0.y + slide * heading.cos(),
            heading,
        };
        'slides: for step in 0..=BRIDGE_SLIDE_STEPS {
            for sign in [1.0, -1.0] {
                if step == 0 && sign < 0.0 {
                    continue;
                }
                let slide = sign * BRIDGE_SLIDE_STEP_M * f64::from(step);
                let start_s = s0 + slide;
                if start_s - s_cur <= 1.0 || (slide > 0.0 && slide + reach.0 > reach.1) {
                    continue;
                }
                let goal = at(slide);
                let path = line.slice(s_cur, start_s);
                let fit = fit_line(&path, pose, EndGoal::Fixed(goal), self.pieces(family))
                    .map_err(|source| PlaceError::Fit {
                        stretch: stretch.to_string(),
                        source,
                    })?;
                if fit.gap_m <= GAP_CLOSED_M && fit.heading_error_deg <= KINK_TOLERATED_DEG {
                    let end = fit.pieces.last().map_or(pose, |p| p.end);
                    return Ok((fit.pieces, end, Some(goal)));
                }
                if step == 0 && fit.heading_error_deg > BRIDGE_TURN_MAX_DEG {
                    // the road arrives turned against the chord: the deck follows the road
                    break 'slides;
                }
            }
        }
        // no slide closes: the deck stays at its place and starts where the approach ends
        let (pieces, end) = self.fit_part(
            &line.slice(s_cur, s0),
            pose,
            EndGoal::Fixed(at(0.0)),
            family,
            stretch,
        )?;
        Ok((pieces, end, None))
    }

    /// Where a junction goes if its entry is at `at`, trying both ways round; the frame, whether it
    /// is flipped, and the pose where the through road leaves. `None` if it is more than the tolerance
    /// from the crossing.
    fn place_junction(
        plan: &Plan<'_>,
        point: (f64, f64),
        at: Pose,
        through_heading: f64,
    ) -> Option<(Frame, bool, Pose)> {
        let j = &*plan.junction;
        let mut best: Option<(Frame, bool, Pose, bool)> = None;
        for flipped in [false, true] {
            let (entry, exit) = if flipped {
                (flip(&j.end), flip(&j.start))
            } else {
                (pose_of(&j.start), pose_of(&j.end))
            };
            let frame = Frame::through(&entry, at);
            let exit_pose = frame.pose(&exit);
            // does the model's side port lie on the side where the real arm leaves?
            let wanted = plan.sides.first().map(|s| s.1);
            let port_right = j.side_ports.first().map(|port| {
                let world = frame.pose(&pose_of(port));
                (world.x - at.x) * through_heading.cos() - (world.y - at.y) * through_heading.sin()
                    > 0.0
            });
            let matches = j.side_ports.len() > 1 || wanted == port_right;
            if matches && best.is_none() {
                best = Some((frame, flipped, exit_pose, matches));
            }
        }
        let (frame, flipped, exit, _) = best?;
        let (entry, _) = if flipped {
            (flip(&j.end), flip(&j.start))
        } else {
            (pose_of(&j.start), pose_of(&j.end))
        };
        let a = frame.pose(&entry);
        let centre = (f64::midpoint(a.x, exit.x), f64::midpoint(a.y, exit.y));
        let off = (centre.0 - point.0).hypot(centre.1 - point.1);
        (off <= JUNCTION_TOLERANCE_M).then_some((frame, flipped, exit))
    }

    /// A side road that ends at the port of the junction `arm` starts from did not reach it (`gap` m short):
    /// tries the junction at [`JUNCTION_SHIFT_STEP_M`] steps along its through road, up to
    /// [`JUNCTION_SHIFT_MAX_M`] each way, `+` before `-`, refitting the end of the road (`path`, which ends
    /// at the port, from `pose`) to the port the junction would have there. The first shift that closes
    /// the road, else the one with the smallest gap, if it is smaller than `gap`, is noted in `found`
    /// for the next placement. The junction is taken on the line of its through road, which the placed
    /// junction follows to a fraction of a metre.
    fn repair_port(&mut self, arm: Arm, path: &[(f64, f64)], pose: Pose, family: Family, gap: f64) {
        let Some(&key) = self.fixed_from.get(&arm) else {
            return;
        };
        if self.is_ring(key.0) || self.found.contains_key(&key) {
            return;
        }
        let (Some(plan_id), Some(links), Some((_, rest))) = (
            self.plan_at(key.0, key.1),
            self.chains.get(key.0).map(|ch| ch.links.len()),
            path.split_last(),
        ) else {
            return;
        };
        let Some(plan) = self.plans.get(plan_id) else {
            return;
        };
        let line = self.polyline(key.0, 0, links.saturating_sub(1));
        let (Some(s_cross), half) = (
            line.link_start.get(key.1 + 1).copied(),
            plan.junction.half_length(),
        ) else {
            return;
        };
        let mut best: Option<(f64, f64)> = None;
        for step in 1..=JUNCTION_SHIFT_STEPS {
            for sign in [1.0, -1.0] {
                let shift = sign * JUNCTION_SHIFT_STEP_M * f64::from(step);
                let moved = s_cross + shift;
                if moved - half < 1.0 || moved + half > line.total() - 1.0 {
                    continue;
                }
                let at = line.pose_at(moved);
                let Some((frame, _, _)) = Self::place_junction(
                    plan,
                    (at.x, at.y),
                    line.pose_at(moved - half),
                    at.heading,
                ) else {
                    continue;
                };
                let Some(port) = self
                    .side_poses(plan_id, &frame)
                    .into_iter()
                    .find(|(a, _)| *a == arm)
                    .map(|(_, port)| port)
                else {
                    continue;
                };
                let arrive = Pose {
                    heading: wrap(port.heading + PI),
                    ..port
                };
                let mut trial = rest.to_vec();
                trial.push((port.x, port.y));
                // a fit that fails is no candidate
                let Ok(fit) = fit_line(&trial, pose, EndGoal::Fixed(arrive), self.pieces(family))
                else {
                    continue;
                };
                let end = fit.pieces.last().map_or(pose, |p| p.end);
                let missed = (end.x - arrive.x).hypot(end.y - arrive.y);
                if best.is_none_or(|(g, _)| missed < g) {
                    best = Some((missed, shift));
                }
                if missed <= GAP_TOLERATED_M {
                    self.found.insert(key, shift);
                    return;
                }
            }
        }
        if let Some((missed, shift)) = best
            && missed < gap
        {
            self.found.insert(key, shift);
        }
    }

    /// Where the junctions of the run `first..=last` of chain `c` sit along its line: the crossings
    /// themselves, moved along the line by the shift asked for. A shift is dropped (the junction stays at
    /// its crossing) if the junction would come within a metre of the ends of the run, over a bridge, on a
    /// ring, or less than one junction length from the junction before or after it, both at their final
    /// places; so a shifted junction never reaches or passes its neighbour.
    fn crossings(
        &self,
        c: usize,
        first: usize,
        last: usize,
        line: &Polyline,
    ) -> BTreeMap<usize, f64> {
        let bridges: Vec<(f64, f64)> = (first..=last)
            .filter(|k| self.bridge_chord(c, *k).is_some_and(|chord| chord > 0.0))
            .filter_map(|k| {
                Some((
                    line.link_start.get(k - first).copied()?,
                    line.link_start
                        .get(k + 1 - first)
                        .copied()
                        .unwrap_or_else(|| line.total()),
                ))
            })
            .collect();
        // (plan, crossing, half length, final place, whether it is moved)
        let mut at: Vec<(usize, f64, f64, f64, bool)> = Vec::new();
        for k in first..last {
            let (Some(plan_id), Some(s_cross)) = (
                self.plan_at(c, k),
                line.link_start.get(k + 1 - first).copied(),
            ) else {
                continue;
            };
            let Some(plan) = self.plans.get(plan_id) else {
                continue;
            };
            let half = plan.junction.half_length();
            let wanted = self.shifts.get(&(c, k)).copied().unwrap_or(0.0);
            let moved = s_cross + wanted;
            let fits = wanted.abs() > 1e-9
                && !self.is_ring(c)
                && moved - half >= 1.0
                && moved + half <= line.total() - 1.0
                && bridges
                    .iter()
                    .all(|(b0, b1)| moved + half <= *b0 || moved - half >= *b1);
            at.push((
                plan_id,
                s_cross,
                half,
                if fits { moved } else { s_cross },
                fits,
            ));
        }
        let mut spots: Vec<Spot> = at
            .iter()
            .map(|&(_, crossing, _, place, moved)| Spot {
                crossing,
                place,
                moved,
            })
            .collect();
        keep_apart(&mut spots);
        at.iter()
            .zip(&spots)
            .map(|(a, spot)| (a.0, spot.place))
            .collect()
    }

    /// The world poses of the side ports of a placed junction, matched with the side arms.
    fn side_poses(&self, plan_id: usize, frame: &Frame) -> Vec<(Arm, Pose)> {
        let Some(plan) = self.plans.get(plan_id) else {
            return Vec::new();
        };
        let ports: Vec<Pose> = plan
            .junction
            .side_ports
            .iter()
            .map(|p| frame.pose(&pose_of(p)))
            .collect();
        // the through heading is the one of the frame's entry; right of it is where the cross product
        // with the port direction is positive
        let through = frame.pose(&pose_of(&plan.junction.start)).heading;
        let right = |port: &Pose| (port.heading - through).sin() > 0.0;
        let mut out = Vec::new();
        let mut used = vec![false; ports.len()];
        for (arm, arm_right) in &plan.sides {
            let pick = ports
                .iter()
                .enumerate()
                .find(|(i, p)| !used.get(*i).copied().unwrap_or(true) && right(p) == *arm_right)
                .or_else(|| {
                    ports
                        .iter()
                        .enumerate()
                        .find(|(i, _)| !used.get(*i).copied().unwrap_or(true))
                });
            if let Some((i, port)) = pick {
                if let Some(u) = used.get_mut(i) {
                    *u = true;
                }
                out.push((*arm, *port));
            }
        }
        out
    }

    /// Gives the items their slots and adds them to the network.
    fn finish_unit(
        &mut self,
        links: &[crate::roadnet::ChainLink],
        line: &Polyline,
        mut items: Vec<Item>,
    ) {
        let n = links.len();
        for item in &mut items {
            if item.link.is_none() {
                item.link = Some(line.link_of(item.s).min(n.saturating_sub(1)));
            }
        }
        let id_of = |k: usize| {
            links
                .get(k)
                .and_then(|l| self.graph.stretches.get(l.stretch))
                .map(|s| s.id.clone())
                .unwrap_or_default()
        };
        // pieces per link in driving order
        let mut per_link: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, item) in items.iter().enumerate() {
            if matches!(item.road.kind, PlacedKind::Piece | PlacedKind::Bridge)
                && let Some(v) = item.link.and_then(|k| per_link.get_mut(k))
            {
                v.push(i);
            }
        }
        for (k, v) in per_link.iter().enumerate() {
            let reversed = links.get(k).is_some_and(|l| l.reversed);
            let ordered: Vec<usize> = if reversed {
                v.iter().rev().copied().collect()
            } else {
                v.clone()
            };
            for (index, &i) in ordered.iter().enumerate() {
                if let Some(item) = items.get_mut(i) {
                    item.road.slot = Slot {
                        stretch: id_of(k),
                        index: u32::try_from(index).unwrap_or(u32::MAX - 2),
                    };
                }
            }
        }
        for (at, item) in items.iter_mut().enumerate() {
            match item.road.kind {
                PlacedKind::Junction => {
                    let k = item.link.unwrap_or(0);
                    let (a, b) = (id_of(k), id_of(k + 1));
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    item.road.slot = Slot {
                        stretch: format!("{lo}|{hi}"),
                        index: 0,
                    };
                }
                PlacedKind::EndCap => {
                    // the cap a run starts with is the first item of the run
                    let (k, entering) = if at == 0 {
                        (0, true)
                    } else {
                        (n.saturating_sub(1), false)
                    };
                    let reversed = links.get(k).is_some_and(|l| l.reversed);
                    // the stored start of the stretch is where the chain enters it unless reversed
                    let at_stored_start = entering != reversed;
                    item.road.slot = Slot {
                        stretch: id_of(k),
                        index: if at_stored_start {
                            u32::MAX - 1
                        } else {
                            u32::MAX
                        },
                    };
                }
                _ => {}
            }
        }
        let base = self.out.roads.len();
        let ids: Vec<usize> = (0..items.len()).map(|i| base + i).collect();
        self.out.roads.extend(items.into_iter().map(|i| i.road));
        self.out.chains.push(ids);
    }
}

/// A model port used the other way round: same place, direction turned by π.
fn flip(port: &Port) -> Pose {
    Pose {
        x: port.x,
        y: port.z,
        heading: wrap(port.heading + PI),
    }
}

/// Places the network of `graph` with the pieces of `catalog`.
///
/// Chains are placed in rank order (a chain after those whose junctions it hangs on); a through road gets
/// a junction piece where a side road meets it, if the catalog has one for the pair and the fit passes
/// within 3 m of the crossing; side roads start at the junction's ports. Dead ends get an end cap, ends cut
/// at the map's edge (negative node ids) get none, tunnels get no pieces and are reported.
///
/// # Errors
/// [`PlaceError`] if a stretch cannot be fitted at all.
pub fn place_network(
    graph: &RoadGraph,
    catalog: &PieceCatalog,
) -> Result<PlacedNetwork, PlaceError> {
    let mut base = place_with_shifts(graph, catalog, BTreeMap::new())?;
    let mut shifts = base.found.clone();
    // the shifts found while placing the side roads are placed for real; if a through road's gap before
    // a junction grew, the shifts on that chain are taken back and the network is placed once more
    for attempt in 0..2 {
        if shifts.is_empty() {
            break;
        }
        let moved = match place_with_shifts(graph, catalog, shifts.clone()) {
            Ok(moved) => moved,
            Err(error) => {
                base.net
                    .warnings
                    .push(format!("junctions not moved to close roads: {error}"));
                break;
            }
        };
        let grown = through_grown(&base.through_gaps, &moved.through_gaps, &shifts);
        if grown.is_empty() {
            return Ok(if improves(&base.net, &moved.net) {
                moved.net
            } else {
                base.net
            });
        }
        if attempt == 1 {
            break;
        }
        shifts.retain(|key, _| !grown.contains(key));
    }
    Ok(base.net)
}

/// A junction on its through road: where its crossing is, where it sits, and whether that is moved.
struct Spot {
    crossing: f64,
    place: f64,
    moved: bool,
}

/// Puts a moved junction back at its crossing where it would be less than [`JUNCTION_SPACING_M`] from the junction
/// before or after it (the spots are in driving order), both at their final places. Putting one back can
/// free its neighbour, so this goes on until nothing changes.
fn keep_apart(spots: &mut [Spot]) {
    loop {
        let mut changed = false;
        for n in 0..spots.len() {
            let Some(spot) = spots.get(n) else { continue };
            if !spot.moved {
                continue;
            }
            let place = spot.place;
            let crossing = spot.crossing;
            let near = |m: Option<usize>| {
                m.and_then(|m| spots.get(m))
                    .is_some_and(|other| (other.place - place).abs() < JUNCTION_SPACING_M)
            };
            if (near(n.checked_sub(1)) || near(n.checked_add(1)))
                && let Some(spot) = spots.get_mut(n)
            {
                spot.place = crossing;
                spot.moved = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// The shifted junctions whose through road ends further from the goal of its approach than before, and more
/// than [`GAP_TOLERATED_M`] from it.
fn through_grown(base: &Shifts, moved: &Shifts, shifts: &Shifts) -> BTreeSet<(usize, usize)> {
    shifts
        .keys()
        .filter(|key| {
            let before = base.get(key).copied().unwrap_or(0.0);
            moved
                .get(key)
                .is_some_and(|gap| *gap > before + 1e-9 && *gap > GAP_TOLERATED_M)
        })
        .copied()
        .collect()
}

/// Whether a placement with moved junctions is better than the one without: fewer gaps (then a smaller sum of
/// them), and no junction piece lost and no join without a junction added.
fn improves(base: &PlacedNetwork, moved: &PlacedNetwork) -> bool {
    let junctions = |net: &PlacedNetwork| {
        net.roads
            .iter()
            .filter(|r| r.kind == PlacedKind::Junction)
            .count()
    };
    let gaps = |net: &PlacedNetwork| {
        (
            net.gaps.len(),
            net.gaps.iter().map(|g| g.gap_m).sum::<f64>(),
        )
    };
    let (before, after) = (gaps(base), gaps(moved));
    let fewer = after.0 < before.0 || (after.0 == before.0 && after.1 < before.1);
    fewer
        && junctions(moved) >= junctions(base)
        && moved.joins_without_junction.len() <= base.joins_without_junction.len()
}

/// One placement of the network.
struct Run {
    net: PlacedNetwork,
    /// The shifts that would close the side roads that did not close.
    found: Shifts,
    /// The gap of the through road before each junction, see [`Placer::through_gaps`].
    through_gaps: Shifts,
}

/// One placement with the junctions at `shifts` along their through roads.
fn place_with_shifts(
    graph: &RoadGraph,
    catalog: &PieceCatalog,
    shifts: Shifts,
) -> Result<Run, PlaceError> {
    let mut placer = Placer::new(graph, catalog, shifts);
    placer.analyse();
    let mut state = vec![0u8; placer.chains.len()];
    for c in 0..placer.chains.len() {
        placer.place_chain(c, &mut state)?;
    }
    let ends = &mut placer.out.ends_showing;
    ends.sort_by(|a, b| {
        a.at.0
            .total_cmp(&b.at.0)
            .then(a.at.1.total_cmp(&b.at.1))
            .then_with(|| a.stretch.cmp(&b.stretch))
    });
    ends.dedup_by(|a, b| a.stretch == b.stretch && bits(a.at) == bits(b.at));
    Ok(Run {
        net: placer.out,
        found: placer.found,
        through_gaps: placer.through_gaps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::testing::synthetic_catalog;
    use crate::features::{Feature, FeatureKind, Oneway, Source};
    use crate::overlay_end::CapAnchor;
    use crate::roadnet::build_graph;

    fn under_y_500() -> EndUnder {
        EndUnder {
            top: vec![(100.0, 500.0), (900.0, 500.0)],
            top_half: 2.5,
            top_family: None,
        }
    }

    /// A placer over one road, as far as `end_shows` needs it, and what it reported after `run`.
    fn reported(run: impl FnOnce(&mut Placer<'_>)) -> PlacedNetwork {
        let graph = build_graph(&[Feature {
            id: "osm/way/7/0".to_string(),
            way_id: 7,
            source: Source::Osm,
            kind: FeatureKind::Road {
                family: Family::Grav,
                drivable: true,
                bridge: false,
                tunnel: false,
                roundabout: false,
                layer: 0,
                use_sidepath: false,
                oneway: Oneway::No,
                paving: None,
                held: false,
                plan: false,
                earthwork: true,
                link: false,
            },
            points: vec![(0.0, 0.0), (0.0, 100.0)],
            nodes: vec![1, 2],
        }]);
        let catalog = synthetic_catalog();
        let mut placer = Placer::new(&graph, &catalog, BTreeMap::new());
        run(&mut placer);
        placer.out
    }

    #[test]
    fn an_end_that_shows_more_than_a_road_can_hide_is_a_gap_not_a_showing_end() {
        // the cap is 2.5 + 1.5 = 4 m: 20 m shows an end that does not lie under the road at all
        let end = Pose {
            x: 500.0,
            y: 480.0,
            heading: 0.0,
        };
        let net = reported(|p| p.end_shows(0, end, 20.0, 1.5, &under_y_500()));
        assert!(net.ends_showing.is_empty(), "{:?}", net.ends_showing);
        assert_eq!(net.gaps.len(), 1);
        let gap = &net.gaps[0];
        assert!(gap.short_of_road && !gap.nothing_placed);
        assert!((gap.gap_m - 17.5).abs() < 1e-9, "{}", gap.gap_m);
        assert_eq!(gap.at, (500.0, 480.0));
    }

    #[test]
    fn an_end_that_shows_a_little_is_a_showing_end_not_a_gap() {
        let end = Pose {
            x: 500.0,
            y: 499.0,
            heading: 0.0,
        };
        let net = reported(|p| p.end_shows(0, end, 0.5, 1.5, &under_y_500()));
        assert!(net.gaps.is_empty(), "{:?}", net.gaps);
        assert_eq!(net.ends_showing.len(), 1);
        assert!((net.ends_showing[0].shows_m - 0.5).abs() < 1e-9);
        // within the tolerance: nothing at all
        let net = reported(|p| p.end_shows(0, end, 0.05, 1.5, &under_y_500()));
        assert!(net.gaps.is_empty() && net.ends_showing.is_empty());
    }

    /// A pose coming down towards the line y = 500 from the north.
    fn from_the_north(x: f64, y: f64) -> Pose {
        Pose { x, y, heading: PI }
    }

    /// A cap of a surface that fades out early, like the street's: 6.25 m long, its road visible for 1.97 m of it.
    fn street_cap() -> CapShape {
        CapShape {
            len: 6.25,
            visible_m: 1.97,
            by: CapAnchor::Visible,
            family: Family::City,
        }
    }

    #[test]
    fn a_cap_that_does_not_reach_the_road_it_ends_under_is_a_gap() {
        // the cap's visible line stops 20 m from the centre line: the road does not reach the other one at all
        let net = reported(|p| {
            p.cap_end_gap(
                0,
                from_the_north(500.0, 521.97),
                &under_y_500(),
                street_cap(),
                1.0,
            );
        });
        assert_eq!(net.gaps.len(), 1, "{:?}", net.gaps);
        let gap = &net.gaps[0];
        assert!(gap.short_of_road && !gap.nothing_placed);
        assert!((gap.gap_m - 17.5).abs() < 1e-9, "{}", gap.gap_m);
        assert_eq!(gap.at, (500.0, 520.0));
        assert!(net.ends_showing.is_empty(), "{:?}", net.ends_showing);
    }

    #[test]
    fn a_visible_line_of_a_cap_that_lies_on_the_road_shows_nothing() {
        // the cap at right angles, its visible line 1.25 m from the centre line: on the road, so neither a gap nor a
        // showing end (a capped end is only reported where its visible line does not reach the road)
        let net = reported(|p| {
            p.cap_end_gap(
                0,
                from_the_north(500.0, 503.22),
                &under_y_500(),
                street_cap(),
                1.0,
            );
        });
        assert!(
            net.gaps.is_empty() && net.ends_showing.is_empty(),
            "{net:?}"
        );
    }

    #[test]
    fn the_faded_edge_of_a_dirt_or_gravel_cap_is_what_is_judged() {
        // a gravel cap, placed by its faded edge: 1.15 m from the centre line of a road of 2.5 m half width, as the
        // maps have it, nothing to report
        let cap = CapShape::of(Family::Grav, 6.25);
        let net = reported(|p| {
            p.cap_end_gap(0, from_the_north(500.0, 507.4), &under_y_500(), cap, 1.0);
        });
        assert!(
            net.gaps.is_empty() && net.ends_showing.is_empty(),
            "{net:?}"
        );
        // and one whose faded edge stays 5 m off the road is a gap, its last visible bit being 1.25 m from it
        let net = reported(|p| {
            p.cap_end_gap(0, from_the_north(500.0, 511.25), &under_y_500(), cap, 1.0);
        });
        assert_eq!(net.gaps.len(), 1, "{:?}", net.gaps);
        assert!(
            (net.gaps[0].gap_m - 2.5).abs() < 1e-9,
            "{}",
            net.gaps[0].gap_m
        );
    }

    #[test]
    fn a_start_is_reported_only_when_its_run_got_pieces() {
        let pose = Pose {
            x: 500.0,
            y: 499.0,
            heading: 0.0,
        };
        let pending = || Some((pose, 0.5, under_y_500()));
        let net = reported(|p| p.start_shows(0, pending(), false, 1.5));
        assert!(net.ends_showing.is_empty() && net.gaps.is_empty());
        let net = reported(|p| p.start_shows(0, pending(), true, 1.5));
        assert_eq!(net.ends_showing.len(), 1);
        let net = reported(|p| p.start_shows(0, None, true, 1.5));
        assert_eq!(net.ends_showing.len(), 0);
    }

    fn pose(x: f64, y: f64) -> Pose {
        Pose { x, y, heading: 0.0 }
    }

    #[test]
    fn the_next_part_starts_where_the_line_is_unless_the_part_arrived() {
        let start = pose(0.0, 0.0);
        let goal = pose(0.0, 100.0);
        // the part ended on its goal (within the tolerance) with pieces: the pose it ended in, as before
        let end = pose(0.5, 99.0);
        let part = |end, pieces| PartEnd::Fitted { end, goal, pieces };
        assert_eq!(next_pose(start, part(end, 9)), end);
        // it missed its goal by more than the tolerance: the stale pose is not carried on
        let missed = pose(40.0, 60.0);
        assert_eq!(next_pose(start, part(missed, 9)), goal);
        // it got no pieces: its end is the start pose, which is where the line was before it
        assert_eq!(next_pose(start, part(start, 0)), goal);
        // the junction after it was not placed: the line goes on from the goal the part was fitted to ...
        assert_eq!(
            next_pose(
                start,
                PartEnd::JunctionDropped {
                    reached: Some(goal)
                }
            ),
            goal
        );
        // ... and where no part was fitted before it, the pose stays
        assert_eq!(
            next_pose(start, PartEnd::JunctionDropped { reached: None }),
            start
        );
    }

    fn spots(list: &[(f64, f64, bool)]) -> Vec<Spot> {
        list.iter()
            .map(|&(crossing, place, moved)| Spot {
                crossing,
                place,
                moved,
            })
            .collect()
    }

    #[test]
    fn a_junction_moved_up_to_its_neighbour_stays() {
        // a junction shifted 25 m lands 5 m from the one 30 m on: it stays, the neighbour is untouched
        let mut list = spots(&[(0.0, 25.0, true), (30.0, 30.0, false)]);
        keep_apart(&mut list);
        assert!((list[0].place - 0.0).abs() < 1e-9 && !list[0].moved);
        assert!((list[1].place - 30.0).abs() < 1e-9);
        // one that passes its neighbour (shifted past it) stays too, so the order is kept
        let mut list = spots(&[(0.0, 25.0, true), (20.0, 20.0, false)]);
        keep_apart(&mut list);
        assert!((list[0].place - 0.0).abs() < 1e-9);
        // a shift that keeps a junction length from both neighbours is kept
        let mut list = spots(&[(0.0, 0.0, false), (30.0, 17.5, true), (60.0, 60.0, false)]);
        keep_apart(&mut list);
        assert!((list[1].place - 17.5).abs() < 1e-9 && list[1].moved);
        // two moved junctions that meet: the first goes back, which frees the second
        let mut list = spots(&[(0.0, 12.5, true), (25.0, 20.0, true)]);
        keep_apart(&mut list);
        assert!(!list[0].moved && list[1].moved);
    }

    #[test]
    fn a_junction_whose_through_gap_grows_loses_its_shift() {
        let base: Shifts = [((0, 1), 0.2), ((0, 2), 2.0), ((1, 1), 0.0), ((2, 1), 0.0)].into();
        // junction (0, 1) now misses by 1.5 m (grown, over the tolerance), (0, 2) by less than before,
        // (1, 1) by 0.4 m (grown, within the tolerance), (2, 1) by 3 m but it is not shifted
        let moved: Shifts = [((0, 1), 1.5), ((0, 2), 1.0), ((1, 1), 0.4), ((2, 1), 3.0)].into();
        let shifts: Shifts = [((0, 1), 6.25), ((0, 2), -6.25), ((1, 1), 12.5)].into();
        assert_eq!(
            through_grown(&base, &moved, &shifts),
            BTreeSet::from([(0, 1)])
        );
        assert!(through_grown(&base, &base, &shifts).is_empty());
    }

    fn network(gaps: usize, junctions: usize, joins: usize) -> PlacedNetwork {
        let mut net = PlacedNetwork::default();
        for _ in 0..gaps {
            net.gaps.push(RoadGap {
                stretch: String::new(),
                at: (0.0, 0.0),
                gap_m: 1.0,
                heading_error_deg: 0.0,
                nothing_placed: false,
                short_of_road: false,
            });
        }
        for _ in 0..junctions {
            net.roads.push(PlacedRoad {
                slot: Slot {
                    stretch: String::new(),
                    index: 0,
                },
                kind: PlacedKind::Junction,
                family: Family::Asf3,
                drivable: true,
                model: String::new(),
                origin: Pose {
                    x: 0.0,
                    y: 0.0,
                    heading: 0.0,
                },
                start: Pose {
                    x: 0.0,
                    y: 0.0,
                    heading: 0.0,
                },
                end: Pose {
                    x: 0.0,
                    y: 0.0,
                    heading: 0.0,
                },
                width: 6.0,
                scale: 1.0,
                abreast: 1,
            });
        }
        net.joins_without_junction = vec![(0.0, 0.0); joins];
        net
    }

    #[test]
    fn fewer_gaps_do_not_pay_for_a_lost_junction_or_a_new_join() {
        let base = network(5, 3, 1);
        assert!(improves(&base, &network(4, 3, 1)));
        assert!(!improves(&base, &network(5, 3, 1)));
        // a junction dropped (its side roads then have no port to miss)
        assert!(!improves(&base, &network(2, 2, 1)));
        // a join without junction added
        assert!(!improves(&base, &network(2, 3, 2)));
    }
}
