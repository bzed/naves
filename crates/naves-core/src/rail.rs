// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Railways: the numbers every rail stage shares, and how roads and rails cross.

use crate::catalog::LineKind;
use crate::heightmap::Heightmap;
use crate::junctions::{Junction, JunctionKind};
use crate::objects::{GeneratedObject, ObjectId};
use crate::railgraph::{RailNode, RailPointAt, RailPointKind, nearest_on_segment, rail_points};
use crate::roadnet::{NO_NODE, RoadGraph, polyline_length};

/// The steepest grade of a railway (rise over run): 4 %.
///
/// Real mainlines stay far below it (1 to 2.5 %); 4 % is the most a branch or a mountain line takes. It is the
/// `grade_ceiling` of both rail families (see [`crate::limits::grade_ceiling`]).
pub const RAIL_MAX_GRADE: f64 = 0.04;

/// Whether railways are built: off until the rail stages were checked in the game (spec 5.9).
///
/// Read through `naves_export::generate::Stages::rail`. With it off no rail feature reaches the build and the output
/// is the same as without the railway in the OpenStreetMap data.
pub const RAIL_ENABLED: bool = false;

/// The largest change of grade (rise over run) between two neighbouring rail pieces: 0.5 % (spec 5.2).
pub const RAIL_GRADE_CHANGE: f64 = 0.005;

/// The run over which a change of grade of [`RAIL_GRADE_CHANGE`] is allowed where the track is not made of pieces: the
/// grid height solve measures the grade at samples half a terrain cell apart and allows a change of grade there of
/// [`RAIL_GRADE_CHANGE`] times the run between the samples over this length, 25 m, the longest common straight of the
/// standard track set, so that the vertical curvature is that of a 0.5 % break at every 25 m piece. A design choice.
pub const RAIL_GRADE_CHANGE_RUN_M: f64 = 25.0;

/// A cut or fill higher than this, in metres, is reported as `rail_earthwork_large` (spec 5.2).
pub const RAIL_EARTHWORK_REPORT_M: f64 = 10.0;

/// The width of the bed of a single track, in map metres at game size (not scaled): 6 m (spec 5.2, "Track bed").
pub const RAIL_BED_SINGLE_M: f64 = 6.0;

/// The width of the bed of a double track, in map metres at game size (not scaled): 10.5 m (spec 5.2).
pub const RAIL_BED_DOUBLE_M: f64 = 10.5;

/// The slope of a cut beside a track as vertical over horizontal: 1:1.5, the walls rise one metre per 1.5 m (spec 5.2).
pub const RAIL_CUT_SLOPE: f64 = 1.0 / 1.5;

/// The slope of a fill beside a track as vertical over horizontal: 1:2 (spec 5.2).
pub const RAIL_FILL_SLOPE: f64 = 0.5;

/// A road and a rail cross level when their heights differ by no more than this, in metres: 1.5 m (spec 5.3).
pub const LEVEL_CROSSING_MAX_M: f64 = 1.5;

/// The clearance of a road bridge over a rail, in metres: 5.5 m (spec 5.3). A rail over a road uses
/// [`crate::profile::BRIDGE_CLEARANCE_M`].
pub const RAIL_CLEARANCE_M: f64 = 5.5;

/// How far a rail bridge's structure hangs below the track surface over a road below it, in metres, for the clearance
/// rows of the height solve. The game's rail bridge models are not measured for it (their roadway LOD is a 0.3 m deck,
/// the truss of the 40 m model is deeper): 1.0 m is the deck, the ballast and the rails with a margin. A design value
/// for the first game check (spec 5.6).
pub const RAIL_BRIDGE_THICKNESS_M: f64 = 1.0;

/// The height of the track surface above the origin of the rail bridge model `piece`, in metres: the model's roadway LOD
/// (`docs/formats/rail-water-objects.md`, section 4). The `15` family (a bridge or an end, 14.4 to 14.5 m long) has its deck
/// at 6.25 to 6.55 m (the track on top of it: 6.55), the long truss bridge (`Rail_Bridge_40`, 42 m) at 4.015 m. A bridge
/// object is placed so that this height is at the rail profile. `None` for a piece that is no bridge model.
#[must_use]
pub fn bridge_deck_y(piece: &crate::catalog::RailPiece) -> Option<f64> {
    use crate::catalog::RailPart;
    match piece.part {
        RailPart::Bridge | RailPart::BridgeEnd => {
            Some(if piece.length_m > 30.0 { 4.015 } else { 6.55 })
        }
        _ => None,
    }
}

