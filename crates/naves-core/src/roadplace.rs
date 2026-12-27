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
use crate::catalog::{
    BridgeModel, Family, Junction, PieceCatalog, PieceKind, Port, RoadLook, RoadPiece,
};
use crate::overlay_end::{
    CapShape, EndUnder, MIN_UNDER_M, SHOWS_TOLERATED_M, best_cap_depth, best_line_depth, cap_along,
    cap_fits, cap_miss, cap_short, default_depth, exposure, exposure_cap, fit_depths,
    meeting_angle_deg, shortfall,
};
use crate::railswitch::{
    self, LEAD_IN_M, Turnout, end_at, find_switches, lead_in_with_length, place_turnout, start_at,
};
use crate::roadfit::{
    EndGoal, FitAsk, FitError, FitPiece, FitRules, GAP_CLOSED_M, GAP_TOLERATED_M,
    KINK_TOLERATED_DEG, Pose, RAIL_SLACK_M, rail_pieces,
};
use crate::roadnet::{
    Chain, JunctionAngles, Ring, RoadGraph, Stretch, T_BEND_REACH_M, chains_with, junction_angles,
    overlay_rank, polyline_length, rings, slice_points,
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
/// How much longer than its line the pieces of a road that ends under another may be: by this share and by
/// [`END_DETOUR_M`]. The fit of a long road weaves about its line by up to a tenth of its length. Asked only of a
/// road that [`comes_back`] to the one it ends under.
const END_DETOUR_SHARE: f64 = 0.15;
/// The allowance of [`END_DETOUR_SHARE`] that does not depend on the length, in metres: two pieces of overshoot.
const END_DETOUR_M: f64 = 15.0;

/// Whether `pieces` go a long way round a line of `length` metres. A fit closed onto the cut of an end may circle to
/// arrive there.
fn detours(pieces: &[FitPiece], length: f64) -> bool {
    pieces
        .iter()
        .map(|p| (p.end.x - p.start.x).hypot(p.end.y - p.start.y))
        .sum::<f64>()
        > length * (1.0 + END_DETOUR_SHARE) + END_DETOUR_M
}
/// Whether the line, going back from its end as far as `most` metres, leaves the road it ends under (more than `left`
/// metres from its centre line) and comes back to it: a loop that ends under its own beginning.
fn comes_back(line: &Polyline, most: f64, under: &EndUnder, left: f64) -> bool {
    let total = line.total();
    let mut was_away = false;
    let mut depth = 0.0;
    while depth <= most {
        let at = line.pose_at(total - depth);
        if distance_to_path(&under.top, (at.x, at.y)) > left {
            was_away = true;
        } else if was_away {
            return true;
        }
        depth += 1.0;
    }
    false
}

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
    /// The steepest grade of the rail pieces of the network (rise over run), where the project sets it
    /// (`[rail] max_grade`); `None` is [`crate::rail::RAIL_MAX_GRADE`]. Read by the height solves; a network without
    /// rails does not look at it.
    pub rail_max_grade: Option<f64>,
    /// The indices into [`PlacedNetwork::roads`] of the profile pieces of abandoned railways (a trackbed: a path on the old
    /// line, pieces with no model). They keep a rail's limits but cost a road's weight in the grid solve. Set by the
    /// build when it adds the rails' pieces.
    pub path_roads: BTreeSet<usize>,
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

/// The angle `a`, in radians, as one of more than -π and at most π.
pub(crate) fn wrap(a: f64) -> f64 {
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

/// A row of panels along a line: where it starts, in metres along it, and how many panels of `step` metres.
struct PanelRow {
    start: f64,
    count: usize,
    step: f64,
}

impl PanelRow {
    fn steps(n: usize) -> f64 {
        f64::from(u32::try_from(n).unwrap_or(u32::MAX))
    }

    fn length(&self) -> f64 {
        Self::steps(self.count) * self.step
    }

    /// The panels that make up `length` metres, at least one.
    fn panels(&self, length: f64) -> usize {
        let mut n = 1;
        while Self::steps(n) * self.step < length - 1e-9 && n < 64 {
            n += 1;
        }
        n
    }

    /// Where the road beyond the row has less than a piece left to the port it has to meet, the row goes on to it,
    /// its start never before `from`.
    fn reach(&mut self, port: Option<f64>, shortest: f64, from: f64) {
        let Some(port) = port else {
            return;
        };
        let left = port - (self.start + self.length());
        if left > GAP_TOLERATED_M && left < shortest {
            self.count += self.panels(left);
            self.start = (port - self.length()).max(from);
        }
    }

    /// Moves the start back to `to` and lengthens the row so that it ends no sooner.
    fn back_to(&mut self, to: f64) {
        self.count += self.panels(self.start - to);
        self.start = to;
    }

    /// The ports of panel `i`: every step runs chord to chord, from the line's point at its start to the one at its
    /// end, on the heading of that chord.
    fn chord(&self, line: &Polyline, i: usize) -> (Pose, Pose) {
        let n = Self::steps(i);
        let (from, to) = (
            line.pose_at(self.start + n * self.step),
            line.pose_at(self.start + (n + 1.0) * self.step),
        );
        let heading = (to.x - from.x).atan2(to.y - from.y);
        (Pose { heading, ..from }, Pose { heading, ..to })
    }
}

/// The pieces one run is laid with.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PieceSet {
    family: Family,
    looks: Looks,
}

/// The looks of the stretches of a run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Looks {
    /// All the same.
    One(RoadLook),
    /// Some grey, some brown: the run is fitted with the pieces both sets have, and each is then taken from the set of
    /// the stretch it lies on ([`Placer::dress`]). So the sets change at a piece boundary and the fit needs no end there.
    Mixed,
}