/// The length of a platform when OpenStreetMap gives none, in map metres at game size and not scaled with the map (a
/// platform is a game object like a bed: spec section 3, ruling R15): 60 m (spec 5.2).
pub const RAIL_PLATFORM_M: f64 = 60.0;

/// The width of the painted path on an abandoned trackbed, in metres (spec 5.2).
pub const TRACKBED_PATH_M: f64 = 3.0;

/// The `gauge` in millimetres below which a line uses the small track set: standard gauge is 1435 mm (spec 5.2).
pub const STANDARD_GAUGE_MM: f64 = 1435.0;

/// Whether the track pieces are pitched to the grade of the rail profile, as rigid models, or left to drape on the
/// terrain like road pieces: `false`, draping (spec 5.2, "Does track drape?").
///
/// Whether track drapes in the game is not known until the first build is looked at in the game (Task 12 sets this).
/// With `false` a piece stands at the profile height at its origin and is not tilted; with `true` it is also tilted by
/// [`pitch_of_grade`] of the profile's grade along the piece (see `naves_core::objects::piece_transform_pitched`).
pub const PITCH_PIECES: bool = false;

/// The pitch angle in radians, nose up when the track climbs, of a piece on a profile with `grade` (rise over run).
#[must_use]
pub fn pitch_of_grade(grade: f64) -> f64 {
    grade.atan()
}

/// How far from the computed crossing of a road and a rail a tagged railway point of the same rail stretch may lie and
/// still be the tag of that crossing, in map metres: for a crossing whose shared OpenStreetMap node is not known
/// because a road stage moved the road off the vertex (see [`crate::roadnet::NO_NODE`]).
pub const TAG_REACH_M: f64 = 5.0;

/// How far apart the height of a road and of a rail at a level crossing may be after the solve, in metres, before the
/// tie counts as broken (`rail_level_crossing_step`) and no crossing block is laid: a block 10 cm off the surface of
/// either line is still read as one level, more is a step in the road.
pub const LEVEL_STEP_TOLERANCE_M: f64 = 0.1;

/// How far from the middle of a crossing the barriers stand clear of the track's centre line, in metres: half the bed
/// of a single track plus a metre ([`RAIL_BED_SINGLE_M`]).
pub const BARRIER_CLEAR_M: f64 = RAIL_BED_SINGLE_M / 2.0 + 1.0;

/// How far along a line on each side of a crossing its ground is read for the height it keeps there, in metres.
pub const GROUND_WINDOW_M: f64 = 20.0;

/// The distance between the samples of the ground along a line, in metres.
const GROUND_STEP_M: f64 = 4.0;

/// The model of the crossing block of a standard-gauge rail for a road up to [`CROSSING_BLOCK_10_M`] wide.
pub const CROSSING_BLOCK_10: &str = "Rail_Crossing_Block_10";
/// The model of the crossing block of a standard-gauge rail for a wider road.
pub const CROSSING_BLOCK_25: &str = "Rail_Crossing_Block_25";
/// The model of the crossing block of a narrow-gauge rail.
pub const CROSSING_BLOCK_SMALL: &str = "Rail_Crossing_Block_Small";
/// The model of the barrier beside a level crossing.
pub const CROSSING_BARRIER: &str = "Rail_Crossing_Barrier";

/// The length of `Rail_Crossing_Block_10` along the track, in metres: the widest road it covers (the model is 9.06 m
/// long, `docs/formats/rail-water-objects.md` section 5).
pub const CROSSING_BLOCK_10_M: f64 = 9.06;

/// How a road and a rail cross (see [`classify_crossings`]). The indices are into the stretches of the graph that was
/// classified (the graph with the rails, see [`crate::roadnet::join_rails`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RailCrossing {
    /// The road and the rail cross at one height: a crossing block lies on the track, and a barrier on each side of it
    /// on a road of class tertiary and above.
    Level {
        /// The road stretch.
        road: usize,
        /// The rail stretch.
        rail: usize,
        /// Where the lines cross, in map metres.
        at: (f64, f64),
        /// Whether barriers stand beside the track: the road is of class tertiary or above.
        barrier: bool,
        /// Whether the crossing lies in the footprint of a placed junction piece of the road: the piece covers it, so no
        /// crossing block is laid, but the two lines are still held at one height.
        junction: bool,
    },
    /// The road passes over the rail on a bridge: it keeps [`RAIL_CLEARANCE_M`] over it.
    RoadOver {
        /// The road stretch (the bridge).
        road: usize,
        /// The rail stretch below it.
        rail: usize,
        /// Where the lines cross, in map metres.
        at: (f64, f64),
        /// Whether the road is a bridge already (OpenStreetMap, or built); `false` where the road has to become one.
        bridge: bool,
    },
    /// The rail passes over the road on a bridge: it keeps [`crate::profile::BRIDGE_CLEARANCE_M`] over it. The rail
    /// bridge itself is built by the rail bridge stage; this records where one is needed.
    RailOver {
        /// The rail stretch (the bridge).
        rail: usize,
        /// The road stretch below it.
        road: usize,
        /// Where the lines cross, in map metres.
        at: (f64, f64),
        /// Whether the rail is a bridge already (OpenStreetMap); `false` where it has to become one.
        bridge: bool,
    },
}

impl RailCrossing {
    /// Where the lines cross, in map metres.
    #[must_use]
    pub fn at(&self) -> (f64, f64) {
        match *self {
            Self::Level { at, .. } | Self::RoadOver { at, .. } | Self::RailOver { at, .. } => at,
        }
    }
}

/// Whether a road of `family` has barriers at a level crossing: tertiary and above, which is the families `Asf1`
/// (motorway to primary), `Asf2` (secondary) and `Asf3` (tertiary) unless the way is `highway=unclassified`
/// (`unclassified`, see [`crate::roadnet::Stretch::unclassified`], also held as `Asf3`); town streets (residential,
/// service), gravel roads and dirt tracks have none (spec 5.2, a design choice).
#[must_use]
pub fn has_barriers(family: crate::catalog::Family, unclassified: bool) -> bool {
    use crate::catalog::Family;
    matches!(family, Family::Asf1 | Family::Asf2 | Family::Asf3) && !unclassified
}

/// The crossing block model for a rail of `family` and a road `road_width_m` wide.
#[must_use]
pub fn crossing_block_model(family: crate::catalog::Family, road_width_m: f64) -> &'static str {
    if family == crate::catalog::Family::RailSmall {
        CROSSING_BLOCK_SMALL
    } else if road_width_m <= CROSSING_BLOCK_10_M {
        CROSSING_BLOCK_10
    } else {
        CROSSING_BLOCK_25
    }
}

/// How every crossing of a road and a rail in `graph` (a graph with the rails, [`crate::roadnet::join_rails`]) is made.
///
/// - A crossing in the footprint of a placed junction piece of the road (`junctions` of kind [`JunctionKind::Piece`], within
///   its patch, with the road's stretch among its `stretches`) with no bridge there stays level and is tied; the piece covers it, so it is marked `junction` and gets no block.
///   Only a bridge makes a crossing grade-separated (a graph node of degree three is no piece).
/// - A crossing the OpenStreetMap data tags (`railway=level_crossing` or `railway=crossing` on a node that road and rail
///   share; where a road stage moved the road off that node, a tagged railway point of the rail stretch within
///   [`TAG_REACH_M`] of the crossing) is [`RailCrossing::Level`], unless one of the two lines is a bridge there: no
///   crossing block lies inside a bridge, and a level-crossing tag on a road bridge is no crossing at all, the bridge
///   passes over.
/// - An untagged crossing is level when the ground the two lines keep there (their mean height on the original
///   ground `base` within [`GROUND_WINDOW_M`] on each side of the crossing; at the crossing itself it is one and the
///   same ground) differs by at most [`LEVEL_CROSSING_MAX_M`]; with a larger difference the line on the higher ground
///   passes over the other.
/// - A line that is a bridge there is the upper one; between two bridges the higher `layer`, and where nothing says it,
///   the higher ground.
///
/// Design note: the height difference is read from the ground. A truer measure would be the heights the two lines get
/// in a first, untied solve; the ground is used because the classification has to come before the solve (it decides the
/// bridges and the ties).
///
/// Crossings with a tunnel are left out. The result is in the order of the crossings of the graph.
#[must_use]
pub fn classify_crossings(
    graph: &RoadGraph,
    base: &Heightmap,
    nodes: &[RailNode],
    junctions: &[Junction],
) -> Vec<RailCrossing> {
    let points = rail_points(graph, nodes);
    let mut out = Vec::new();
    for c in &graph.crossings {
        if c.kinds != (LineKind::Road, LineKind::Rail) {
            continue;
        }
        let [road, rail] = c.stretches[..] else {
            continue;
        };
        let (Some(r), Some(t)) = (graph.stretches.get(road), graph.stretches.get(rail)) else {
            continue;
        };
        if r.tunnel || t.tunnel {
            continue;
        }
        let at = c.point;
        let tagged = (c.node != NO_NODE
            && nodes.iter().any(|n| {
                n.id == c.node
                    && matches!(
                        n.tags
                            .get("railway")
                            .and_then(|v| RailPointKind::from_tag(v)),
                        Some(RailPointKind::LevelCrossing | RailPointKind::Crossing)
                    )
            }))
            || points.iter().any(|p| {
                p.stretch == rail
                    && matches!(
                        p.kind,
                        RailPointKind::LevelCrossing | RailPointKind::Crossing
                    )
                    && (p.point.0 - at.0).hypot(p.point.1 - at.1) <= TAG_REACH_M
            });
        let junction = junctions.iter().any(|j| {
            j.kind == JunctionKind::Piece
                && (j.at.0 - at.0).hypot(j.at.1 - at.1) <= j.patch_m
                // a piece of another road (a parallel street) does not cover this road's crossing; a piece that records no
                // stretches belongs to every road
                && (j.stretches.is_empty() || j.stretches.contains(&r.id))
        });
        let bridged = r.bridge || t.bridge;
        let road_ground = ground_near(base, &r.points, at);
        let rail_ground = ground_near(base, &t.points, at);
        let higher_road = || match (r.bridge, t.bridge) {
            (true, false) => true,
            (false, true) => false,
            (true, true) if r.layer != t.layer => r.layer > t.layer,
            _ => road_ground >= rail_ground,
        };
        let crossing = if (tagged || junction) && !bridged {
            level(graph, road, rail, at, junction)
        } else if bridged || (road_ground - rail_ground).abs() > LEVEL_CROSSING_MAX_M {
            if higher_road() {
                RailCrossing::RoadOver {
                    road,
                    rail,
                    at,
                    bridge: r.bridge,
                }
            } else {
                RailCrossing::RailOver {
                    rail,
                    road,
                    at,
                    bridge: t.bridge,
                }
            }
        } else {
            level(graph, road, rail, at, false)
        };
        out.push(crossing);
    }
    out
}