/// The analysis of the network and the state of the placement.
struct Placer<'a> {
    graph: &'a RoadGraph,
    catalog: &'a PieceCatalog,
    /// The brown pieces that have a grey twin, and those twins, in the same order.
    in_both: Vec<RoadPiece>,
    twins: Vec<RoadPiece>,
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
    /// The arms above a trimmed arm, where they have different looks: the piece that lies across the crossing has the
    /// look of one of them, which is known once it is laid ([`Placer::end_under_of`]).
    mixed_tops: BTreeMap<Arm, Vec<Arm>>,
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
    /// The stretches of the bridges Náves added over water ([`place_network_over`]).
    added: Option<&'a BTreeSet<String>>,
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
        // in the order of the brown set
        let (in_both, twins) = catalog
            .pieces(Family::Asf3)
            .iter()
            .filter_map(|brown| {
                let twin = catalog
                    .grey()
                    .iter()
                    .find(|grey| catalog.brown_twin(grey) == Some(brown))?;
                Some((brown.clone(), twin.clone()))
            })
            .unzip();
        Placer {
            graph,
            catalog,
            in_both,
            twins,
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
            mixed_tops: BTreeMap::new(),
            cuts: BTreeSet::new(),
            overlay_points: BTreeSet::new(),
            refused_points: BTreeSet::new(),
            out: PlacedNetwork {
                rings,
                warnings: no_grey_set(graph, catalog).into_iter().collect(),
                ..PlacedNetwork::default()
            },
            joins: BTreeSet::new(),
            shifts,
            fixed_from: BTreeMap::new(),
            found: BTreeMap::new(),
            through_gaps: BTreeMap::new(),
            added: None,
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

    /// The set of pieces stretch `stretch` is laid with: its look, where the game has pieces for it.
    fn look(&self, stretch: usize) -> RoadLook {
        match self.graph.stretches.get(stretch) {
            Some(s) if s.family == Family::Asf3 && !self.catalog.grey().is_empty() => s.look,
            _ => RoadLook::Own,
        }
    }

    /// Whether one of the roads at the crossing between links `a` and `b` with the side arms `sides` is grey: no
    /// junction piece of the game has a grey arm.
    fn grey_crossing(&self, a: usize, b: usize, sides: &[Arm]) -> bool {
        [a, b]
            .into_iter()
            .chain(sides.iter().map(|arm| arm.0))
            .any(|stretch| self.look(stretch) == RoadLook::Grey)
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
                let sides = self.sides_at(node, exit, entry);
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
                let no_piece_here = too_close || beside_bridge || closed;
                let plan = if no_piece_here {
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
                    if self.refused_points.contains(&bits(at))
                        || (!no_piece_here && self.grey_crossing(a.stretch, b.stretch, &sides))
                    {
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

    /// The arms at `node` besides the two of the road that goes through.
    fn sides_at(&self, node: i64, exit: Arm, entry: Arm) -> Vec<Arm> {
        self.arms_at
            .get(&node)
            .into_iter()
            .flatten()
            .copied()
            .filter(|arm| *arm != exit && *arm != entry)
            .collect()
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
        // where the arms above have different colours, the one whose piece lies at the crossing tells the surface: until
        // the pieces are laid, the one that the crossing counts to on the road that goes through
        let mixed = top
            .windows(2)
            .any(|w| matches!(w, [p, q] if self.look(p.0) != self.look(q.0)));
        let covering = self
            .top_pair(top)
            .filter(|_| mixed)
            .map(|(p, q)| if self.enters(p) { p } else { q })
            .or(top.first().copied());
        let top_family = covering
            .and_then(|a| self.graph.stretches.get(a.0))
            .map(|s| s.family);
        let top_look = covering.map_or(RoadLook::Own, |a| self.look(a.0));
        if mixed {
            self.mixed_tops.insert(arm, top.to_vec());
        } else {
            self.mixed_tops.remove(&arm);
        }
        let top = self.top_line(top);
        self.under.insert(
            arm,
            EndUnder {
                top,
                top_half: half,
                top_family,
                top_look,
            },
        );
    }

    /// Whether the road that `arm` belongs to runs into its stretch there: [`Polyline::link_of`] counts the crossing to
    /// that stretch.
    fn enters(&self, arm: Arm) -> bool {
        self.chain_of
            .get(arm.0)
            .and_then(|c| self.chains.get(*c))
            .is_some_and(|chain| {
                let mut links = chain.links.iter();
                links.any(|l| (l.stretch, !l.reversed) == arm)
            })
    }

    /// The road that `arm` ends under. Where the arms above have different colours, its surface is that of the piece that
    /// lies across the crossing, of those laid already.
    fn end_under_of(&self, arm: Arm) -> Option<EndUnder> {
        let mut under = self.under.get(&arm).cloned()?;
        let Some(tops) = self.mixed_tops.get(&arm) else {
            return Some(under);
        };
        let ids: Vec<String> = tops.iter().filter_map(|a| self.stretch_id(a.0)).collect();
        let across = tops
            .first()
            .and_then(|a| self.arm_point(*a))
            .and_then(|at| {
                let off = |road: &PlacedRoad| {
                    let ends = [road.start, road.end].map(|end| (end.x, end.y));
                    crate::flat::segment_distance(at, ends[0], ends[1])
                };
                self.out
                    .roads
                    .iter()
                    .filter(|road| road.kind == PlacedKind::Piece)
                    .filter(|road| ids.contains(&road.slot.stretch))
                    .min_by(|a, b| off(a).total_cmp(&off(b)))
            });
        if let Some(road) = across {
            under.top_family = Some(road.family);
            under.top_look = RoadLook::of_model(&road.model);
        }
        Some(under)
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
        match (self.top_pair(arms), arms.first()) {
            (Some((p, q)), _) => {
                let mut line: Vec<(f64, f64)> = self.arm_reach(p).into_iter().rev().collect();
                line.extend(self.arm_reach(q).into_iter().skip(1));
                line
            }
            (None, Some(p)) => self.arm_reach(*p),
            (None, None) => Vec::new(),
        }
    }

    /// The two of `arms` that go most nearly straight on into each other: the road that runs through.
    fn top_pair(&self, arms: &[Arm]) -> Option<(Arm, Arm)> {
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
        best.map(|(_, p, q)| (p, q))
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
        // the piece as the catalog has it, and as it lies here (an X may be turned)
        let (found, junction) = match sides {
            [one] => {
                let Some(side) = family_of(*one) else {
                    return Err(None);
                };
                match self.catalog.t_junction(through_family, side) {
                    Some(j) => (j, Cow::Borrowed(j)),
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
                    Some(j) => (j, Cow::Borrowed(j)),
                    // an X looks the same either way round: the piece with the roles swapped,
                    // turned so that its through ports lie on the crossing arms
                    None => match self.catalog.x_junction(a, through_family) {
                        Some(j) => (j, Cow::Owned(swapped(j))),
                        None => return Err(None),
                    },
                }
            }
            _ => return Err(None),
        };
        let after = chain.links.get((link + 1) % chain.links.len().max(1));
        if self.grey_crossing(
            before_crossing.stretch,
            after.map_or(before_crossing.stretch, |l| l.stretch),
            sides,
        ) && !self.catalog.junction_takes_grey(found)
        {
            // the pair has no piece in grey: overlaid as every pair without a piece
            return Err(None);
        }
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

    /// The pieces a run is fitted with.
    fn pieces(&self, set: PieceSet) -> &[RoadPiece] {
        match set.looks {
            Looks::One(look) => self.catalog.pieces_of(set.family, look),
            Looks::Mixed => &self.in_both,
        }
    }

    /// The pieces of the run of `links`: those of its family and look.
    fn set_of(&self, family: Family, links: &[crate::roadnet::ChainLink]) -> PieceSet {
        let mut looks = links.iter().map(|l| self.look(l.stretch));
        let first = looks.next().unwrap_or_default();
        PieceSet {
            family,
            looks: if looks.all(|look| look == first) {
                Looks::One(first)
            } else {
                Looks::Mixed
            },
        }
    }

    /// The grey piece in the place of the brown one `road`, if it is one that a mixed run was fitted with. It enters
    /// where the brown one does; the shapes are within [`crate::catalog::TWIN_TOLERANCE_M`].
    fn dress(&self, road: &mut PlacedRoad) {
        let Some((brown, grey)) = self
            .in_both
            .iter()
            .zip(&self.twins)
            .find(|(brown, _)| brown.model == road.model)
        else {
            return;
        };
        let lies = Frame {
            origin: road.origin,
        };
        let off = |port: &Port| {
            let at = lies.pose(&pose_of(port));
            (at.x - road.start.x).hypot(at.y - road.start.y)
        };
        let (entry, exit) = if off(&brown.end) < off(&brown.start) {
            (flip(&grey.end), flip(&grey.start))
        } else {
            (pose_of(&grey.start), pose_of(&grey.end))
        };
        let frame = Frame::through(&entry, road.start);
        road.model.clone_from(&grey.model);
        road.origin = frame.origin;
        road.end = frame.pose(&exit);
    }

    /// The end cap of stretch `stretch`, of its own set.
    fn cap(&self, stretch: usize) -> Option<&RoadPiece> {
        let family = self.graph.stretches.get(stretch)?.family;
        self.catalog
            .pieces_of(family, self.look(stretch))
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
        let _span = tracing::debug_span!("fn.roadplace.place_chain", chain = c).entered();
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

    /// The length of the shortest straight of `set`, the measure of what a road can be made of.
    fn shortest_straight(&self, set: PieceSet) -> f64 {
        self.pieces(set)
            .iter()
            .filter(|p| p.kind == PieceKind::Straight)
            .map(|p| (p.end.x - p.start.x).hypot(p.end.z - p.start.z))
            .fold(f64::INFINITY, f64::min)
    }

    /// The length of the shortest piece of `set` that a road is made of.
    fn shortest_piece(&self, set: PieceSet) -> f64 {
        self.pieces(set)
            .iter()
            .filter(|p| p.kind != PieceKind::EndCap)
            .map(|p| (p.end.x - p.start.x).hypot(p.end.z - p.start.z))
            .fold(f64::INFINITY, f64::min)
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
    /// of its set: a gap as long as the part, at its start.
    fn report_unplaced(&mut self, stretch: &str, set: PieceSet, path: &[(f64, f64)]) {
        let length: f64 = path
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some((b.0 - a.0).hypot(b.1 - a.1)),
                _ => None,
            })
            .sum();
        let shortest = self.shortest_piece(set);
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
        set: PieceSet,
        stretch: &str,
    ) -> Result<(Vec<FitPiece>, Pose), PlaceError> {
        let (pieces, end) = self.fit_quiet(path, pose, goal, set, stretch)?;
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
        set: PieceSet,
        stretch: &str,
    ) -> Result<(Vec<FitPiece>, Pose), PlaceError> {
        self.fit_ruled(path, pose, goal, set, stretch, &FitRules::road())
    }

    /// [`Self::fit_quiet`] as `rules` say.
    fn fit_ruled(
        &self,
        path: &[(f64, f64)],
        pose: Pose,
        goal: EndGoal,
        set: PieceSet,
        stretch: &str,
        rules: &FitRules,
    ) -> Result<(Vec<FitPiece>, Pose), PlaceError> {
        let fit = self
            .catalog
            .fits()
            .fit(path, pose, goal, self.pieces(set), rules)
            .map_err(|source| PlaceError::Fit {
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
        let set = self.set_of(family, &links);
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
        let width = self.pieces(set).first().map_or(0.0, |p| p.width);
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
        // the caps are those of the stretches at the two ends
        let cap = self.cap(entry_arm.0).cloned();
        let shape_of = |cap: &RoadPiece| CapShape::of_model(family, &cap.model, cap.chord());
        let cap_shape = cap.as_ref().map(shape_of);
        let mut start_shows: Option<(Pose, f64, EndUnder)> = None;
        // the road under which the cap at the start of this run lies, where the family has one
        let mut capped_start: Option<EndUnder> = None;
        let trim_start = match (self.end_under_of(entry_arm), fixed_start) {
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
        // where the road after a bridge has to meet a port: the next junction, or the one the run ends at
        let end_port = fixed_end.map(|port| line.project((port.x, port.y)));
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
                        set,
                        drivable,
                        &mut pose,
                        &mut s_cur,
                        exit_port,
                        starts.get(i + 1).copied().unwrap_or_else(|| line.total()) - s_event - 1.0,
                        starts.get(i + 1).copied().or(end_port),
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
                    self.fit_part(&path, pose, EndGoal::Fixed(goal), set, &stretch_id)?;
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
            && let Some(under) = self.end_under_of(exit_arm)
            && !ring
            && fixed_end.is_none()
            && path.len() >= 2
        {
            let _entered = tracing::debug_span!("fn.roadplace.end_depth").entered();
            let whole = path.clone();
            let half = width / 2.0;
            // the maps end the road with the family's fading cap, the line that places it on the road above and its
            // opaque part on it too, continuing the road; where the cap does not fit, the road is cut square under
            // that road as before
            let capped = self.capped_end(
                &line,
                pose,
                s_cur,
                (tail.stretch, &stretch_id),
                set,
                &under,
                half,
            )?;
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
                if let Some(cap) = self.cap(tail.stretch).map(shape_of) {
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
                self.prefetch_end_fits(&line, s_cur, pose, &depths, set);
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
                        let (pieces, end) = self.fit_quiet(&trial, pose, goal, set, &stretch_id)?;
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
                        self.report_unplaced(&stretch_id, set, &whole);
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
            let (pieces, end) = self.fit_part(&path, pose, goal, set, &stretch_id)?;
            if pieces.is_empty() && matches!(goal, EndGoal::Free) {
                self.report_unplaced(&stretch_id, set, &path);
            }
            if let EndGoal::Fixed(arrive) = goal
                && fixed_end.is_some()
                && !ring
            {
                let gap = (end.x - arrive.x).hypot(end.y - arrive.y);
                if gap > GAP_TOLERATED_M {
                    self.repair_port(exit_arm, &path, before, set, gap);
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
        if cap_end && let Some(cap) = self.cap(tail.stretch).cloned() {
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
        self.finish_unit(&links, &line, items, set);
        Ok(())
    }

    /// Fits the first of the cuts at `depths` in parallel, once with a free end and once closed onto the cut: the memo
    /// makes the fits of the depth search that follows hits (same output).
    fn prefetch_end_fits(
        &self,
        line: &Polyline,
        s_cur: f64,
        pose: Pose,
        depths: &[f64],
        set: PieceSet,
    ) {
        let prefetch_count = rayon::current_num_threads();
        if prefetch_count <= 1 {
            return;
        }
        let total = line.total();
        let mut asks: Vec<FitAsk> = Vec::new();
        for &depth in depths {
            let s_end = (total - depth).max(s_cur);
            let mut trial = line.slice(s_cur, s_end);
            trial.dedup();
            if trial.len() < 2 {
                continue;
            }
            let cut = line.pose_at(s_end);
            asks.push((trial.clone(), pose, EndGoal::Free));
            asks.push((trial, pose, EndGoal::Fixed(cut)));
            if asks.len() >= prefetch_count {
                break;
            }
        }
        asks.truncate(prefetch_count);
        self.catalog
            .fits()
            .prefetch(&asks, self.pieces(set), &FitRules::road());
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
        (tail, stretch): (usize, &str),
        set: PieceSet,
        under: &EndUnder,
        half: f64,
    ) -> Result<Option<(Vec<FitPiece>, FitPiece, Pose)>, PlaceError> {
        let Some(cap) = self.cap(tail).cloned() else {
            return Ok(None);
        };
        let total = line.total();
        let shape = CapShape::of_model(set.family, &cap.model, cap.chord());
        let most = total - s_cur - half;
        let Some((_, finest)) =
            best_cap_depth(most, shape, 1.0, under, |depth| line.pose_at(total - depth))
        else {
            return Ok(None);
        };
        let returns = comes_back(line, most, under, under.top_half + shape.len);
        let depths = fit_depths(finest, most, under);
        self.prefetch_end_fits(line, s_cur, pose, &depths, set);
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
            let length = polyline_length(&trial);
            for goal in [EndGoal::Free, EndGoal::Fixed(cut)] {
                let (pieces, end) = self.fit_quiet(&trial, pose, goal, set, stretch)?;
                // however well a cap would lie at its end
                if returns && detours(&pieces, length) {
                    continue;
                }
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
        set: PieceSet,
        drivable: bool,
        pose: &mut Pose,
        s_cur: &mut f64,
        exit_port: Option<Pose>,
        deck_limit: f64,
        next_port: Option<f64>,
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
            return self.place_panels(
                line,
                k,
                (set, drivable),
                grid,
                (pose, s_cur),
                (&id, next_port),
            );
        }
        if let Some(BridgeKind::Curve { model, count }) = &kind
            && let Some(placed) = self.place_curve(
                line,
                k,
                (set, drivable),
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
            _ => longest_bridge(self.catalog, set.family),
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
                set,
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
        out.items = Self::lay_models(
            model,
            count,
            (entry, exit),
            (set.family, drivable),
            (pose, s0),
        );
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

    /// The road from where the run is to the start of the panel row `row`, fitted to the row's own heading; what is
    /// left is told as a gap or a kink. A row Náves added (`shortest` straight given) moves its start to where the road
    /// ends, when less than a straight is left to it or the pieces stop that far short.
    fn approach_row(
        &mut self,
        line: &Polyline,
        row: &mut PanelRow,
        shortest: Option<f64>,
        (set, id): (PieceSet, &str),
        (pose, s_cur): (&mut Pose, &mut f64),
    ) -> Result<Vec<FitPiece>, PlaceError> {
        if let Some(shortest) = shortest
            && row.start - *s_cur > 0.0
            && row.start - *s_cur < shortest
        {
            row.back_to(*s_cur);
        }
        if row.start - *s_cur <= 1.0 {
            // no approach: the road is where the chain is, and the grid starts on the line; say so if they differ
            let first_step = row.chord(line, 0).0;
            self.report_gap(id, first_step, *pose);
            self.report_kink(id, first_step, *pose);
            return Ok(Vec::new());
        }
        // the approach is fitted to the grid's start on its own heading (with a lead that is the deck's axis),
        // so that it closes in position; what turn is left is a kink
        let path = line.slice(*s_cur, row.start);
        let first_step = row.chord(line, 0).0;
        let arrive = match path.as_slice() {
            [.., a, b] if a != b => Pose {
                heading: (b.0 - a.0).atan2(b.1 - a.1),
                ..first_step
            },
            _ => first_step,
        };
        let (pieces, end) = self.fit_ruled(
            &path,
            *pose,
            EndGoal::Fixed(arrive),
            set,
            id,
            &FitRules::road_to_deck(),
        )?;
        let miss = (end.x - arrive.x).hypot(end.y - arrive.y);
        let back = row.start - line.project((end.x, end.y)).max(*s_cur);
        if shortest.is_some_and(|s| miss > GAP_TOLERATED_M && back > 0.0 && back <= s) {
            row.back_to(row.start - back);
            // the row starts on the line: what the pieces miss beside it stays, and is told
            self.report_gap(id, row.chord(line, 0).0, end);
        } else {
            self.report_gap(id, arrive, end);
        }
        self.report_kink(id, row.chord(line, 0).0, end);
        *pose = end;
        Ok(pieces)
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
        (set, drivable): (PieceSet, bool),
        (count, abreast, scale): (usize, usize, f64),
        (pose, s_cur): (&mut Pose, &mut f64),
        (id, next_port): (&str, Option<f64>),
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
        let step = slab.along;
        if !(step.is_finite() && step > 0.0) {
            return Ok(out);
        }
        // the grid is a whole number of steps long but centred on the link: what the link lacks reaches into the
        // road at both ends, unless there is less road than that before it
        let mut row = PanelRow {
            start: 0.0,
            count,
            step,
        };
        let over = (row.length() - (s1 - s0)) / 2.0;
        row.start = if s0 - over < *s_cur {
            *s_cur
        } else {
            s0 - over
        };
        // a row over water that Náves added moves its ends to where the road pieces reach
        let shortest = self
            .added
            .is_some_and(|added| added.contains(id))
            .then(|| self.shortest_straight(set));
        if let Some(shortest) = shortest {
            row.reach(next_port, shortest, *s_cur);
        }
        out.fit = self.approach_row(line, &mut row, shortest, (set, id), (pose, s_cur))?;
        let count = row.count;
        let start = row.start;
        let chord = |i: usize| row.chord(line, i);
        let last_step = chord(count - 1).1;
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
                    family: set.family,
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
        *s_cur = start + row.length();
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
        (set, drivable): (PieceSet, bool),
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
            let rules = FitRules::road_to_deck();
            let (pieces, end) =
                self.fit_ruled(&path, *pose, EndGoal::Fixed(arrive), set, id, &rules)?;
            self.report_gap(id, arrive, end);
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
                (set.family, drivable),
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
        set: PieceSet,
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
                let fit = self
                    .catalog
                    .fits()
                    .fit(
                        &path,
                        pose,
                        EndGoal::Fixed(goal),
                        self.pieces(set),
                        &FitRules::road_to_deck(),
                    )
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
        let (pieces, end) = self.fit_ruled(
            &line.slice(s_cur, s0),
            pose,
            EndGoal::Fixed(at(0.0)),
            set,
            stretch,
            &FitRules::road_to_deck(),
        )?;
        self.report_gap(stretch, at(0.0), end);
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
    fn repair_port(&mut self, arm: Arm, path: &[(f64, f64)], pose: Pose, set: PieceSet, gap: f64) {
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
                let Ok(fit) = self.catalog.fits().fit(
                    &trial,
                    pose,
                    EndGoal::Fixed(arrive),
                    self.pieces(set),
                    &FitRules::road(),
                ) else {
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
        set: PieceSet,
    ) {
        let n = links.len();
        for item in &mut items {
            if item.link.is_none() {
                item.link = Some(line.link_of(item.s).min(n.saturating_sub(1)));
            }
            let lies_on = item.link.and_then(|k| links.get(k));
            if set.looks == Looks::Mixed
                && item.road.kind == PlacedKind::Piece
                && lies_on.is_some_and(|l| self.look(l.stretch) == RoadLook::Grey)
            {
                self.dress(&mut item.road);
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

/// The warning about roads that should be grey in a game without the grey pieces, if there is one: they are laid brown.
fn no_grey_set(graph: &RoadGraph, catalog: &PieceCatalog) -> Option<String> {
    let grey = graph
        .stretches
        .iter()
        .filter(|s| s.family == Family::Asf3 && s.look == RoadLook::Grey && !s.tunnel)
        .count();
    (grey > 0 && catalog.grey().is_empty()).then(|| {
        format!(
            "the grey pieces of the 7 m road (asf3sakhal in sakhal/addons/structures_sakhal.pbo) are not in the \
             game's files or cannot be read: {grey} streets are laid with the brown ones"
        )
    })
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
    place_network_over(graph, catalog, &BTreeSet::new())
}

/// [`place_network`] where `added` are the stretches of the bridges that Náves added over water. A panel row of such a
/// stretch moves its ends outwards to where the road pieces beside it reach, at most one panel, or to the end of the
/// room where less than the shortest road piece is left, so that no gap stays beside it; a bridge of
/// OpenStreetMap stays as it is.
///
/// # Errors
/// [`PlaceError`] if a stretch cannot be fitted at all.
pub fn place_network_over(
    graph: &RoadGraph,
    catalog: &PieceCatalog,
    added: &BTreeSet<String>,
) -> Result<PlacedNetwork, PlaceError> {
    let _span = tracing::debug_span!("fn.roadplace.place_network").entered();
    let mut base = place_with_shifts(graph, catalog, BTreeMap::new(), added)?;
    let mut shifts = base.found.clone();
    // the shifts found while placing the side roads are placed for real; if a through road's gap before
    // a junction grew, the shifts on that chain are taken back and the network is placed once more
    for attempt in 0..2 {
        if shifts.is_empty() {
            break;
        }
        let moved = match place_with_shifts(graph, catalog, shifts.clone(), added) {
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
    added: &BTreeSet<String>,
) -> Result<Run, PlaceError> {
    let _span = tracing::debug_span!("fn.roadplace.place_with_shifts").entered();
    let mut placer = Placer::new(graph, catalog, shifts);
    placer.added = Some(added);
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

/// The track pieces of a rail stretch, fitted.
#[derive(Debug, Clone, PartialEq)]
pub struct RailPlaced {
    /// The set the pieces are from: [`Family::Rail`] or [`Family::RailSmall`]. Task 12 counts these.
    pub set: Family,
    /// The pieces, end to end from the start of the stretch.
    pub pieces: Vec<FitPiece>,
    /// How far the end of the last piece is from the end of the line, in metres.
    pub gap_m: f64,
    /// The largest distance of a piece from the line, in metres.
    pub max_deviation_m: f64,
    /// Whether the end closed: [`RailPlaced::gap_m`] is within the set's `end_closure_m` (for a bridge: the chain covers
    /// the line, or misses its end by no more than that). A stretch that did not close keeps its pieces (the miss is
    /// within the lateral tolerance) and is reported as `rail_gap`, also in the middle of a line.
    pub closed: bool,
    /// The pose at the end of the last piece (the start pose for a stretch without pieces): where the next stretch of
    /// the line starts.
    pub end: Pose,
    /// What the pieces are, for a bridge stretch: the chain of rail bridge models that took the place of the track
    /// ([`place_rail_bridge`]); `None` for track.
    pub bridge: Option<RailBridgeChoice>,
}

/// The chain of rail bridge models laid for a bridge stretch ([`place_rail_bridge`]): what was chosen and why it is
/// not the length of the line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailBridgeChoice {
    /// How many `Rail_Bridge_15_End` ends: 2, or fewer where the bridge is shorter than two ends.
    pub ends: u32,
    /// How many of the longest bridge model (`Rail_Bridge_40`).
    pub long: u32,
    /// How many of the shorter one (`Rail_Bridge_15`).
    pub short: u32,
    /// The length of the chain along its pieces' end points, in metres.
    pub chain_m: f64,
    /// The length of the line to cover, in metres.
    pub wanted_m: f64,
}

impl RailBridgeChoice {
    /// The choice in words, for a finding: "2 ends, 1 x 40 m, 3 x 15 m: 85.9 m for 86.0 m".
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "{} end(s), {} long and {} short bridge model(s): {:.2} m for a line of {:.2} m",
            self.ends, self.long, self.short, self.chain_m, self.wanted_m
        )
    }
}

/// What a missing end costs in the choice of a rail bridge chain, in metres of length: a bridge has an end at both
/// sides where it fits.
const BRIDGE_END_COST_M: f64 = 3.0;

/// The models of a rail bridge chain: the end and the two lengths, by the catalog's classification (the curved and the
/// three-track models are not used).
fn rail_bridge_models(catalog: &PieceCatalog, set: Family) -> Option<RailBridgeModels<'_>> {
    use crate::catalog::RailPart;
    let usable = |p: &&crate::catalog::RailPiece| {
        p.ports.len() == 2
            && p.length_m.is_finite()
            && p.length_m > 1.0
            && !p.model.contains("curve")
    };
    let pieces = catalog.rail(set);
    let end = pieces
        .iter()
        .filter(|p| p.part == RailPart::BridgeEnd)
        .find(usable)?;
    let mut bridges: Vec<&crate::catalog::RailPiece> = pieces
        .iter()
        .filter(|p| p.part == RailPart::Bridge)
        .filter(usable)
        .collect();
    bridges.sort_by(|a, b| {
        b.length_m
            .total_cmp(&a.length_m)
            .then(a.model.cmp(&b.model))
    });
    let long = *bridges.first()?;
    let short = *bridges.last()?;
    Some(RailBridgeModels { end, long, short })
}

struct RailBridgeModels<'a> {
    end: &'a crate::catalog::RailPiece,
    long: &'a crate::catalog::RailPiece,
    short: &'a crate::catalog::RailPiece,
}

/// A count of bridge models from a length over a piece length: the number clamped to 0 to 100 000 (a chain of at most
/// 20 km of models of more than a metre each).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=100000 and rounded down before the cast"
)]
fn count_of(v: f64) -> u32 {
    v.clamp(0.0, 100_000.0).floor() as u32
}

/// How many ends, long and short models cover `wanted` metres best: two ends (one where the line is shorter than two of
/// them, none where it is shorter than one) and as many long ones as fit, the short ones filling up.
///
/// A chain that covers the line (its length at least `wanted` less the end closure of the rail rules, `closure`) wins over one that falls short, and
/// may reach past the line's end by up to one short model (an end of the bridge may stand in the terrain beyond the
/// line); among the covering ones the least overshoot wins, with [`BRIDGE_END_COST_M`] for an end that is left out. Only
/// where no chain covers (a line too short for any piece within the overshoot gets the shortest single piece) the
/// nearest sum is taken.
fn bridge_counts(wanted: f64, end: f64, long: f64, short: f64, closure: f64) -> (u32, u32, u32) {
    let mut covering: Option<(f64, (u32, u32, u32))> = None;
    let mut nearest: Option<(f64, (u32, u32, u32))> = None;
    let wanted = wanted.clamp(0.0, 20_000.0);
    for ends in [2_u32, 1, 0] {
        let rest = wanted - f64::from(ends) * end;
        let max_long = (rest.max(0.0) / long).floor() + 1.0;
        for n_long in 0..=count_of(max_long) {
            let after = rest - f64::from(n_long) * long;
            let base = (after / short).floor().max(0.0);
            for n_short in [base, base + 1.0, base + 2.0] {
                let n_short = count_of(n_short);
                let total =
                    f64::from(ends) * end + f64::from(n_long) * long + f64::from(n_short) * short;
                if total <= 0.0 {
                    continue;
                }
                let cost = (total - wanted).abs() + f64::from(2 - ends) * BRIDGE_END_COST_M;
                let slot = if total >= wanted - closure && total <= wanted + short {
                    &mut covering
                } else {
                    &mut nearest
                };
                if slot.is_none_or(|(c, _)| cost < c - 1e-9) {
                    *slot = Some((cost, (ends, n_long, n_short)));
                }
            }
        }
    }
    covering
        .or(nearest)
        .map_or_else(|| (1, 0, 0), |(_, counts)| counts)
}

/// Lays a chain of rail bridge models along `path`, the line of a bridge stretch, from its start (`from`, the end pose of
/// the track before it, or the first point with the heading of the first segment): a `Rail_Bridge_15_End` at each end
/// (the ramp end outward), `Rail_Bridge_40` as many as fit and `Rail_Bridge_15` to fill (see `bridge_counts`), end to end by
/// each model's own end points, so that the track after the bridge starts at its end pose. The pieces are
/// [`crate::catalog::RailPart::Bridge`] and [`crate::catalog::RailPart::BridgeEnd`] models of `set`.
///
/// A chain covers its line where it can and may reach past its end by up to one short model; where it cannot cover it,
/// it is the nearest sum, [`RailPlaced::closed`] is false and [`RailBridgeChoice::describe`] says what was laid. Each
/// piece lies straight along the chord from where the one before ends to the line one piece length on, so a bridge on a
/// curve is a chain of chords; the first piece keeps the heading of `from`. A chain that strays from the line by more than
/// the set's lateral tolerance is tried again with the short models only; if that strays too, the bridge is left out.
///
/// The ramp end of `Rail_Bridge_15_End` is taken to be the end of its first end point (the lower z): its box reaches
/// 0.6 m beyond it and 0.07 m beyond the other (to be seen in the game). The last end lies turned round (its pose is
/// reversed: its pitch is the grade's with the other sign, see the build's pitches).
///
/// A double-track line gets this single-track bridge too (the game has no double-track rail bridge): the second track has
/// no bridge of its own.
///
/// Only a standard-gauge bridge has models (`structures_rail.pbo` has the bridges; the narrow-gauge set has none): `None`
/// for a `set` without them, and for a line with no length, which the track fit then judges. `Some(Err)` (with
/// [`RailLeftOut::bridge`] set, "curve too tight for the bridge models") where no chain follows the line: no track is laid
/// over the gap either.
///
/// # Errors
/// [`RailLeftOut`] as above, inside the `Some`.
#[must_use]
pub fn place_rail_bridge(
    catalog: &PieceCatalog,
    set: Family,
    path: &[(f64, f64)],
    from: Option<Pose>,
) -> Option<Result<RailPlaced, RailLeftOut>> {
    let models = rail_bridge_models(catalog, set)?;
    let (&first, _) = (path.first()?, path.last()?);
    let heading = path.windows(2).find_map(|w| match w {
        [a, b] if (b.0 - a.0).hypot(b.1 - a.1) > 1e-6 => Some((b.0 - a.0).atan2(b.1 - a.1)),
        _ => None,
    })?;
    let start = from.unwrap_or(Pose {
        x: first.0,
        y: first.1,
        heading,
    });
    if !(start.x.is_finite() && start.y.is_finite() && start.heading.is_finite()) {
        return None;
    }
    let total = polyline_length(path);
    let wanted = (total - crate::rail::along_line(path, (start.x, start.y))).max(0.0);
    if !wanted.is_finite() || wanted < 1.0 {
        return None;
    }
    let rules = FitRules::for_family(catalog, set);
    let mut strayed = 0.0_f64;
    for short_only in [false, true] {
        if short_only && models.long.model == models.short.model {
            break;
        }
        match lay_bridge_chain(&models, short_only, path, start, wanted, &rules, set) {
            Ok(placed) => return Some(Ok(placed)),
            Err(deviation) => strayed = strayed.max(deviation),
        }
    }
    Some(Err(RailLeftOut {
        at: first,
        reason: format!(
            "curve too tight for the bridge models: a chain of them strays up to {strayed:.1} m from the line \
             (tolerance {:.1} m), so no bridge is built and no track is laid over the gap",
            rules.lateral_tolerance_m
        ),
        bridge: true,
    }))
}

/// One try of [`place_rail_bridge`], with the long model or without; `Err` is how far the chain strays from the line.
fn lay_bridge_chain(
    models: &RailBridgeModels<'_>,
    short_only: bool,
    path: &[(f64, f64)],
    start: Pose,
    wanted: f64,
    rules: &FitRules,
    set: Family,
) -> Result<RailPlaced, f64> {
    let last = path.last().copied().unwrap_or_default();
    let (ends, n_long, n_short) = bridge_counts(
        wanted,
        models.end.length_m,
        // a model that is never used is infinitely long
        if short_only {
            f64::INFINITY
        } else {
            models.long.length_m
        },
        models.short.length_m,
        rules.end_closure_m,
    );
    // the order along the bridge: an end, the long ones, the short ones, an end (a lone end is the first)
    let mut order: Vec<(&crate::catalog::RailPiece, bool)> = Vec::new();
    if ends >= 1 {
        order.push((models.end, false));
    }
    order.extend((0..n_long).map(|_| (models.long, false)));
    order.extend((0..n_short).map(|_| (models.short, false)));
    if ends >= 2 {
        // the second end lies the other way round: its ramp is outward again
        order.push((models.end, true));
    }
    let mut pieces = Vec::with_capacity(order.len());
    let mut at = start;
    let mut chain_m = 0.0;
    let mut deviation: f64 = 0.0;
    for (n, (piece, reversed)) in order.into_iter().enumerate() {
        let (Some(p0), Some(p1)) = (piece.ports.first(), piece.ports.get(1)) else {
            return Err(f64::INFINITY);
        };
        // the heading of the piece: the first keeps the one it is given, the others aim at the line one piece on
        let h = if n == 0 {
            at.heading
        } else {
            let s = crate::rail::along_line(path, (at.x, at.y));
            let target = crate::rail::point_along(path, s + piece.length_m);
            if (target.0 - at.x).hypot(target.1 - at.y) > 1e-6 {
                (target.0 - at.x).atan2(target.1 - at.y)
            } else {
                at.heading
            }
        };
        let (enter, leave) = if reversed { (p1, p0) } else { (p0, p1) };
        let theta = if reversed { h + PI } else { h };
        let (ox, oy) = rotate(enter.x, enter.y, theta);
        let (dx, dy) = rotate(leave.x - enter.x, leave.y - enter.y, theta);
        let end = Pose {
            x: at.x + dx,
            y: at.y + dy,
            heading: wrap(h),
        };
        pieces.push(FitPiece {
            model: piece.model.clone(),
            origin: Pose {
                x: at.x - ox,
                y: at.y - oy,
                heading: wrap(theta),
            },
            start: Pose {
                heading: wrap(h),
                ..at
            },
            end,
        });
        chain_m += dx.hypot(dy);
        deviation = deviation.max(distance_to_line(path, (end.x, end.y)));
        at = end;
    }
    // a line that turns away from the chain (a corner, a curve tighter than chords follow)
    if deviation > rules.lateral_tolerance_m {
        return Err(deviation);
    }
    Ok(RailPlaced {
        set,
        pieces,
        gap_m: (at.x - last.0).hypot(at.y - last.1),
        max_deviation_m: deviation,
        // a chain that covers the line is closed, whatever it reaches past its end
        closed: chain_m >= wanted - rules.end_closure_m,
        end: at,
        bridge: Some(RailBridgeChoice {
            ends,
            long: n_long,
            short: n_short,
            chain_m,
            wanted_m: wanted,
        }),
    })
}

/// The distance of `p` from the line `path` extended straight beyond its two ends, in metres: a chain that is longer than
/// its line is off it by what it is across, not by how far it overshoots.
fn distance_to_line(path: &[(f64, f64)], p: (f64, f64)) -> f64 {
    let count = path.len().saturating_sub(1);
    path.windows(2)
        .enumerate()
        .filter_map(|(i, w)| {
            let [a, b] = w else { return None };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            if length2 <= 0.0 {
                return None;
            }
            let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length2;
            let t = if (i == 0 && t < 0.0) || (i + 1 == count && t > 1.0) {
                t
            } else {
                t.clamp(0.0, 1.0)
            };
            Some((a.0 + t * dx - p.0).hypot(a.1 + t * dy - p.1))
        })
        .fold(f64::INFINITY, f64::min)
}

/// A rail stretch that no set fits within the tolerance: it is left out (the `rail_gap` finding).
#[derive(Debug, Clone, PartialEq)]
pub struct RailLeftOut {
    /// Where the stretch starts.
    pub at: (f64, f64),
    /// What was tried and how far it was off, for people: "the narrow set: ... m off the line; the standard set: ...".
    pub reason: String,
    /// Whether the stretch is a bridge whose chain of bridge models cannot follow its line (`rail_bridge_not_built`, not
    /// `rail_gap`).
    pub bridge: bool,
}

/// The sets a rail stretch is fitted with, in order: its own first; a narrow-gauge line then tries the standard set;
/// a standard-gauge line that is a spur or industrial (`small_ok`) tries the small set when its own fails.
fn rail_sets(set: Family, small_ok: bool) -> Vec<Family> {
    match (set, small_ok) {
        (Family::RailSmall, _) => vec![Family::RailSmall, Family::Rail],
        (_, true) => vec![set, Family::RailSmall],
        _ => vec![set],
    }
}

/// Fits the track pieces of a rail stretch along `path` from its start to its end, with the straights and curves of
/// the catalog (see [`FitRules`]): each set that may be used is tried in turn and the first whose fit stays within
/// its lateral tolerance, both in distance from the line and at the end, is taken.
///
/// A narrow-gauge stretch (`set` [`Family::RailSmall`]) uses the small set and, if that cannot follow the line, the
/// standard one. `small_ok` lets a standard-gauge `service=spur` or `usage=industrial` stretch use the small set
/// when the standard one cannot follow the line. A stretch that no set fits is left out with the reason, never
/// an error.
///
/// # Errors
/// [`RailLeftOut`] when no set fits, when the line has no two different points or when the catalog has no usable
/// pieces for any set.
pub fn place_rail_stretch(
    catalog: &PieceCatalog,
    set: Family,
    small_ok: bool,
    path: &[(f64, f64)],
) -> Result<RailPlaced, RailLeftOut> {
    place_rail_from(catalog, set, small_ok, path, None)
}

/// [`place_rail_stretch`] starting at the pose `from` (the end of the stretch before it in a line) instead of at the
/// first point of `path` with the heading of its first segment.
///
/// # Errors
/// As [`place_rail_stretch`].
pub fn place_rail_from(
    catalog: &PieceCatalog,
    set: Family,
    small_ok: bool,
    path: &[(f64, f64)],
    from: Option<Pose>,
) -> Result<RailPlaced, RailLeftOut> {
    place_rail_slack(catalog, set, small_ok, path, from, 0.0)
}

/// [`place_rail_from`] where the sum of the straights of a run may be up to `slack_m` off its length when that takes fewer
/// pieces ([`FitRules::slack_m`]): for a stretch in the middle of a line, which the stretch after it makes up for.
///
/// # Errors
/// As [`place_rail_stretch`].
pub fn place_rail_slack(
    catalog: &PieceCatalog,
    set: Family,
    small_ok: bool,
    path: &[(f64, f64)],
    from: Option<Pose>,
    slack_m: f64,
) -> Result<RailPlaced, RailLeftOut> {
    place_rail_tolerant(catalog, set, small_ok, path, from, (slack_m, None))
}

/// A stretch fitted along a lead-in (see `place_leg`) instead of along its own line: what the track is judged against.
#[derive(Debug, Clone, Copy)]
pub struct LeadIn<'a> {
    /// The line of OpenStreetMap the stretch follows: the track is measured against it, never against the lead-in curve.
    pub line: &'a [(f64, f64)],
    /// How far the track may stray from `line` over the first `lead_m` metres of the fitted path, in metres.
    pub tolerance_m: f64,
    /// The length of the lead-in curve, in metres. Beyond it, and at the end of the stretch, the track keeps the lateral
    /// tolerance of the rules of the set to `line` (R31).
    pub lead_m: f64,
    /// Whether the allowance falls off along the lead: `tolerance_m` at its start, falling linearly to the tolerance of the rules
    /// at its end (the offset of a pose that lies off its line, R34); otherwise it holds over the whole lead (R31).
    pub decays: bool,
}

/// [`place_rail_slack`] with `(slack_m, led)`: for a stretch that is fitted along a lead-in curve `path` from a pose, `led` says
/// which line the track is judged against and how far it may stray from it over the lead-in (see [`LeadIn`] and
/// [`CONTINUATION_TOLERANCE_M`]). `None` is the plain tolerance of the rules, against `path`, everywhere.
///
/// # Errors
/// As [`place_rail_stretch`].
pub fn place_rail_tolerant(
    catalog: &PieceCatalog,
    set: Family,
    small_ok: bool,
    path: &[(f64, f64)],
    from: Option<Pose>,
    (slack_m, led): (f64, Option<LeadIn<'_>>),
) -> Result<RailPlaced, RailLeftOut> {
    let origin = path.first().copied().unwrap_or((0.0, 0.0));
    let left_out = |reason: String| RailLeftOut {
        at: origin,
        reason,
        bridge: false,
    };
    let (Some(&first), Some(&last)) = (path.first(), path.last()) else {
        return Err(left_out("the line has no points".to_string()));
    };
    // the heading of the first segment that has a length
    let Some(heading) = path.windows(2).find_map(|w| match w {
        [a, b] if (b.0 - a.0).hypot(b.1 - a.1) > 1e-6 => Some((b.0 - a.0).atan2(b.1 - a.1)),
        _ => None,
    }) else {
        return Err(left_out("the line has no two different points".to_string()));
    };
    // the pose the fit starts from: the end of the track before it, or the first point with the heading of the first segment
    // and, where that does not fit (the first metres of an OpenStreetMap line often wander), the headings of the line over
    // its first 8 and 20 metres
    let starts: Vec<Pose> = if let Some(pose) = from {
        vec![pose]
    } else {
        let mut headings = vec![heading];
        for probe in START_PROBES_M {
            if let Some(h) = heading_over(path, probe)
                && headings
                    .iter()
                    .all(|&k| angle_between(h, k) > START_HEADING_MIN_DEG.to_radians())
            {
                headings.push(h);
            }
        }
        headings
            .into_iter()
            .map(|heading| Pose {
                x: first.0,
                y: first.1,
                heading,
            })
            .collect()
    };
    let mut tried: Vec<String> = Vec::new();
    for family in rail_sets(set, small_ok) {
        let mut rules = FitRules::for_family(catalog, family);
        rules.slack_m = slack_m;
        let pieces = rail_pieces(catalog, family);
        let name = if family == Family::RailSmall {
            "small set"
        } else {
            "standard set"
        };
        if rules.straights.is_empty() {
            tried.push(format!("the {name} has no usable straight"));
            continue;
        }
        let mut first_miss: Option<String> = None;
        for &start in &starts {
            match catalog
                .fits()
                .fit(path, start, EndGoal::Point(last), &pieces, &rules)
            {
                Ok(mut fit) => {
                    let tolerance = rules.lateral_tolerance_m;
                    let fits = if let Some(led) = led {
                        let (deviation, within) = led_judge(path, &fit.pieces, &led, tolerance);
                        fit.max_deviation_m = deviation;
                        within && fit.gap_m <= tolerance
                    } else {
                        fit.gap_m <= tolerance && fit.max_deviation_m <= tolerance
                    };
                    if fits {
                        return Ok(RailPlaced {
                            set: family,
                            gap_m: fit.gap_m,
                            max_deviation_m: fit.max_deviation_m,
                            closed: fit.gap_m <= rules.end_closure_m,
                            end: fit.pieces.last().map_or(start, |p| p.end),
                            pieces: fit.pieces,
                            bridge: None,
                        });
                    }
                    first_miss.get_or_insert_with(|| {
                        format!(
                            "the {name} ends {:.1} m from the line's end and strays up to {:.1} m (tolerance {:.1} m)",
                            fit.gap_m, fit.max_deviation_m, tolerance
                        )
                    });
                }
                Err(error) => {
                    first_miss.get_or_insert_with(|| format!("the {name}: {error}"));
                }
            }
        }
        tried.extend(first_miss);
    }
    Err(left_out(tried.join("; ")))
}

/// How far the track of `pieces`, laid along the lead-in curve `path`, strays from the line of OpenStreetMap `led.line`, and
/// whether that is within what [`LeadIn`] allows: `led.tolerance_m` over the length of the lead-in, `tolerance_m` beyond it.
fn led_judge(
    path: &[(f64, f64)],
    pieces: &[crate::roadfit::FitPiece],
    led: &LeadIn<'_>,
    tolerance_m: f64,
) -> (f64, bool) {
    let mut worst = 0.0_f64;
    let mut within = true;
    for piece in pieces {
        for p in [
            (piece.start.x, piece.start.y),
            piece_middle(&piece.start, &piece.end),
            (piece.end.x, piece.end.y),
        ] {
            let d = distance_to_path(led.line, p);
            let along = crate::rail::along_line(path, p);
            let allowed = if along <= led.lead_m {
                let wide = led.tolerance_m.max(tolerance_m);
                if led.decays && led.lead_m > 0.0 {
                    tolerance_m + (wide - tolerance_m) * (1.0 - along / led.lead_m)
                } else {
                    wide
                }
            } else {
                tolerance_m
            };
            worst = worst.max(d);
            within &= d <= allowed;
        }
    }
    (worst, within)
}

/// The middle of a piece along its own track: of an arc the point halfway round it, which lies off the chord's middle by the
/// sagitta (L²/8R, 0.3 to 0.7 m on a 25 m rail arc); of a straight the middle of its chord.
pub(crate) fn piece_middle(start: &Pose, end: &Pose) -> (f64, f64) {
    let (sx, sy) = (start.x, start.y);
    let (dx, dy) = (end.x - sx, end.y - sy);
    let chord = dx.hypot(dy);
    let turn = wrap(end.heading - start.heading);
    let quarter = turn / 4.0;
    if chord < 1e-9 || turn.abs() < 1e-9 || quarter.cos() <= 0.0 {
        return (f64::midpoint(sx, end.x), f64::midpoint(sy, end.y));
    }
    // the chord to the middle of an arc that turns by `turn` is turned back by a quarter of it from the whole chord, and is
    // 2R sin(turn/4) = chord / (2 cos(turn/4)) long
    let heading = dx.atan2(dy) - quarter;
    let half = chord / (2.0 * quarter.cos());
    (sx + half * heading.sin(), sy + half * heading.cos())
}

/// The distance of `p` from the polyline `path`, in metres.
fn distance_to_path(path: &[(f64, f64)], p: (f64, f64)) -> f64 {
    path.windows(2)
        .filter_map(|w| {
            let [a, b] = w else { return None };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 {
                (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Some((a.0 + t * dx - p.0).hypot(a.1 + t * dy - p.1))
        })
        .fold(f64::INFINITY, f64::min)
}

/// How far along the line the heading of a stretch that has no pose to start from is looked at when the heading of its
/// first segment does not fit, in metres.
const START_PROBES_M: [f64; 2] = [8.0, 20.0];

/// A start heading is only tried when it differs from the ones tried before by this many degrees.
const START_HEADING_MIN_DEG: f64 = 0.5;

fn angle_between(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(std::f64::consts::TAU);
    d.min(std::f64::consts::TAU - d)
}

/// The heading of the chord from the first point of `path` to the first point of it at least `distance` metres along the
/// path (its last point where it is shorter).
fn heading_over(path: &[(f64, f64)], distance: f64) -> Option<f64> {
    let first = *path.first()?;
    let mut run = 0.0;
    let mut far = first;
    for pair in path.windows(2) {
        let [a, b] = pair else { continue };
        run += (b.0 - a.0).hypot(b.1 - a.1);
        far = *b;
        if run >= distance {
            break;
        }
    }
    let (dx, dy) = (far.0 - first.0, far.1 - first.1);
    (dx.hypot(dy) > 1e-6).then(|| dx.atan2(dy))
}

/// One stretch of a rail line as placed by [`place_rail_lines`].
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent facts of one stretch: its direction, whether it ends its line and how it starts"
)]
pub struct RailLine {
    /// The stretch's id.
    pub stretch: String,
    /// The pieces, or why the stretch is left out. The pieces run in the direction of the line, which is the reverse of
    /// the stretch's points where [`RailLine::reversed`].
    pub outcome: Result<RailPlaced, RailLeftOut>,
    /// Whether the line runs from the stretch's end to its start.
    pub reversed: bool,
    /// Whether the stretch is the last of its line (before a switch, a skipped stretch, a stretch that is left out or the
    /// end of the data): only there is a miss of the end a miss of the line; in the middle the next stretch starts where
    /// this one ends.
    pub ends_line: bool,
    /// For a stretch that could not be fitted from the end of the one before it but was when started again on its own line,
    /// from the foot of that end (never from a point of the line behind it, under a bridge or inside a turnout): the place
    /// where it starts and the gap there, in metres (the join is broken).
    pub broken_join: Option<((f64, f64), f64)>,
    /// Whether the stretch starts at the branch end of a turnout (not at the end of the track before it in the data), so
    /// that the stretch before it in a list of lines is not the one it continues.
    pub branch: bool,
    /// Whether the stretch starts at a port of a turnout (the through port or the branch end), not at the end of the
    /// track before it: a stretch that cannot continue from there starts again at the port's foot on its line, after the
    /// turnout (the finding says so).
    pub after_turnout: bool,
    /// How the stretch is tied to the turnouts of switches where it is the diverging stretch and its far end is not at the
    /// port it starts from (see [`BranchTie`]).
    pub ties: Vec<BranchTie>,
    /// Where the stretch ends at a switch that got no turnout although the stretch is placed and goes on through the
    /// switch, and why (see [`PlainSwitch`]).
    pub plain_switch: Option<PlainSwitch>,
    /// The turnouts whose branch end this stretch starts at or ends at: the height solve holds the stretch at the height
    /// of the turnout there (see [`TurnoutTie`]).
    pub turnout_ties: Vec<TurnoutTie>,
    /// Whether the stretch ends at a cut of the data at the edge of the map (its end node is a synthetic one, negative): the
    /// track runs off the map there, so a miss of the end is no finding (R30).
    pub map_edge_end: bool,
}

/// A stretch that meets the branch end of a turnout: it starts there (the line after the switch) or ends there (the line that
/// arrives at it).
#[derive(Debug, Clone, PartialEq)]
pub struct TurnoutTie {
    /// The id of the stretch that carries the turnout (its last piece).
    pub stretch: String,
    /// The branch end, in map metres.
    pub at: (f64, f64),
}

/// A switch that stays plain track: three stretches that meet with no turnout between them.
#[derive(Debug, Clone, PartialEq)]
pub struct PlainSwitch {
    /// The switch node.
    pub node: i64,
    /// Where the switch is.
    pub at: (f64, f64),
    /// Why no turnout was laid, for people.
    pub reason: String,
}

/// The end of a diverging stretch at a turnout it arrives at (not the one it starts from).
#[derive(Debug, Clone, PartialEq)]
pub struct BranchTie {
    /// The switch node.
    pub node: i64,
    /// Where the stretch meets the branch end.
    pub at: (f64, f64),
    /// How far the heading of the stretch's last piece is from the branch end's (the branch end's heading turned round),
    /// in degrees; `None` where the stretch was fitted before the turnout of that switch was placed, so that it is not tied
    /// to it at all.
    pub kink_deg: Option<f64>,
}

/// Places the track of the rail `stretches` as lines: stretches that meet at a node where no other stretch ends (a bridge
/// or tunnel change, a change of an attribute) are one line, fitted one after the other. The first stretch of a line is
/// fitted from its first point; each next one starts at the exact end pose (position and heading) of the last piece
/// before it, so that the join has no gap and no kink.
///
/// A node where three stretches meet is a **switch** (tagged `railway=switch` or not, see the module `railswitch`): the
/// two stretches of the through pair are one line and a turnout piece (`Rail_TrackE_TurnOutL/R`, in the small set
/// `Rail_TrackSmall_TurnOutL/R`) is laid between them, as the last piece of the stretch that arrives first; the stretch
/// after it starts at the turnout's through port, trimmed to begin there. The diverging stretch is a line of its own that
/// starts at the turnout's branch end (or ends there, when it is fitted after it arrives: its goal is the branch end) and
/// is fitted after the line through the switch. A switch with no turnout that fits (a branch angle far from the turnout's,
/// a stretch shorter than the turnout, a bridge, a tunnel or a skipped stretch, four stretches at the node) ends a line
/// and each stretch there starts on its own, as before. A stretch that is left out (`skip`, or one that no set fits)
/// breaks its line: the stretch after it starts from its own first point. A stretch of `skip` (a trackbed, a tunnel) is
/// not placed and not joined to.
///
/// Every stretch ends on its own last point ([`EndGoal::Point`]), so that a line does not drift off its data over
/// many stretches. Lines come in the order of the first stretch's id that is not already in a line, a line that starts
/// at a branch end after the one it branches from; within a line from its start. `small_ok` tells whether a
/// standard-gauge stretch may use the small set where its own fails.
#[must_use]
pub fn place_rail_lines(
    catalog: &PieceCatalog,
    stretches: &[Stretch],
    small_ok: &dyn Fn(&Stretch) -> bool,
    skip: &dyn Fn(&Stretch) -> bool,
) -> Vec<RailLine> {
    place_rail_lines_strict(catalog, stretches, small_ok, skip, &BTreeSet::new())
}

/// The lateral tolerance a stretch that continues the track before it (from its end pose, or from a turnout's port) is
/// fitted with over its lead-in when it cannot be fitted within the one of the rules, in metres; beyond the lead-in (R29) the
/// stretch keeps the tolerance of the rules. A stretch that cannot continue the track at all starts again from its own first
/// point and the broken join is a `rail_gap` and a `rail_kink`.
pub const CONTINUATION_TOLERANCE_M: f64 = 2.0;

/// A pose that lies less than this from its line is on it: the stretch after it keeps the tolerance of the rules.
const NEGLIGIBLE_OFFSET_M: f64 = 0.05;

/// Fits the stretch `s` (a bridge gets a chain of bridge models in place of track, the narrow-gauge set has none: its
/// bridges are track) along `path` from the pose `from` (its own first point where `None`). Where that does not fit
/// because the line leaves the pose off the pose's heading (a turnout's through route is straight, a bridge ends where its
/// models end), the stretch is led in: the track keeps the pose's position and heading and finds its way onto `base`, the
/// whole line of the stretch, over a lead of [`LEAD_IN_M`] (the first that fits is taken).
fn place_leg(
    catalog: &PieceCatalog,
    small_ok: &dyn Fn(&Stretch) -> bool,
    s: &Stretch,
    base: &[(f64, f64)],
    path: &[(f64, f64)],
    from: Option<Pose>,
    slack: f64,
) -> Result<RailPlaced, RailLeftOut> {
    let placed = place_leg_with(catalog, small_ok, s, base, path, from, slack);
    // the slack only saves pieces: where it makes the fit stray, the stretch is fitted again without it
    if placed.is_err() && slack > 0.0 {
        return place_leg_with(catalog, small_ok, s, base, path, from, 0.0);
    }
    placed
}

fn place_leg_with(
    catalog: &PieceCatalog,
    small_ok: &dyn Fn(&Stretch) -> bool,
    s: &Stretch,
    base: &[(f64, f64)],
    path: &[(f64, f64)],
    from: Option<Pose>,
    slack: f64,
) -> Result<RailPlaced, RailLeftOut> {
    let bridge = s.bridge && !s.tunnel;
    let place = |from: Option<Pose>, path: &[(f64, f64)], led: Option<LeadIn<'_>>| match bridge
        .then(|| place_rail_bridge(catalog, s.family, path, from))
        .flatten()
    {
        Some(result) => result,
        None => place_rail_tolerant(catalog, s.family, small_ok(s), path, from, (slack, led)),
    };
    let first = place(from, path, None);
    let (Err(_), Some(pose), false) = (&first, from, bridge) else {
        return first;
    };
    // a pose that lies off the line (a bridge model that is not exactly where its line is, the end of a stretch that used its
    // slack) leaves the stretch after it that much of its tolerance less at the pose: the track may stray from the line by the
    // rules' tolerance and by as much as the pose lies off it there, never over the continuation's 2 m, and that allowance falls
    // linearly to the rules' tolerance by the end of the longest lead (R34), never over the whole stretch. The fit along `path`
    // is the same whatever the lead; only the judgement differs, and the longest lead is the most lenient of the steps of
    // `LEAD_IN_M`, so one judgement against it is the same as trying them in turn
    let offset = distance_to_path(base, (pose.x, pose.y));
    if offset > NEGLIGIBLE_OFFSET_M {
        let rules = FitRules::for_family(catalog, s.family).lateral_tolerance_m;
        let lead = LEAD_IN_M
            .last()
            .copied()
            .unwrap_or_default()
            .min(crate::roadnet::polyline_length(path));
        let allowed = LeadIn {
            line: base,
            tolerance_m: (rules + offset).min(CONTINUATION_TOLERANCE_M),
            lead_m: lead,
            decays: true,
        };
        if let tried @ Ok(_) = place(from, path, Some(allowed)) {
            return tried;
        }
    }
    // the stretch is led in (see above): the first lead that fits is taken, the whole length of the stretch the last; failing
    // that the same with the larger lateral tolerance of a continuation, which holds the pose (no kink, no gap) over a track
    // that stays a little farther from the line over the lead only (the pieces of a rail turn by 5 degrees over 25 m at the
    // least, so a line that leaves the pose at an angle that is not a multiple of that cannot be followed closer than that)
    // R31: the track is judged against the line of OpenStreetMap, over the lead-in only with the larger tolerance; the lead of the
    // whole length keeps the tolerance of the rules everywhere. The refusal quotes the error of that last, whole-length try.
    let mut refusal: Option<RailLeftOut> = None;
    for wide in [false, true] {
        for lead in LEAD_IN_M.into_iter().chain([f64::from(u32::MAX)]) {
            let whole = lead >= f64::from(u32::MAX);
            if wide && whole {
                continue;
            }
            let Some((led, length)) = lead_in_with_length(base, pose, lead) else {
                continue;
            };
            let judged = LeadIn {
                line: base,
                tolerance_m: if wide { CONTINUATION_TOLERANCE_M } else { 0.0 },
                lead_m: length,
                decays: false,
            };
            match place(from, &led, Some(judged)) {
                tried @ Ok(_) => return tried,
                Err(error) => {
                    if whole || refusal.is_none() {
                        refusal = Some(error);
                    }
                }
            }
        }
    }
    refusal.map_or(first, Err)
}

/// The slack ([`FitRules::slack_m`]) of a stretch in a line: [`RAIL_SLACK_M`] where the stretch after it is plain track (also
/// where a switch follows that the line goes on through: the turnout, or the stretch after it, starts from the end the
/// stretch really has, R28), 0 (the end closes to the closure of the rules) where it ends its line, where the next stretch
/// or this one is a bridge or a tunnel, or where its end node is strict: one of the `strict_nodes` (a crossing at a shared
/// node) or a switch that stays plain (its diverging stretch starts at the node).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "four independent facts of one stretch end, read once"
)]
fn slack_for(
    last_of_line: bool,
    this_bridge: bool,
    next_plain: bool,
    end_node_strict: bool,
) -> f64 {
    if last_of_line || this_bridge || end_node_strict || !next_plain {
        0.0
    } else {
        RAIL_SLACK_M
    }
}

/// [`place_rail_lines`] where the stretches that end at one of `strict_nodes` (the nodes of level crossings and of crossings with
/// roads) close exactly to the end closure and get no slack.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the lines: chains, switches, turnouts, trimming and retries read in the order of the fit"
)]
pub fn place_rail_lines_strict(
    catalog: &PieceCatalog,
    stretches: &[Stretch],
    small_ok: &dyn Fn(&Stretch) -> bool,
    skip: &dyn Fn(&Stretch) -> bool,
    strict_nodes: &BTreeSet<i64>,
) -> Vec<RailLine> {
    let _span = tracing::debug_span!("fn.roadplace.place_rail_lines_strict").entered();
    let mut order: Vec<usize> = (0..stretches.len()).collect();
    order.sort_by(|a, b| {
        let key = |i: &usize| stretches.get(*i).map(|s| s.id.as_str());
        key(a).cmp(&key(b))
    });
    // the stretches that end at each node, with whether it is their last point
    let mut at_node: BTreeMap<i64, Vec<(usize, bool)>> = BTreeMap::new();
    for &i in &order {
        if let Some(s) = stretches.get(i) {
            at_node.entry(s.start).or_default().push((i, false));
            at_node.entry(s.end).or_default().push((i, true));
        }
    }
    let skipped: Vec<bool> = stretches.iter().map(skip).collect();
    let switches = find_switches(stretches, &at_node, &skipped);
    // the stretch that continues a line at `node`, with whether it is entered at its last point: the other one at a node
    // of two, the other of the through pair at a switch
    let next = |from: usize, node: i64| -> Option<(usize, bool)> {
        if node == crate::roadnet::NO_NODE || skipped.get(from) != Some(&false) {
            return None;
        }
        let here = at_node.get(&node)?;
        match here.as_slice() {
            [a, b] => {
                let other = if a.0 == from { b } else { a };
                (other.0 != from && skipped.get(other.0) == Some(&false)).then_some(*other)
            }
            [_, _, _] => {
                let switch = switches.get(&node)?;
                let other = if switch.toe.stretch == from {
                    switch.heel
                } else if switch.heel.stretch == from {
                    switch.toe
                } else {
                    return None;
                };
                Some((other.stretch, other.at_end))
            }
            _ => None,
        }
    };
    let mut done = vec![false; stretches.len()];
    let mut chains: Vec<Vec<(usize, bool)>> = Vec::new();
    for &first in &order {
        if done.get(first) != Some(&false) || skipped.get(first) != Some(&false) {
            continue;
        }
        // back to the head of the line (a ring stops where it comes round)
        let mut chain: Vec<(usize, bool)> = vec![(first, false)];
        let mut seen: BTreeSet<usize> = BTreeSet::from([first]);
        while let Some(&(head, reversed)) = chain.first() {
            let Some(s) = stretches.get(head) else { break };
            let node = if reversed { s.end } else { s.start };
            match next(head, node) {
                // entered at its last point: it runs forwards into the node
                Some((i, is_end)) if seen.insert(i) => chain.insert(0, (i, !is_end)),
                _ => break,
            }
        }
        while let Some(&(tail, reversed)) = chain.last() {
            let Some(s) = stretches.get(tail) else { break };
            let node = if reversed { s.start } else { s.end };
            match next(tail, node) {
                Some((i, is_end)) if seen.insert(i) => chain.push((i, is_end)),
                _ => break,
            }
        }
        for &(i, _) in &chain {
            if let Some(d) = done.get_mut(i) {
                *d = true;
            }
        }
        chains.push(chain);
    }
    // the nodes a stretch of a line flows out of and into
    let nodes_of = |&(i, reversed): &(usize, bool)| -> (i64, i64) {
        stretches
            .get(i)
            .map_or((crate::roadnet::NO_NODE, crate::roadnet::NO_NODE), |s| {
                if reversed {
                    (s.end, s.start)
                } else {
                    (s.start, s.end)
                }
            })
    };
    // the switch node where the end of a line is the diverging stretch: the line waits for the turnout there
    let diverging_at = |node: i64, stretch: usize| -> Option<i64> {
        switches
            .get(&node)
            .is_some_and(|sw| sw.diverging.stretch == stretch)
            .then_some(node)
    };
    // the branch end of the turnout of each switch once it is decided: `None` for a switch left plain
    let mut decided: BTreeMap<i64, Option<Pose>> = BTreeMap::new();
    // the stretch that carries the turnout of each switch that got one
    let mut carrier: BTreeMap<i64, String> = BTreeMap::new();
    // the end pose of the track that arrives at each switch that stays plain: the diverging stretch starts there (R28)
    let mut plain_ends: BTreeMap<i64, Pose> = BTreeMap::new();
    let mut pending: std::collections::VecDeque<Vec<(usize, bool)>> = chains.into();
    let mut out = Vec::new();
    while !pending.is_empty() {
        let waits = |chain: &Vec<(usize, bool)>| -> (Option<i64>, Option<i64>) {
            let head = chain.first().and_then(|c| diverging_at(nodes_of(c).0, c.0));
            let tail = chain.last().and_then(|c| diverging_at(nodes_of(c).1, c.0));
            (head, tail)
        };
        // the first line whose turnouts are decided; with none (lines that wait for each other) the first one goes on
        // without them
        let ready = pending.iter().position(|c| {
            let (head, tail) = waits(c);
            [head, tail]
                .into_iter()
                .flatten()
                .all(|n| decided.contains_key(&n))
        });
        let Some(chain) = pending.remove(ready.unwrap_or(0)) else {
            break;
        };
        let (head_div, tail_div) = waits(&chain);
        let mut from: Option<Pose> = None;
        let mut trim = false;
        let mut branch_head = false;
        let mut head_tie: Option<TurnoutTie> = None;
        if let Some(Some(branch)) = head_div.and_then(|n| decided.get(&n)) {
            from = Some(*branch);
            trim = true;
            branch_head = true;
            head_tie = head_div
                .and_then(|n| carrier.get(&n))
                .map(|stretch| TurnoutTie {
                    stretch: stretch.clone(),
                    at: (branch.x, branch.y),
                });
        }
        let tail_goal = tail_div
            .and_then(|n| decided.get(&n).copied().flatten())
            .map(|b| (b.x, b.y));
        let last = chain.len().saturating_sub(1);
        // the slack of the stretch at position `k` of the chain: where it ends a switch that the line goes on through it
        // has the slack as well (the turnout, or the stretch after it, starts from the end it really has, R28), only where
        // the chain ends does the end close to the closure of the rules
        let slack_in =
            |chain: &Vec<(usize, bool)>, k: usize, decided: &BTreeMap<i64, Option<Pose>>| -> f64 {
                let last = chain.len().saturating_sub(1);
                let (Some(&(ki, krev)), true) = (chain.get(k), k <= last) else {
                    return 0.0;
                };
                let Some(ks) = stretches.get(ki) else {
                    return 0.0;
                };
                let end_node = nodes_of(&(ki, krev)).1;
                slack_for(
                    k == last,
                    ks.bridge,
                    chain
                        .get(k + 1)
                        .and_then(|&(next_i, _)| stretches.get(next_i))
                        .is_some_and(|x| !x.bridge && !x.tunnel),
                    strict_nodes.contains(&end_node)
                        || matches!(decided.get(&end_node), Some(None)),
                )
            };
        let first_out = out.len();
        for (n, &(i, reversed)) in chain.iter().enumerate() {
            let Some(s) = stretches.get(i) else { continue };
            let _stretch =
                tracing::debug_span!("fn.roadplace.rail_stretch", stretch = %s.id).entered();
            let mut base = s.points.clone();
            if reversed {
                base.reverse();
            }
            // the last stretch of a diverging line ends at the branch end of the turnout it arrives at
            if n == last
                && let Some(goal) = tail_goal
            {
                base = end_at(&base, goal);
            }
            let after_turnout = trim && from.is_some();
            let mut ties: Vec<BranchTie> = Vec::new();
            let mut turnout_ties: Vec<TurnoutTie> = Vec::new();
            if n == 0 {
                turnout_ties.extend(head_tie.clone());
            }
            // a line that goes on before the turnout of its switch is decided is not tied to it
            if n == 0
                && let Some(node) = head_div.filter(|node| !decided.contains_key(node))
                && let Some(first) = base.first()
            {
                ties.push(BranchTie {
                    node,
                    at: *first,
                    kink_deg: None,
                });
            }
            // the diverging stretch of a plain switch starts where the through track ends (position), with the heading of its own
            // line: no step at the switch, however much of the slack the through stretch used
            if n == 0
                && from.is_none()
                && let Some(end) = head_div.and_then(|node| plain_ends.get(&node))
                && let Some(heading) = base.windows(2).find_map(|w| match w {
                    [a, b] if (b.0 - a.0).hypot(b.1 - a.1) > 1e-6 => {
                        Some((b.0 - a.0).atan2(b.1 - a.1))
                    }
                    _ => None,
                })
            {
                from = Some(Pose {
                    x: end.x,
                    y: end.y,
                    heading,
                });
            }
            // a stretch that follows a turnout begins at its port
            // and one that continues a pose that lies some way along its line (a bridge model longer than its line) measures
            // its length from the pose's foot on the line: the offset along the line is no deviation, only the offset across it
            // counts against the tolerance (R33a)
            let path = match from {
                Some(f) if trim => start_at(&base, (f.x, f.y)),
                Some(f) => {
                    let along = crate::rail::along_line(&base, (f.x, f.y));
                    let foot = crate::rail::point_along(&base, along);
                    let trimmed = start_at(&base, foot);
                    if along > 1.0 && trimmed.len() >= 2 {
                        trimmed
                    } else {
                        base.clone()
                    }
                }
                None => base.clone(),
            };
            // a stretch in the middle of a line may end a little off its node when the stretch after it is plain track: that
            // one starts where this one ends, and it takes fewer pieces (see `slack_for` for where it may not)
            let slack = slack_in(&chain, n, &decided);
            let mut outcome = place_leg(catalog, small_ok, s, &base, &path, from, slack);
            let mut broken_join = None;
            // a stretch that does not fit from the end of the one before it gets one more try, free of that pose, from where
            // the track before it ends: from the foot of that end on its line with the line's heading there (a turnout's port,
            // the end of a bridge's models that overshoot their line), never from a point of the line behind it, under a
            // bridge's deck or inside a turnout. If that fits, the join is broken and reported
            if let (Err(_), Some(prev)) = (&outcome, from) {
                let restart = if trim {
                    path.clone()
                } else {
                    let along = crate::rail::along_line(&base, (prev.x, prev.y));
                    let trimmed = start_at(&base, crate::rail::point_along(&base, along));
                    if along > NEGLIGIBLE_OFFSET_M && trimmed.len() >= 2 {
                        trimmed
                    } else {
                        base.clone()
                    }
                };
                let retry = place_leg(catalog, small_ok, s, &base, &restart, None, slack);
                if let (Ok(_), Some(first)) = (&retry, restart.first()) {
                    let gap = (first.0 - prev.x).hypot(first.1 - prev.y);
                    broken_join = Some(((first.0, first.1), gap));
                    outcome = retry;
                }
            }
            if n == last
                && let Some(node) = tail_div
            {
                match decided.get(&node) {
                    Some(Some(branch)) => {
                        turnout_ties.extend(carrier.get(&node).map(|stretch| TurnoutTie {
                            stretch: stretch.clone(),
                            at: (branch.x, branch.y),
                        }));
                        if let Ok(placed) = &outcome {
                            let turn = wrap(placed.end.heading - (branch.heading + PI));
                            ties.push(BranchTie {
                                node,
                                at: (branch.x, branch.y),
                                kink_deg: Some(turn.to_degrees().abs()),
                            });
                        }
                    }
                    Some(None) => {}
                    None => {
                        if let Some(end) = base.last() {
                            ties.push(BranchTie {
                                node,
                                at: *end,
                                kink_deg: None,
                            });
                        }
                    }
                }
            }
            // a stretch that is left out breaks the line
            let mut next_from = outcome.as_ref().ok().map(|p| p.end);
            let mut next_trim = false;
            let mut cut = false;
            let mut plain_switch = None;
            // the switch this stretch flows into: a turnout after it, or the end of the line
            let into = nodes_of(&(i, reversed)).1;
            if n < last
                && let Some(switch) = switches.get(&into)
                && !decided.contains_key(&into)
            {
                // the stretches that lose track to the turnout: the other one of the pair and the diverging one
                let other = if switch.toe.stretch == i {
                    switch.heel.stretch
                } else {
                    switch.toe.stretch
                };
                let holders = [
                    railswitch::length_of(stretches, other),
                    railswitch::length_of(stretches, switch.diverging.stretch),
                ];
                // a turnout that its legs cannot follow is no turnout: the line after it must be fitted from the through
                // port, and the diverging line from the branch end, or the switch stays plain track
                let legs_follow = |turnout: &Turnout| -> Result<(), String> {
                    let exit = (turnout.exit.x, turnout.exit.y);
                    let next_leg = chain.get(n + 1).and_then(|&(ni, nrev)| {
                        let st = stretches.get(ni)?;
                        let mut b = st.points.clone();
                        if nrev {
                            b.reverse();
                        }
                        // the last stretch of a diverging line ends at the branch end of the turnout it arrives at
                        if n + 1 == last
                            && let Some(goal) = tail_goal
                        {
                            b = end_at(&b, goal);
                        }
                        Some((st, b, slack_in(&chain, n + 1, &decided)))
                    });
                    if let Some((st, b, slack_next)) = next_leg {
                        let path = start_at(&b, exit);
                        if let Err(why) = place_leg(
                            catalog,
                            small_ok,
                            st,
                            &b,
                            &path,
                            Some(turnout.exit),
                            slack_next,
                        ) {
                            return Err(format!(
                                "the line after the switch (stretch {}) cannot be fitted from the turnout's through port, even led in over its whole length: {}",
                                st.id, why.reason
                            ));
                        }
                    }
                    // the diverging line, where it starts at this node
                    let div = switch.diverging.stretch;
                    let leaving = pending.iter().find(|c| {
                        c.first().is_some_and(|f| f.0 == div)
                            && c.first().map(nodes_of).map(|x| x.0) == Some(into)
                    });
                    if let Some(&(di, drev)) = leaving.and_then(|c| c.first())
                        && let Some(st) = stretches.get(di)
                    {
                        let mut b = st.points.clone();
                        if drev {
                            b.reverse();
                        }
                        let path = start_at(&b, (turnout.branch.x, turnout.branch.y));
                        // as the real fit: a diverging line of one stretch ends at the branch end of the turnout it arrives
                        // at, and a stretch in the middle of its line has the slack
                        let leaving_chain = leaving.cloned().unwrap_or_default();
                        let goal = waits(&leaving_chain)
                            .1
                            .filter(|_| leaving_chain.len() == 1)
                            .and_then(|n| decided.get(&n).copied().flatten())
                            .map(|b| (b.x, b.y));
                        if let Some(goal) = goal {
                            b = end_at(&b, goal);
                        }
                        let path = if goal.is_some() {
                            start_at(&b, (turnout.branch.x, turnout.branch.y))
                        } else {
                            path
                        };
                        let slack = slack_in(&leaving_chain, 0, &decided);
                        if let Err(why) = place_leg(
                            catalog,
                            small_ok,
                            st,
                            &b,
                            &path,
                            Some(turnout.branch),
                            slack,
                        ) {
                            return Err(format!(
                                "the diverging line (stretch {}) cannot be fitted from the turnout's branch end, even led in over its whole length: {}",
                                st.id, why.reason
                            ));
                        }
                    }
                    Ok(())
                };
                let made: Option<Result<Turnout, String>> = outcome.as_ref().ok().map(|p| {
                    place_turnout(
                        catalog,
                        p.set,
                        switch,
                        switch.toe.stretch == i,
                        p.end,
                        holders,
                    )
                    .and_then(|t| legs_follow(&t).map(|()| t))
                });
                match made {
                    Some(Ok(turnout)) => {
                        if let Ok(placed) = outcome.as_mut() {
                            // the stretch now ends with the turnout: its end is where the through route leaves it
                            placed.end = turnout.piece.end;
                            placed.pieces.push(turnout.piece);
                        }
                        decided.insert(into, Some(turnout.branch));
                        carrier.insert(into, s.id.clone());
                        next_from = Some(turnout.exit);
                        next_trim = true;
                    }
                    other => {
                        // no turnout fits: the through pair stays one line, joined pose to pose like any other join (a
                        // stretch that cannot follow starts again at its own first point and the broken join is told)
                        if let Some(Err(reason)) = other {
                            plain_switch = Some(PlainSwitch {
                                node: into,
                                at: base.last().copied().unwrap_or((0.0, 0.0)),
                                reason,
                            });
                        }
                        // the diverging stretch of a plain switch starts where the track that arrives really ends
                        if let Ok(placed) = &outcome {
                            plain_ends.insert(into, placed.end);
                        }
                        decided.insert(into, None);
                        cut = next_from.is_none();
                    }
                }
            }
            from = next_from;
            trim = next_trim;
            out.push(RailLine {
                stretch: s.id.clone(),
                outcome,
                reversed,
                ends_line: n == last || cut,
                map_edge_end: into < 0 && into != crate::roadnet::NO_NODE,
                broken_join,
                branch: branch_head && n == 0,
                after_turnout,
                ties,
                plain_switch,
                turnout_ties,
            });
        }
        // a switch whose turnout this line did not decide stays plain
        for &(i, _) in &chain {
            if let Some(s) = stretches.get(i) {
                for node in [s.start, s.end] {
                    // only the node the line passes (as the through pair) is left plain; the diverging end of a line
                    // waits for the turnout that the line through the switch places
                    if switches
                        .get(&node)
                        .is_some_and(|sw| sw.toe.stretch == i || sw.heel.stretch == i)
                    {
                        decided.entry(node).or_insert(None);
                    }
                }
            }
        }
        // a stretch before one that is left out ends its line as well: nothing continues from its end, so its miss is
        // a miss of the line
        for n in first_out..out.len().saturating_sub(1) {
            if out.get(n + 1).is_some_and(|next| next.outcome.is_err())
                && let Some(line) = out.get_mut(n)
            {
                line.ends_line = true;
            }
        }
    }
    // a line fitted before the turnout of its switch existed is a finding only where the turnout was placed at last
    for line in &mut out {
        line.ties
            .retain(|t| t.kink_deg.is_some() || matches!(decided.get(&t.node), Some(Some(_))));
    }
    out
}

/// The track pieces of the placed rail lines as road pieces for the height solve, one chain per run of joined stretches
/// (`lines` as [`place_rail_lines`] gives them): a stretch that ends its line, one that was left out and one that
/// could not continue the track before it (`broken_join`) each end or start a chain, so a chain is one unbroken track.
///
/// A piece is a [`PlacedKind::Piece`] of the set it was fitted with ([`Family::Rail`] or [`Family::RailSmall`]), not
/// drivable, [`crate::rail::RAIL_BED_SINGLE_M`] wide (the bed the terrain is shaped for, not scaled) and on the slot
/// `<stretch>`/`<index in its stretch>`, which is also the id of its object (`rail/<stretch>/<slot>`).
#[must_use]
pub fn rail_chains(lines: &[RailLine]) -> Vec<Vec<PlacedRoad>> {
    let mut chains: Vec<Vec<PlacedRoad>> = Vec::new();
    let mut open = false;
    for line in lines {
        let Ok(placed) = &line.outcome else {
            open = false;
            continue;
        };
        if line.broken_join.is_some() {
            open = false;
        }
        if !open {
            chains.push(Vec::new());
        }
        if let Some(chain) = chains.last_mut() {
            for (slot, piece) in placed.pieces.iter().enumerate() {
                let Ok(index) = u32::try_from(slot) else {
                    break;
                };
                // the models of a rail bridge are decks for the height solve, as the bridges of a road are
                let deck = placed.bridge.is_some();
                chain.push(PlacedRoad {
                    slot: Slot {
                        stretch: line.stretch.clone(),
                        index,
                    },
                    kind: if deck {
                        PlacedKind::Bridge
                    } else {
                        PlacedKind::Piece
                    },
                    family: placed.set,
                    drivable: false,
                    model: piece.model.clone(),
                    origin: piece.origin,
                    start: piece.start,
                    end: piece.end,
                    width: crate::rail::RAIL_BED_SINGLE_M,
                    scale: 1.0,
                    abreast: 1,
                });
            }
        }
        open = !line.ends_line;
    }
    chains.retain(|chain| !chain.is_empty());
    chains
}

/// The solved height and grade of a rail piece (see [`rail_levels`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailLevel {
    /// The height of the profile at the piece's origin, in metres.
    pub height: f64,
    /// The grade of the profile along the piece (rise over run in the direction of travel), what a pitched piece is
    /// tilted by ([`crate::rail::PITCH_PIECES`]).
    pub grade: f64,
}

/// The level of every rail piece of `pieces` (flat, chain after chain, as [`rail_chains`] gives them) on the solved
/// `strips` (whose `slots` index `pieces`): the piece is rigid, so its grade is the chord from the profile at its start (the first
/// joint of its segments) to the profile at its end (the last one), rise over run in the direction of the strip, and its height is
/// the chord's at the piece's origin (the mean of the two ends for an origin in the middle). A joint the solve or a raise added
/// inside the piece does not pitch it (ruling R50). The result has one entry per piece; `None` for a piece no strip holds.
#[must_use]
pub fn rail_levels(
    pieces: &[PlacedRoad],
    strips: &[crate::profile::RoadStrip],
) -> Vec<Option<RailLevel>> {
    // the first and the last joint of the segments of each piece
    type Joint = (f64, f64, f64);
    let mut ends: Vec<Option<(Joint, Joint)>> = vec![None; pieces.len()];
    for strip in strips {
        for (k, pair) in strip.joints.windows(2).enumerate() {
            let (Some(&slot), [a, b]) = (strip.slots.get(k), pair) else {
                continue;
            };
            if let Some(entry) = ends.get_mut(slot) {
                match entry {
                    Some((_, last)) => *last = *b,
                    None => *entry = Some((*a, *b)),
                }
            }
        }
    }
    ends.iter()
        .zip(pieces)
        .map(|(ends, piece)| {
            let (a, b) = (*ends)?;
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let run2 = dx * dx + dy * dy;
            if run2 <= 0.0 {
                return None;
            }
            let t = (((piece.origin.x - a.0) * dx + (piece.origin.y - a.1) * dy) / run2)
                .clamp(0.0, 1.0);
            Some(RailLevel {
                height: a.2 + t * (b.2 - a.2),
                grade: (b.2 - a.2) / run2.sqrt(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_slack_is_only_for_a_stretch_before_plain_track() {
        // a mid-line end whose next stretch is plain track
        assert!((slack_for(false, false, true, false) - RAIL_SLACK_M).abs() < 1e-12);
        // the end of a line, or a switch (a turnout takes it)
        assert!(slack_for(true, false, false, false).abs() < 1e-12);
        assert!(slack_for(true, false, true, false).abs() < 1e-12);
        // before a bridge or a tunnel (the next stretch is not plain track)
        assert!(slack_for(false, false, false, false).abs() < 1e-12);
        // a bridge itself, whatever follows it
        assert!(slack_for(false, true, true, false).abs() < 1e-12);
        assert!(slack_for(false, true, false, false).abs() < 1e-12);
        // at a node of a crossing
        assert!(slack_for(false, false, true, true).abs() < 1e-12);
    }

    #[test]
    fn a_lead_in_judges_an_arc_at_its_own_middle_not_at_its_chords() {
        use crate::roadfit::FitPiece;
        // a 25 m arc turning 5 degrees right: its middle lies L²/8R (0.27 m) off its chord. Against the chord as the line the arc
        // strays by that much; against the arc itself it does not stray at all
        let turn = 5.0_f64.to_radians();
        let r = 25.0 / turn;
        let at = |a: f64| Pose {
            x: r * (1.0 - a.cos()),
            y: r * a.sin(),
            heading: a,
        };
        let piece = FitPiece {
            model: String::new(),
            origin: at(0.0),
            start: at(0.0),
            end: at(turn),
        };
        let sagitta = 25.0 * 25.0 / (8.0 * r);
        let chord = [(0.0, 0.0), (piece.end.x, piece.end.y)];
        let led = LeadIn {
            line: &chord,
            tolerance_m: 0.0,
            lead_m: 0.0,
            decays: false,
        };
        let (worst, within) = led_judge(&chord, std::slice::from_ref(&piece), &led, 0.2);
        assert!((worst - sagitta).abs() < 0.01, "{worst} m, not {sagitta} m");
        assert!(!within);
        let arc: Vec<(f64, f64)> = (0..=50)
            .map(|k| {
                let p = at(turn * f64::from(k) / 50.0);
                (p.x, p.y)
            })
            .collect();
        let on_arc = LeadIn { line: &arc, ..led };
        let (worst, within) = led_judge(&arc, std::slice::from_ref(&piece), &on_arc, 0.2);
        assert!(worst < 0.01 && within, "{worst} m off its own arc");
    }

    #[test]
    fn an_off_line_allowance_decays_to_the_rules_tolerance_by_the_end_of_the_lead() {
        use crate::roadfit::FitPiece;
        // a straight track 1.5 m beside a straight line: allowed at its start (1 m + 0.8 m there), not halfway along a lead of
        // 100 m (1.4 m there), and not beyond it
        let line = [(1.5, 0.0), (1.5, 200.0)];
        let piece = |from: f64, to: f64| FitPiece {
            model: String::new(),
            origin: Pose {
                x: 0.0,
                y: from,
                heading: 0.0,
            },
            start: Pose {
                x: 0.0,
                y: from,
                heading: 0.0,
            },
            end: Pose {
                x: 0.0,
                y: to,
                heading: 0.0,
            },
        };
        let path = [(0.0, 0.0), (0.0, 200.0)];
        let led = LeadIn {
            line: &line,
            tolerance_m: 1.8,
            lead_m: 100.0,
            decays: true,
        };
        assert!(led_judge(&path, &[piece(0.0, 0.0)], &led, 1.0).1);
        assert!(!led_judge(&path, &[piece(50.0, 50.0)], &led, 1.0).1);
        assert!(!led_judge(&path, &[piece(150.0, 150.0)], &led, 1.0).1);
        // the flat allowance of a lead-in (R31) holds over the whole lead
        let flat = LeadIn {
            decays: false,
            ..led
        };
        assert!(led_judge(&path, &[piece(50.0, 50.0)], &flat, 1.0).1);
    }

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
            top_look: RoadLook::Own,
        }
    }

    /// A placer over one road, as far as `end_shows` needs it, and what it reported after `run`.
    fn reported(run: impl FnOnce(&mut Placer<'_>)) -> PlacedNetwork {
        let graph = build_graph(&[Feature {
            id: "osm/way/7/0".to_string(),
            way_id: 7,
            source: Source::Osm,
            kind: FeatureKind::Road {
                service: false,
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
                unclassified: false,
                small_street: false,
                look: crate::catalog::RoadLook::Own,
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
            look: RoadLook::Own,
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