/// A level crossing of road `road` and rail `rail` at `at`.
fn level(
    graph: &RoadGraph,
    road: usize,
    rail: usize,
    at: (f64, f64),
    junction: bool,
) -> RailCrossing {
    RailCrossing::Level {
        road,
        rail,
        at,
        barrier: graph
            .stretches
            .get(road)
            .is_some_and(|s| has_barriers(s.family, s.unclassified)),
        junction,
    }
}

/// The mean height of `base` along the line `points` within [`GROUND_WINDOW_M`] on each side of the place nearest `at`.
fn ground_near(base: &Heightmap, points: &[(f64, f64)], at: (f64, f64)) -> f64 {
    let centre = along_nearest(points, at);
    let total = polyline_length(points);
    // both sides are as long as the shorter of the two available: a window cut at one end would bias the mean on a slope
    let half = GROUND_WINDOW_M.min(centre).min((total - centre).max(0.0));
    let from = centre - half;
    let to = centre + half;
    let mut sum = 0.0;
    let mut count = 0.0_f64;
    let mut s = from;
    while s <= to + 1e-9 {
        let p = point_along(points, s);
        sum += base.sample_game(p.0, p.1);
        count += 1.0;
        s += GROUND_STEP_M;
    }
    if count > 0.0 {
        sum / count
    } else {
        base.sample_game(at.0, at.1)
    }
}

/// The distance along the line `points` of the place nearest `at`, in metres.
#[must_use]
pub fn along_line(points: &[(f64, f64)], at: (f64, f64)) -> f64 {
    along_nearest(points, at)
}

/// The heading of the line `points` at the place nearest `at`, in radians clockwise from north (the heading of a
/// piece: `atan2(dx, dy)`), 0 for a line of no length.
#[must_use]
pub fn line_heading_at(points: &[(f64, f64)], at: (f64, f64)) -> f64 {
    let mut best: Option<(f64, f64)> = None;
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let (foot, _) = crate::railgraph::nearest_on_segment(*a, *b, at);
        let gap = (foot.0 - at.0).hypot(foot.1 - at.1);
        if (b.0 - a.0).hypot(b.1 - a.1) > 0.0 && best.is_none_or(|(g, _)| gap < g) {
            best = Some((gap, (b.0 - a.0).atan2(b.1 - a.1)));
        }
    }
    best.map_or(0.0, |(_, heading)| heading)
}

/// The distance along `points` of the place nearest `at`.
fn along_nearest(points: &[(f64, f64)], at: (f64, f64)) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    let mut run = 0.0;
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let (foot, t) = crate::railgraph::nearest_on_segment(*a, *b, at);
        let gap = (foot.0 - at.0).hypot(foot.1 - at.1);
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if gap < best.0 {
            best = (gap, run + t * length);
        }
        run += length;
    }
    best.1
}

/// The point at the distance `s` along `points` (the last point beyond the end).
pub(crate) fn point_along(points: &[(f64, f64)], s: f64) -> (f64, f64) {
    let mut run = 0.0;
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if s <= run + length && length > 0.0 {
            let t = ((s - run) / length).clamp(0.0, 1.0);
            return (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
        }
        run += length;
    }
    points.last().copied().unwrap_or_default()
}

/// The model of a signal.
pub const SIGNAL_MODEL: &str = "Rail_Signals";
/// The model of the end of a track (`railway=buffer_stop`).
pub const LINE_BREAK_MODEL: &str = "Rail_LineBreak_Concrete";
/// The model of the end of a platform.
pub const PLATFORM_START_MODEL: &str = "Rail_Platform_Start";
/// The model of the middle of a platform.
pub const PLATFORM_SEGMENT_MODEL: &str = "Rail_Platform_Segment";

/// The slot of the first object of the points of a railway (signals, buffer stops, platforms). The track pieces use the
/// slots below `naves_export::generate::CROSSING_SLOT_BASE` (1 000 000), the crossings the ones from there up to this:
/// three namespaces, so that an id never changes meaning. The objects of the `n`-th point of a stretch (in the order along it, then by node id)
/// use the slots from `POINT_SLOT_BASE + 1024 * n`.
pub const POINT_SLOT_BASE: u32 = 2_000_000;
/// How many slots one railway point may use (a long platform has many segments).
const SLOTS_PER_POINT: u32 = 1024;

/// How far a signal stands from the edge of the bed, measured to the middle of the model, in map metres at game size: the
/// model is 1.0 m wide, so 1.5 m leaves a metre clear of the bed.
pub const SIGNAL_CLEAR_M: f64 = 1.5;
/// The length of a platform's end piece (`Rail_Platform_Start`, 6.16 m).
pub const PLATFORM_START_M: f64 = 6.16;
/// The distance at which platform segments are laid one after the other: the walkable top of `Rail_Platform_Segment` is
/// 5.39 m long inside its 6.57 m box. A design value (the models do not tell how they join), to be checked in the game.
pub const PLATFORM_SEGMENT_PITCH_M: f64 = 5.39;
/// Half the width of a platform model (3.77 m).
pub const PLATFORM_HALF_WIDTH_M: f64 = 1.885;
/// How far the edge of a platform beside a single track stands from the track's centre line, in map metres.
pub const PLATFORM_EDGE_CLEAR_M: f64 = 2.0;
/// How far an OpenStreetMap platform way may be from the stop, station or halt node it belongs to, in map metres.
pub const PLATFORM_REACH_M: f64 = 40.0;
/// The longest platform made, in map metres (a way longer than this, or a mislabelled line, is cut).
pub const PLATFORM_MAX_M: f64 = 400.0;

/// A rail stretch as the objects of its points are placed on it.
#[derive(Debug, Clone, PartialEq)]
pub struct RailLine {
    /// The stretch's id (the feature of its objects).
    pub id: String,
    /// The line in map metres, in the direction of the stretch (the way's direction).
    pub points: Vec<(f64, f64)>,
    /// The width of its bed in metres at game size ([`RAIL_BED_SINGLE_M`] or [`RAIL_BED_DOUBLE_M`]).
    pub bed_m: f64,
}

/// The height of the track at a place: `(stretch id, point)`, `None` where there is none (see [`point_objects`]).
pub type HeightAt<'a> = dyn Fn(&str, (f64, f64)) -> Option<f64> + 'a;

/// An object of a railway point and the height of the track surface where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct PointObject {
    /// The object, id `rail/<stretch>/<slot>` with a slot from [`POINT_SLOT_BASE`].
    pub object: GeneratedObject,
    /// The height of the track's profile at the object, in metres.
    pub height: f64,
}

/// Which side of the line (in the direction of its points) an object stands: right is clockwise from the direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Right,
    Left,
}

impl Side {
    fn sign(self) -> f64 {
        match self {
            Self::Right => 1.0,
            Self::Left => -1.0,
        }
    }
}

/// The unit direction of `points` at distance `s` along it, `(0, 1)` for a line of no length.
fn tangent_at(points: &[(f64, f64)], s: f64, total: f64) -> (f64, f64) {
    let a = point_along(points, (s - 0.5).max(0.0));
    let b = point_along(points, (s + 0.5).min(total));
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if length > 1e-9 {
        (dx / length, dy / length)
    } else {
        (0.0, 1.0)
    }
}

/// The point at the distance `offset` from the line to its right (negative: left) at distance `s` along it.
fn offset_point(points: &[(f64, f64)], s: f64, total: f64, offset: f64) -> (f64, f64) {
    let s = s.clamp(0.0, total);
    let p = point_along(points, s);
    let (dx, dy) = tangent_at(points, s, total);
    (p.0 + dy * offset, p.1 - dx * offset)
}

/// The signed distance of `v` from the line to its right (negative: left) and its place along the line.
fn project(points: &[(f64, f64)], v: (f64, f64)) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64, f64)> = None;
    let mut run = 0.0;
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length > 0.0 {
            let (foot, t) = nearest_on_segment(*a, *b, v);
            let gap = (foot.0 - v.0).hypot(foot.1 - v.1);
            if best.is_none_or(|(g, ..)| gap < g) {
                let side = ((v.0 - foot.0) * (b.1 - a.1) - (v.1 - foot.1) * (b.0 - a.0)) / length;
                best = Some((gap, run + t * length, side));
            }
        }
        run += length;
    }
    best.map(|(_, along, side)| (along, side))
}

/// A platform of an OpenStreetMap way: the span it covers along the line and its side.
struct WayPlatform {
    from: f64,
    to: f64,
    side: Side,
}

fn way_platform(line: &RailLine, way: &[(f64, f64)]) -> Option<WayPlatform> {
    let projected: Vec<(f64, f64)> = way
        .iter()
        .filter_map(|&v| project(&line.points, v))
        .collect();
    if projected.is_empty() {
        return None;
    }
    let mean = projected.iter().map(|p| p.1).sum::<f64>()
        / f64::from(u32::try_from(projected.len()).ok()?);
    let from = projected.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let to = projected
        .iter()
        .map(|p| p.0)
        .fold(f64::NEG_INFINITY, f64::max);
    (mean.abs() <= PLATFORM_REACH_M && from.is_finite() && to.is_finite()).then_some(WayPlatform {
        from,
        to,
        side: if mean < 0.0 { Side::Left } else { Side::Right },
    })
}

/// The distance of `p` from the polyline `way`.
fn distance_to(way: &[(f64, f64)], p: (f64, f64)) -> f64 {
    let mut best = f64::INFINITY;
    for pair in way.windows(2) {
        let [a, b] = pair else { continue };
        let (foot, _) = nearest_on_segment(*a, *b, p);
        best = best.min((foot.0 - p.0).hypot(foot.1 - p.1));
    }
    if way.len() == 1
        && let Some(v) = way.first()
    {
        best = (v.0 - p.0).hypot(v.1 - p.1);
    }
    best
}

/// The signals, buffer stops and platforms of the railway points `points` on `lines`.
///
/// - **Signal** (`railway=signal`): `Rail_Signals` beside the track at the node, on the side of
///   `railway:signal:position` (`left` or `right`, relative to the direction of the way, which is taken as the direction of
///   travel); any other value (`bridge`, `overhead`, nothing) puts it on the right. Its centre stands
///   [`SIGNAL_CLEAR_M`] beyond the edge of the bed, turned along the track.
/// - **Buffer stop** (`railway=buffer_stop`): `Rail_LineBreak_Concrete` at the node, its width across the track. A node
///   that is no end of its track gets one all the same.
/// - **Platform** (`railway=station`, `halt`, `stop`; a stop is a halt): `Rail_Platform_Start`, `Rail_Platform_Segment`s and
///   a second, turned `Start` along the track, [`PLATFORM_START_M`] and [`PLATFORM_SEGMENT_PITCH_M`] long, each laid from the
///   end points of its own stretch of the offset line so that it follows a curve. Where a platform way of `platforms` (map
///   metres) lies within [`PLATFORM_REACH_M`] of the node (each way belongs to its nearest node) the platform covers the way
///   along the track, on the side the way is on. Without one a station gets [`RAIL_PLATFORM_M`] (not scaled) on both sides, a
///   halt or a stop on the right. A platform stands beside the track edge ([`PLATFORM_EDGE_CLEAR_M`]), beside a double
///   track outside its bed. One that overlaps a platform of an earlier node (stations before halts before stops) is left
///   out. The models are taken as symmetric across the track.
///
/// The ids are `rail/<stretch>/<slot>` from [`POINT_SLOT_BASE`], 1024 per point, the points of a stretch counted in the order along it
/// and then by node id: they do not depend on the order of `points`. `height_at(stretch id, point)` gives the height of the
/// track there; an object it knows no height for (a stretch with no solved profile) is left out. The result is in id
/// order. Nothing is random.
#[must_use]
pub fn point_objects(
    lines: &[RailLine],
    points: &[RailPointAt],
    platforms: &[Vec<(f64, f64)>],
    height_at: &HeightAt<'_>,
) -> Vec<PointObject> {
    let mut ordered: Vec<&RailPointAt> = points.iter().collect();
    ordered.sort_by(|a, b| {
        a.stretch
            .cmp(&b.stretch)
            .then(a.along_m.total_cmp(&b.along_m))
            .then(a.node.cmp(&b.node))
    });
    // the slot block of each point
    let mut counted: std::collections::BTreeMap<usize, u32> = std::collections::BTreeMap::new();
    let mut blocks: Vec<(&RailPointAt, u32)> = Vec::new();
    for p in ordered {
        let n = counted.entry(p.stretch).or_insert(0);
        blocks.push((
            p,
            POINT_SLOT_BASE.saturating_add(n.saturating_mul(SLOTS_PER_POINT)),
        ));
        *n += 1;
    }
    let mut out = Vec::new();
    for &(p, base) in &blocks {
        let Some(line) = lines.get(p.stretch) else {
            continue;
        };
        let total = polyline_length(&line.points);
        let (dx, dy) = tangent_at(&line.points, p.along_m, total);
        let heading = dx.atan2(dy);
        let (model, at) = match p.kind {
            RailPointKind::Signal => {
                let side = match p.tags.get("railway:signal:position").map(String::as_str) {
                    Some("left") => Side::Left,
                    _ => Side::Right,
                };
                let offset = side.sign() * (line.bed_m / 2.0 + SIGNAL_CLEAR_M);
                (
                    SIGNAL_MODEL,
                    (p.point.0 + dy * offset, p.point.1 - dx * offset),
                )
            }
            RailPointKind::BufferStop => (LINE_BREAK_MODEL, p.point),
            _ => continue,
        };
        if let Some(height) = height_at(&line.id, p.point) {
            out.push(PointObject {
                object: GeneratedObject {
                    id: object_id(line, base),
                    model: model.to_string(),
                    x: at.0,
                    y: at.1,
                    yaw: heading,
                    scale: 1.0,
                },
                height,
            });
        }
    }
    out.extend(platform_objects(lines, &blocks, platforms, height_at));
    out.sort_by(|a, b| {
        a.object
            .id
            .feature
            .cmp(&b.object.id.feature)
            .then(a.object.id.slot.cmp(&b.object.id.slot))
    });
    out
}

/// The id of the object in slot `slot` of the stretch `line`.
fn object_id(line: &RailLine, slot: u32) -> ObjectId {
    ObjectId {
        feature: line.id.clone(),
        preset: "rail".to_string(),
        slot,
    }
}

/// Whether a railway point has a platform.
fn has_platform(kind: RailPointKind) -> bool {
    matches!(
        kind,
        RailPointKind::Station | RailPointKind::Halt | RailPointKind::Stop
    )
}

/// The platforms of the stations, halts and stops among `blocks` (each point with its first slot); see [`point_objects`].
fn platform_objects(
    lines: &[RailLine],
    blocks: &[(&RailPointAt, u32)],
    platforms: &[Vec<(f64, f64)>],
    height_at: &HeightAt<'_>,
) -> Vec<PointObject> {
    // the platform ways belong to their nearest stop, station or halt
    let owner: Vec<Option<i64>> = platforms
        .iter()
        .map(|way| {
            let mut best: Option<(f64, i64)> = None;
            for (p, _) in blocks.iter().filter(|(p, _)| has_platform(p.kind)) {
                let gap = distance_to(way, p.point);
                if gap <= PLATFORM_REACH_M && best.is_none_or(|b| (gap, p.node) < b) {
                    best = Some((gap, p.node));
                }
            }
            best.map(|b| b.1)
        })
        .collect();
    let mut order: Vec<&(&RailPointAt, u32)> = blocks
        .iter()
        .filter(|(p, _)| has_platform(p.kind))
        .collect();
    // stations before halts before stops
    order.sort_by_key(|(p, _)| match p.kind {
        RailPointKind::Station => 0,
        RailPointKind::Halt => 1,
        _ => 2,
    });
    let mut out = Vec::new();
    let mut taken: Vec<(usize, Side, f64, f64)> = Vec::new();
    for &&(p, base) in &order {
        let Some(line) = lines.get(p.stretch) else {
            continue;
        };
        let total = polyline_length(&line.points);
        // the sides and spans of this point's platforms
        let mut spans: Vec<(Side, f64, f64)> = platforms
            .iter()
            .zip(&owner)
            .filter(|(_, owned)| **owned == Some(p.node))
            .filter_map(|(way, _)| way_platform(line, way))
            .map(|w| (w.side, w.from.max(0.0), w.to.min(total)))
            .collect();
        if spans.is_empty() {
            let from = (p.along_m - RAIL_PLATFORM_M / 2.0).max(0.0);
            let to = (from + RAIL_PLATFORM_M).min(total);
            spans.push((Side::Right, from, to));
            if p.kind == RailPointKind::Station {
                spans.push((Side::Left, from, to));
            }
        }
        let mut k = 0_u32;
        for (side, from, to) in spans {
            let to = to.min(from + PLATFORM_MAX_M);
            let overlaps = taken.iter().any(|&(stretch, s, a, b)| {
                let common = to.min(b) - from.max(a);
                stretch == p.stretch && s == side && common > 0.5 * (to - from).min(b - a)
            });
            if to - from < 2.0 * PLATFORM_START_M || overlaps {
                continue;
            }
            taken.push((p.stretch, side, from, to));
            let offset = side.sign()
                * if line.bed_m > RAIL_BED_SINGLE_M {
                    line.bed_m / 2.0 + PLATFORM_HALF_WIDTH_M
                } else {
                    PLATFORM_EDGE_CLEAR_M + PLATFORM_HALF_WIDTH_M
                };
            for (model, s, length, turned) in platform_pieces(from, to) {
                if k >= SLOTS_PER_POINT {
                    break;
                }
                let (at, yaw) = lay_piece(line, s, length, offset, turned);
                let on = point_along(&line.points, s.clamp(0.0, total));
                let id = object_id(line, base.saturating_add(k));
                k += 1;
                if let Some(height) = height_at(&line.id, on) {
                    out.push(PointObject {
                        object: GeneratedObject {
                            id,
                            model: model.to_string(),
                            x: at.0,
                            y: at.1,
                            yaw,
                            scale: 1.0,
                        },
                        height,
                    });
                }
            }
        }
    }
    out
}

/// The pieces of a platform from `from` to `to` along the line: model, place of the middle, length and whether it is turned
/// round (the far end).
fn platform_pieces(from: f64, to: f64) -> Vec<(&'static str, f64, f64, bool)> {
    let mut pieces = vec![(
        PLATFORM_START_MODEL,
        from + PLATFORM_START_M / 2.0,
        PLATFORM_START_M,
        false,
    )];
    let mut cursor = from + PLATFORM_START_M;
    while cursor + PLATFORM_SEGMENT_PITCH_M / 2.0 <= to - PLATFORM_START_M {
        pieces.push((
            PLATFORM_SEGMENT_MODEL,
            cursor + PLATFORM_SEGMENT_PITCH_M / 2.0,
            PLATFORM_SEGMENT_PITCH_M,
            false,
        ));
        cursor += PLATFORM_SEGMENT_PITCH_M;
    }
    pieces.push((
        PLATFORM_START_MODEL,
        to - PLATFORM_START_M / 2.0,
        PLATFORM_START_M,
        true,
    ));
    pieces
}

/// A piece of `length` centred at `s` along `line` and `offset` to its right: its middle and its yaw, from the end points
/// of its own stretch of the offset line, so that a run of pieces follows a curve.
fn lay_piece(line: &RailLine, s: f64, length: f64, offset: f64, turned: bool) -> ((f64, f64), f64) {
    let total = polyline_length(&line.points);
    let a = offset_point(&line.points, s - length / 2.0, total, offset);
    let b = offset_point(&line.points, s + length / 2.0, total, offset);
    let heading = (b.0 - a.0).atan2(b.1 - a.1);
    (
        (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1)),
        if turned {
            heading + std::f64::consts::PI
        } else {
            heading
        },
    )
}
