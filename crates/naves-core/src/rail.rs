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

/// Whether railways are built: on, the maintainer's decision of 2026-12-13, after the rail stages were checked in the
/// game (spec 5.9).
///
/// Read through `naves_export::generate::Stages::rail`. With it off (`Stages { rail: false, .. }`) no rail feature
/// reaches the build and the output is the same as without the railway in the OpenStreetMap data.
pub const RAIL_ENABLED: bool = true;

/// The largest change of grade (rise over run) between two neighbouring rail pieces: 0.5 % (spec 5.2).
pub const RAIL_GRADE_CHANGE: f64 = 0.005;

/// The run over which a change of grade of [`RAIL_GRADE_CHANGE`] is allowed where the track is not made of pieces: the
/// grid height solve measures the grade at samples half a terrain cell apart and allows a change of grade there of
/// [`RAIL_GRADE_CHANGE`] times the run between the samples over this length, 25 m, the longest common straight of the
/// standard track set, so that the vertical curvature is that of a 0.5 % break at every 25 m piece. A design choice.
pub const RAIL_GRADE_CHANGE_RUN_M: f64 = 25.0;

/// A cut or fill higher than this, in metres, is reported as `rail_earthwork_large` (spec 5.2).
pub const RAIL_EARTHWORK_REPORT_M: f64 = 10.0;

/// The width of the bed of a single track, in map metres at game size (not scaled): 5.0 m. Ruling R38 narrowed it from 6 m
/// (spec 5.2) when the track sank into the ground, and ruling R49 set it to 5.0 m: the visible ballast of the standard set is then
/// 3.6 m wide at the ground (see [`RAIL_SINK_M`]) and the flank of the model reaches the ground line at about 1.8 m from the
/// centre, so the bed holds the ground level over the ballast and 0.7 m of shoulder on each side.
pub const RAIL_BED_SINGLE_M: f64 = 5.0;

/// The width of the bed of a double track, in map metres at game size (not scaled): 9.5 m, the track centres 4.5 m apart and the
/// shoulder of a single bed on each side.
pub const RAIL_BED_DOUBLE_M: f64 = 9.5;

/// How far the models of the standard track set (and every object that stands on the track: platforms, signals, barriers, line
/// breaks) sink into the bed, in metres, below the height of the rail's profile (ruling R38): the terrain of the bed stays at the
/// profile, the models stand that much lower. Measured on `Rail_TrackE_25` (`docs/formats/rail-water-objects.md`, section 8):
/// the flat top of the ballast, the sleepers and the foot of the rails at 0.806 m above the origin, the rail heads at 0.945 m, the
/// ballast flanks falling to -0.353 m at 4.2 m from the centre. At 0.50 m the ground stands at 0.50 m of the model: 0.31 m of
/// ballast shoulder, the sleepers and the rails (0.445 m high) show, the lower three quarters of the flank are buried, and the
/// ballast is 3.6 m wide at the ground instead of 6.4 m. Tuned in the game.
pub const RAIL_SINK_M: f64 = 0.50;

/// The height of the rail heads above the origin of a standard track piece, in metres (the roadway LOD of `Rail_TrackE_*`, measured: `docs/formats/rail-water-objects.md`, section 8).
pub const RAIL_TOP_Y: f64 = 0.945;

/// [`RAIL_SINK_M`] for the small (narrow-gauge) set, in metres. `Rail_TrackSmall_*` has no ballast: its visible model is sleepers
/// and rails from 0.068 to 0.167 m above the origin (the bounding box is wider than the visible part). The sleepers sink to the
/// ground's level and a little below: 0.08 m leaves the rail heads 0.087 m above the ground.
pub const RAIL_SINK_SMALL_M: f64 = 0.08;

/// The height of the top of `Rail_Crossing_Block_10` and `_25` above their origin, in metres (the box is 2.116 m high, centred;
/// `docs/formats/rail-water-objects.md` section 5): the block stands like the track (its origin at the profile less the sink),
/// so its top is this far above the origin: 0.11 m above the rail heads (0.945 m). The road is tied to it ([`crossing_rise_m`]).
pub const CROSSING_BLOCK_TOP_Y: f64 = 1.058;

/// The height of the top of `Rail_Crossing_Block_Small` above its origin, in metres (the visual LOD's top, 0.270 m).
pub const CROSSING_BLOCK_SMALL_TOP_Y: f64 = 0.270;

/// How far above the rail's profile (the bed's height) the surface of a road is held where it crosses a rail level, in metres: the
/// top of the crossing block, which stands like the track `RAIL_SINK_M` (small: `RAIL_SINK_SMALL_M`) below the profile with its
/// origin. 0.558 m for the standard set (its rail heads at 0.445 m, the block 0.11 m above them), 0.19 m for the small one.
#[must_use]
pub fn crossing_rise_m(small: bool) -> f64 {
    if small {
        CROSSING_BLOCK_SMALL_TOP_Y - RAIL_SINK_SMALL_M
    } else {
        CROSSING_BLOCK_TOP_Y - RAIL_SINK_M
    }
}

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

/// How far the rail heads of standard track stand above the rail's profile, in metres: [`RAIL_TOP_Y`] less the sink. A bridge's
/// rail top is placed there too, so that the track meets it without a step.
pub const RAIL_HEAD_ABOVE_PROFILE_M: f64 = RAIL_TOP_Y - RAIL_SINK_M;

/// The height of the rail heads above the origin of a small (narrow-gauge) track piece, in metres (the top of the visible rails of
/// `Rail_TrackSmall_*`, see [`RAIL_SINK_SMALL_M`]).
pub const RAIL_TOP_SMALL_Y: f64 = 0.167;

/// How far the rail heads stand above the rail's profile, in metres: [`RAIL_HEAD_ABOVE_PROFILE_M`] for standard track, the small
/// set's [`RAIL_TOP_SMALL_Y`] less its sink. A road across the track inside a junction piece (no crossing block) is held there.
#[must_use]
pub fn rail_head_above_profile_m(small: bool) -> f64 {
    if small {
        RAIL_TOP_SMALL_Y - RAIL_SINK_SMALL_M
    } else {
        RAIL_HEAD_ABOVE_PROFILE_M
    }
}

/// How far a rail bridge's structure hangs below the rail's profile for the clearance rows, in metres: [`RAIL_BRIDGE_THICKNESS_M`]
/// below the rail top, which stands [`RAIL_HEAD_ABOVE_PROFILE_M`] above the profile.
pub const RAIL_BRIDGE_HANG_M: f64 = RAIL_BRIDGE_THICKNESS_M - RAIL_HEAD_ABOVE_PROFILE_M;

/// The height of the track surface above the origin of the rail bridge model `piece`, in metres: the model's roadway LOD
/// (`docs/formats/rail-water-objects.md`, section 4). The `15` family (a bridge or an end, 14.4 to 14.5 m long) has its deck
/// at 6.25 to 6.55 m (the track on top of it: 6.55), the long truss bridge (`Rail_Bridge_40`, 42 m) at 4.015 m. A bridge
/// object is placed so that this height is at the rail top of the track, [`RAIL_HEAD_ABOVE_PROFILE_M`] above the rail profile. `None` for a piece that is no bridge model.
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

/// How far beyond a road's half width the centre line of a track may come before its rails stand on the road's surface, in
/// metres: half the standard gauge (the narrow gauge is narrower, so this errs towards finding it on the road).
pub const RAIL_ON_ROAD_REACH_M: f64 = STANDARD_GAUGE_MM / 2000.0;

/// Whether the track pieces are pitched to the grade of the rail profile, as rigid models, or left level on the terrain like
/// road pieces: `true`, pitched (ruling R37; the game check of 2026-12-12 showed that track does not drape: level pieces on a
/// grade stand in stairs of grade times piece length, 0.3 to 0.8 m at 4 %, with a dark wedge at every joint).
///
/// A piece is tilted by [`pitch_of_grade`] of the profile's grade along it (see
/// `naves_core::objects::piece_transform_pitched`) about its origin, whose height is the profile's there, so that the rail top
/// at the end of one piece is the rail top at the start of the next (within a centimetre: the tilted model is shorter by
/// `1 - cos` of the pitch than its run). A piece the fit laid turned round tilts with the other sign (the build marks it).
pub const PITCH_PIECES: bool = true;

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
pub const CROSSING_BLOCK_10: &str = "dz\\structures\\rail\\misc\\rail_crossing_block_10.p3d";
/// The model of the crossing block of a standard-gauge rail for a wider road.
pub const CROSSING_BLOCK_25: &str = "dz\\structures\\rail\\misc\\rail_crossing_block_25.p3d";
/// The model of the crossing block of a narrow-gauge rail.
pub const CROSSING_BLOCK_SMALL: &str =
    "dz\\structures_bliss\\rail\\misc\\rail_crossing_block_small.p3d";
/// The model of the barrier beside a level crossing.
pub const CROSSING_BARRIER: &str = "dz\\structures\\rail\\misc\\rail_crossing_barrier.p3d";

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
/// service; [`Family::City`](crate::catalog::Family::City), or `Asf3` and `small_street` when made small, see
/// [`crate::features::small_streets`]), gravel roads and dirt tracks have none (spec 5.2, a design choice).
#[must_use]
pub fn has_barriers(
    family: crate::catalog::Family,
    unclassified: bool,
    small_street: bool,
) -> bool {
    use crate::catalog::Family;
    matches!(family, Family::Asf1 | Family::Asf2 | Family::Asf3) && !unclassified && !small_street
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
    classify_crossings_of(graph, None, base, nodes, junctions)
}

/// [`classify_crossings`] on a graph whose lines were cut for bridges: the ground of an untagged crossing is read along
/// the line of `uncut` that the piece was cut from (the longest start of its id, up to a `/`, that `uncut` has), so that
/// a cut near the crossing does not shorten the window and change its class.
#[must_use]
pub fn classify_crossings_of(
    graph: &RoadGraph,
    uncut: Option<&RoadGraph>,
    base: &Heightmap,
    nodes: &[RailNode],
    junctions: &[Junction],
) -> Vec<RailCrossing> {
    let points = rail_points(graph, nodes);
    // the line itself first, then its id with the last part taken off, step by step: the uncut graph may hold the
    // line in pieces already (`<id>/after`, `<id>/after0`), and each is read on its own
    let whole = |id: &str| {
        let graph = uncut?;
        let mut id = id;
        loop {
            if let Some(found) = graph.stretches.iter().find(|s| s.id == id) {
                return Some(found);
            }
            id = id.rsplit_once('/')?.0;
        }
    };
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
        let road_ground = ground_near(base, &whole(&r.id).unwrap_or(r).points, at);
        let rail_ground = ground_near(base, &whole(&t.id).unwrap_or(t).points, at);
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
            .is_some_and(|s| has_barriers(s.family, s.unclassified, s.small_street)),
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

/// The point at the distance `s` along `points` (the last point beyond the end), the companion of [`along_line`].
#[must_use]
pub fn point_along(points: &[(f64, f64)], s: f64) -> (f64, f64) {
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
pub const SIGNAL_MODEL: &str = "dz\\structures\\rail\\misc\\rail_signals.p3d";
/// The model of the end of a track (`railway=buffer_stop`).
pub const LINE_BREAK_MODEL: &str = "dz\\structures\\rail\\misc\\rail_linebreak_concrete.p3d";
/// The model of the end of a narrow-gauge track.
pub const LINE_BREAK_SMALL_MODEL: &str =
    "dz\\structures_bliss\\rail\\misc\\rail_linebreak_small.p3d";
/// The length of `Rail_LineBreak_Concrete` along the track, in metres (`docs/formats/rail-water-objects.md`, section 5).
pub const LINE_BREAK_M: f64 = 7.19;
/// The length of `Rail_LineBreak_Small` along the track, in metres.
pub const LINE_BREAK_SMALL_M: f64 = 3.01;
/// The model of the end of a platform.
pub const PLATFORM_START_MODEL: &str = "dz\\structures\\rail\\misc\\rail_platform_start.p3d";
/// The model of the middle of a platform.
pub const PLATFORM_SEGMENT_MODEL: &str = "dz\\structures\\rail\\misc\\rail_platform_segment.p3d";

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

/// How far a buffer stop that would stand on a road may be pulled back along its track, in metres (R64); further and it is not
/// made.
pub const BUFFER_STOP_PULL_MAX_M: f64 = 40.0;

/// A buffer stop that [`buffer_stops_off_roads`] pulled back off a road, or left out.
#[derive(Debug, Clone, PartialEq)]
pub struct PulledStop {
    /// The OpenStreetMap node of the stop.
    pub node: i64,
    /// The id of the railway stretch.
    pub stretch: String,
    /// Where the stop's node was.
    pub at: (f64, f64),
    /// How far it was pulled back along the track, in metres; `None` where it could not be pulled back far enough
    /// ([`BUFFER_STOP_PULL_MAX_M`], or the track is shorter): it is not made.
    pub by_m: Option<f64>,
}

/// Pulls each buffer stop of `points` on the lines `lines` whose rails would stand on the surface of one of `roads` (its centre line
/// within the road's half width and [`RAIL_ON_ROAD_REACH_M`] of the road's centre line, anywhere along the stop's length from its
/// node into the track) back along its track until they are off it, in steps of half a metre (R64). A stop that cannot be pulled
/// back within [`BUFFER_STOP_PULL_MAX_M`] is removed from `points`. Gives each stop that was moved or removed.
pub fn buffer_stops_off_roads(
    lines: &[RailLine],
    points: &mut Vec<RailPointAt>,
    roads: &[crate::railclear::Neighbour],
) -> Vec<PulledStop> {
    const STEP_M: f64 = 0.5;
    let mut out = Vec::new();
    points.retain_mut(|p| {
        if p.kind != RailPointKind::BufferStop {
            return true;
        }
        let Some(line) = lines.get(p.stretch).filter(|l| l.rail) else {
            return true;
        };
        let total = polyline_length(&line.points);
        let length = if line.small {
            LINE_BREAK_SMALL_M
        } else {
            LINE_BREAK_M
        };
        // towards the nearer end of the line the track lies the other way (as `point_objects` sets it back)
        let towards = if p.along_m <= total / 2.0 { 1.0 } else { -1.0 };
        let on_road = |along: f64| {
            (0..=8).any(|k| {
                let at = point_along(&line.points, along + towards * length * f64::from(k) / 8.0);
                roads.iter().any(|road| {
                    crate::railclear::distance_to(at, &road.line)
                        .is_some_and(|d| d < road.half_width + RAIL_ON_ROAD_REACH_M)
                })
            })
        };
        if !on_road(p.along_m) {
            return true;
        }
        let mut by = STEP_M;
        let found = loop {
            let along = p.along_m + towards * by;
            if by > BUFFER_STOP_PULL_MAX_M || !(0.0..=total).contains(&(along + towards * length)) {
                break None;
            }
            if !on_road(along) {
                break Some(along);
            }
            by += STEP_M;
        };
        out.push(PulledStop {
            node: p.node,
            stretch: line.id.clone(),
            at: p.point,
            by_m: found.map(|along| (along - p.along_m).abs()),
        });
        match found {
            Some(along) => {
                p.along_m = along;
                p.point = point_along(&line.points, along);
                true
            }
            None => false,
        }
    });
    out
}

/// A piece of track on a line for [`buffer_stops_at_kept_track`]: its start, its end, and whether it is left out (on a road).
pub type TrackPiece = ((f64, f64), (f64, f64), bool);

/// Moves each buffer stop of `points` on the lines `lines` whose end of the line has pieces left out (`pieces`, by the id of
/// the line, in any order) to the end of the last kept piece there, so that it ends the track that is made (R65): the
/// pieces are ordered along the line from the stop's end inward, and the stop stands where the first kept one begins. A stop
/// whose line has no kept piece is removed from `points`. Gives each stop that was moved or removed.
#[must_use]
pub fn buffer_stops_at_kept_track(
    lines: &[RailLine],
    points: &mut Vec<RailPointAt>,
    pieces: &std::collections::BTreeMap<String, Vec<TrackPiece>>,
) -> Vec<PulledStop> {
    let mut out = Vec::new();
    points.retain_mut(|p| {
        if p.kind != RailPointKind::BufferStop {
            return true;
        }
        let Some(line) = lines.get(p.stretch).filter(|l| l.rail) else {
            return true;
        };
        let Some(own) = pieces
            .get(&line.id)
            .filter(|own| own.iter().any(|piece| piece.2))
        else {
            return true;
        };
        let total = polyline_length(&line.points);
        // towards the nearer end of the line the track lies the other way
        let towards = if p.along_m <= total / 2.0 { 1.0 } else { -1.0 };
        // each piece as its span along the line, from the stop's end inward
        let mut spans: Vec<(f64, f64, bool)> = own
            .iter()
            .map(|&(a, b, left_out)| {
                let (a, b) = (along_line(&line.points, a), along_line(&line.points, b));
                (a.min(b), a.max(b), left_out)
            })
            .collect();
        if towards > 0.0 {
            spans.sort_by(|x, y| x.0.total_cmp(&y.0));
        } else {
            spans.sort_by(|x, y| y.1.total_cmp(&x.1));
        }
        // only pieces left out at the stop's own end move it (within a metre of the stop)
        let at_stop = |s: &(f64, f64, bool)| {
            s.2 && if towards > 0.0 {
                s.0 <= p.along_m + 1.0
            } else {
                s.1 >= p.along_m - 1.0
            }
        };
        if !spans.first().is_some_and(at_stop) {
            return true;
        }
        let kept = spans
            .iter()
            .find(|s| !s.2)
            .map(|s| if towards > 0.0 { s.0 } else { s.1 });
        out.push(PulledStop {
            node: p.node,
            stretch: line.id.clone(),
            at: p.point,
            by_m: kept.map(|along| (along - p.along_m).abs()),
        });
        match kept {
            Some(along) => {
                p.along_m = along;
                p.point = point_along(&line.points, along);
                true
            }
            None => false,
        }
    });
    out
}

/// A rail stretch as the objects of its points are placed on it.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent properties of the stretch, each read on its own"
)]
pub struct RailLine {
    /// The stretch's id (the feature of its objects).
    pub id: String,
    /// The line in map metres, in the direction of the stretch: its canonical direction, which runs against the
    /// OpenStreetMap way where [`RailLine::reversed`] is set.
    pub points: Vec<(f64, f64)>,
    /// The width of its bed in metres at game size ([`RAIL_BED_SINGLE_M`] or [`RAIL_BED_DOUBLE_M`]).
    pub bed_m: f64,
    /// Whether `points` run against the direction of the OpenStreetMap way (stretches are stored in a canonical
    /// direction), so that the sides seen along the way are mirrored on the line.
    pub reversed: bool,
    /// Whether the line is of the small (narrow-gauge) set: its buffer stops are `Rail_LineBreak_Small`.
    pub small: bool,
    /// Whether the line is a railway that is built (a rail stretch that is no tunnel, no trackbed): only such lines carry
    /// objects.
    pub rail: bool,
    /// Whether the line is a rail bridge: no platform is laid beside it (it would float).
    pub bridge: bool,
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
    /// Whether this is the first piece of a platform: one for each platform that was made.
    pub platform: bool,
    /// Whether this is a piece of a platform (its first, its segments or its last).
    pub platform_piece: bool,
}

/// A platform that was not made for lack of room beside its track (ruling R43).
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedPlatform {
    /// The stretch of the track it would stand at.
    pub stretch: String,
    /// The middle of the platform.
    pub at: (f64, f64),
    /// How much short of its room the platform is at its worst piece, in metres.
    pub shortfall_m: f64,
}

/// The objects of the railway points and what was left out of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PointObjects {
    /// The objects.
    pub objects: Vec<PointObject>,
    /// The platforms that were left out, one for each.
    pub dropped: Vec<DroppedPlatform>,
}

/// The room a platform needs: given the stretch it stands at and the middles of all its pieces, `None` where they all have room, else the worst shortfall in
/// metres.
pub type RoomFor<'a> = &'a dyn Fn(&str, &[(f64, f64)]) -> Option<f64>;

/// Which side of the line (in the direction of its points) an object stands: right is clockwise from the direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Right,
    Left,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Right,
        }
    }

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

/// The platform a way makes beside `line`: `None` where it lies around the track (its lateral distances have both
/// signs, a crossing or an area enclosing the line) or too far from it. The side is that of the mean lateral distance of
/// the way's vertices (its centroid).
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
    let (lo, hi) = projected
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.1), hi.max(p.1))
        });
    let from = projected.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let to = projected
        .iter()
        .map(|p| p.0)
        .fold(f64::NEG_INFINITY, f64::max);
    let straddles = lo < 0.0 && hi > 0.0;
    (mean.abs() <= PLATFORM_REACH_M && !straddles && from.is_finite() && to.is_finite()).then_some(
        WayPlatform {
            from,
            to,
            side: if mean < 0.0 { Side::Left } else { Side::Right },
        },
    )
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
/// Sides are seen along the OpenStreetMap way, the direction of travel; a line that runs against its way
/// ([`RailLine::reversed`]) has them mirrored. "Right" is clockwise from the direction.
///
/// - **Signal** (`railway=signal`): `Rail_Signals` beside the track at the node, on the side of
///   `railway:signal:position` (`left` or `right`); any other value (`bridge`, `overhead`, nothing) puts it on the right.
///   `railway:signal:direction=backward` makes it a signal for the opposite direction: the side is seen from there and
///   the model faces against the way. Its centre stands [`SIGNAL_CLEAR_M`] beyond the edge of the bed.
/// - **Buffer stop** (`railway=buffer_stop`): `Rail_LineBreak_Concrete` (`Rail_LineBreak_Small` on a narrow-gauge line), its
///   width across the track, set back from the node by half its length towards the nearer part of the line so that its far
///   face is at the end. A node that is no end of its track gets one all the same.
/// - **Platform**: `Rail_Platform_Start`, `Rail_Platform_Segment`s and a second, turned `Start`, [`PLATFORM_START_M`] and
///   [`PLATFORM_SEGMENT_PITCH_M`] long, each laid from the end points of its own stretch of the offset line so that it
///   follows a curve. Every `railway=platform` way of `platforms` (map metres) within [`PLATFORM_REACH_M`] of a rail line
///   is a platform by itself: it covers the way along its **nearest** line, on the side of the way's centroid; a way that
///   encloses the line is none. A `railway=station`, `halt` or `stop` (a stop is a halt) that has no such way within
///   [`PLATFORM_REACH_M`] gets [`RAIL_PLATFORM_M`] (not scaled) centred on it, moved along the line where it would run
///   over the end: a station on both sides, a halt or stop on the right. A platform stands beside the track edge
///   ([`PLATFORM_EDGE_CLEAR_M`]), beside a double track outside its bed. One that overlaps an earlier one on the same
///   side (ways, then stations, halts, stops) is left out.
///
/// The ids are `rail/<stretch>/<slot>` from [`POINT_SLOT_BASE`], 1024 per block: the points of a stretch are counted along
/// it and then by node id, the platform ways of the stretch after them (along the line, then the side): they do not depend on the
/// order of the inputs. `height_at(stretch id, point)` gives the height of the track there; an object it knows no height
/// for (a stretch with no solved profile) is left out. The result is in id order. Nothing is random. The models are taken as
/// symmetric across the track; `docs/formats/rail-water-objects.md` does not say which way they face.
#[must_use]
pub fn point_objects(
    lines: &[RailLine],
    points: &[RailPointAt],
    platforms: &[Vec<(f64, f64)>],
    height_at: &HeightAt<'_>,
) -> Vec<PointObject> {
    point_objects_with(lines, points, platforms, height_at, &|_, _| None).objects
}

/// [`point_objects`] with the room of the platforms looked at: a platform whose pieces have not all room (`room` returns the
/// shortfall) is not made as a whole, none of its pieces (no lost ramp, no hole). A halt's or a stop's platform, which has no way
/// of its own, tries the other side of the track first. What is left out is told in [`PointObjects::dropped`].
#[must_use]
pub fn point_objects_with(
    lines: &[RailLine],
    points: &[RailPointAt],
    platforms: &[Vec<(f64, f64)>],
    height_at: &HeightAt<'_>,
    room: RoomFor<'_>,
) -> PointObjects {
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
        blocks.push((p, next_block(&mut counted, p.stretch)));
    }
    let mut out = Vec::new();
    for &(p, base) in &blocks {
        let Some(line) = lines.get(p.stretch).filter(|l| l.rail) else {
            continue;
        };
        let total = polyline_length(&line.points);
        let (dx, dy) = tangent_at(&line.points, p.along_m, total);
        let heading = dx.atan2(dy);
        let (model, at, yaw) = match p.kind {
            RailPointKind::Signal => {
                let tag = |key: &str| p.tags.get(key).map(String::as_str);
                let mut side = if tag("railway:signal:position") == Some("left") {
                    Side::Left
                } else {
                    Side::Right
                };
                let backward = tag("railway:signal:direction") == Some("backward");
                if backward {
                    side = side.opposite();
                }
                if line.reversed {
                    side = side.opposite();
                }
                let offset = side.sign() * (line.bed_m / 2.0 + SIGNAL_CLEAR_M);
                let yaw = if backward {
                    heading + std::f64::consts::PI
                } else {
                    heading
                };
                (
                    SIGNAL_MODEL,
                    (p.point.0 + dy * offset, p.point.1 - dx * offset),
                    yaw,
                )
            }
            RailPointKind::BufferStop => {
                let (model, length) = if line.small {
                    (LINE_BREAK_SMALL_MODEL, LINE_BREAK_SMALL_M)
                } else {
                    (LINE_BREAK_MODEL, LINE_BREAK_M)
                };
                // towards the nearer end of the line the track lies the other way
                let towards = if p.along_m <= total / 2.0 { 1.0 } else { -1.0 };
                let back = towards * length / 2.0;
                (
                    model,
                    (p.point.0 + dx * back, p.point.1 + dy * back),
                    heading,
                )
            }
            _ => continue,
        };
        // the height of the track where the object stands: a buffer stop is set back from its node
        if let Some(height) = height_at(&line.id, at) {
            out.push(PointObject {
                object: GeneratedObject {
                    id: object_id(line, base),
                    model: model.to_string(),
                    x: at.0,
                    y: at.1,
                    yaw,
                    scale: 1.0,
                },
                height,
                platform: false,
                platform_piece: false,
            });
        }
    }
    let mut dropped = Vec::new();
    out.extend(platform_objects(
        lines,
        &blocks,
        &mut counted,
        platforms,
        height_at,
        room,
        &mut dropped,
    ));
    out.sort_by(|a, b| {
        a.object
            .id
            .feature
            .cmp(&b.object.id.feature)
            .then(a.object.id.slot.cmp(&b.object.id.slot))
    });
    PointObjects {
        objects: out,
        dropped,
    }
}

/// The first slot of the next free block of `stretch`.
fn next_block(counted: &mut std::collections::BTreeMap<usize, u32>, stretch: usize) -> u32 {
    let n = counted.entry(stretch).or_insert(0);
    let base = POINT_SLOT_BASE.saturating_add(n.saturating_mul(SLOTS_PER_POINT));
    *n = n.saturating_add(1);
    base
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

/// A platform to lay: the line (an index into the lines), the side and the span along it.
struct Span {
    line: usize,
    side: Side,
    from: f64,
    to: f64,
    /// Whether the other side of the track is tried when this one has no room (a halt's or stop's platform has no way of its own).
    alternative: bool,
}

/// The platforms of the `platforms` ways and of the stations, halts and stops among `blocks` (each point with its first
/// slot) that no way serves; see [`point_objects`].
fn platform_objects(
    lines: &[RailLine],
    blocks: &[(&RailPointAt, u32)],
    counted: &mut std::collections::BTreeMap<usize, u32>,
    platforms: &[Vec<(f64, f64)>],
    height_at: &HeightAt<'_>,
    room: RoomFor<'_>,
    dropped: &mut Vec<DroppedPlatform>,
) -> Vec<PointObject> {
    let mut ways = way_spans(lines, platforms);
    ways.sort_by(|a, b| {
        a.0.line
            .cmp(&b.0.line)
            .then(a.0.from.total_cmp(&b.0.from))
            .then((a.0.side == Side::Left).cmp(&(b.0.side == Side::Left)))
    });
    let mut jobs: Vec<(Span, u32)> = Vec::new();
    for (span, _) in &ways {
        let base = next_block(counted, span.line);
        jobs.push((
            Span {
                line: span.line,
                side: span.side,
                from: span.from,
                to: span.to,
                alternative: false,
            },
            base,
        ));
    }
    // stations before halts before stops, those no way serves
    let mut order: Vec<&(&RailPointAt, u32)> = blocks
        .iter()
        .filter(|(p, _)| has_platform(p.kind))
        .filter(|(p, _)| {
            !ways
                .iter()
                .any(|(_, way)| distance_to(way, p.point) <= PLATFORM_REACH_M)
        })
        .collect();
    order.sort_by_key(|(p, _)| match p.kind {
        RailPointKind::Station => 0,
        RailPointKind::Halt => 1,
        _ => 2,
    });
    for &&(p, base) in &order {
        let Some(line) = lines.get(p.stretch).filter(|l| l.rail) else {
            continue;
        };
        let total = polyline_length(&line.points);
        // the window moves along the line where it would run over an end
        let mut from = p.along_m - RAIL_PLATFORM_M / 2.0;
        let mut to = from + RAIL_PLATFORM_M;
        if to > total {
            to = total;
            from = (total - RAIL_PLATFORM_M).max(0.0);
        }
        if from < 0.0 {
            from = 0.0;
            to = RAIL_PLATFORM_M.min(total);
        }
        // the halt's side is seen along the way
        let right = if line.reversed {
            Side::Left
        } else {
            Side::Right
        };
        jobs.push((
            Span {
                line: p.stretch,
                side: right,
                from,
                to,
                alternative: p.kind != RailPointKind::Station,
            },
            base,
        ));
        if p.kind == RailPointKind::Station {
            jobs.push((
                Span {
                    line: p.stretch,
                    side: right.opposite(),
                    from,
                    to,
                    alternative: false,
                },
                base,
            ));
        }
    }
    lay_spans(lines, jobs, height_at, room, dropped)
}

/// Each platform way on its nearest rail line: the platform it makes there and the way.
fn way_spans<'a>(
    lines: &[RailLine],
    platforms: &'a [Vec<(f64, f64)>],
) -> Vec<(Span, &'a [(f64, f64)])> {
    let mut ways: Vec<(Span, &[(f64, f64)])> = Vec::new();
    for way in platforms {
        let mut nearest: Option<(f64, usize)> = None;
        for (index, line) in lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.rail && !l.bridge)
        {
            let gap = way
                .iter()
                .map(|&v| distance_to(&line.points, v))
                .fold(f64::INFINITY, f64::min);
            if gap <= PLATFORM_REACH_M && nearest.is_none_or(|n| (gap, index) < n) {
                nearest = Some((gap, index));
            }
        }
        let Some((_, index)) = nearest else { continue };
        let Some(line) = lines.get(index) else {
            continue;
        };
        let total = polyline_length(&line.points);
        if let Some(w) = way_platform(line, way) {
            ways.push((
                Span {
                    line: index,
                    side: w.side,
                    from: w.from.max(0.0),
                    to: w.to.min(total),
                    alternative: false,
                },
                way.as_slice(),
            ));
        }
    }
    ways
}

/// Lays the platforms of `jobs` (a span and the first slot of its block), leaving out one that is too short or overlaps an
/// earlier one on the same side.
fn lay_spans(
    lines: &[RailLine],
    jobs: Vec<(Span, u32)>,
    height_at: &HeightAt<'_>,
    room: RoomFor<'_>,
    dropped: &mut Vec<DroppedPlatform>,
) -> Vec<PointObject> {
    let mut out = Vec::new();
    let mut taken: Vec<(usize, Side, f64, f64)> = Vec::new();
    // the slots of a block are used up by its platforms one after the other
    let mut used: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
    for (span, base) in jobs {
        let Some(line) = lines.get(span.line) else {
            continue;
        };
        let total = polyline_length(&line.points);
        let from = span.from;
        let to = span.to.min(total).min(from + PLATFORM_MAX_M);
        if to - from < 2.0 * PLATFORM_START_M {
            continue;
        }
        // the side first, then (for a platform with no way of its own) the other one; the first that has room for every piece
        let mut sides = vec![span.side];
        if span.alternative {
            sides.push(span.side.opposite());
        }
        let mut worst: Option<(f64, (f64, f64))> = None;
        let mut chosen: Option<(Side, Vec<PlatformPiece>)> = None;
        for side in sides {
            let overlaps = taken.iter().any(|&(stretch, s, a, b)| {
                let common = to.min(b) - from.max(a);
                stretch == span.line && s == side && common > 0.5 * (to - from).min(b - a)
            });
            if overlaps {
                continue;
            }
            let laid = laid_pieces(line, side, from, to, total);
            let centres: Vec<(f64, f64)> = laid.iter().map(|q| q.at).collect();
            match room(&line.id, &centres) {
                None => {
                    chosen = Some((side, laid));
                    break;
                }
                Some(short) => {
                    if worst.is_none_or(|(w, _)| short > w) {
                        let middle = centres
                            .get(centres.len() / 2)
                            .copied()
                            .unwrap_or((0.0, 0.0));
                        worst = Some((short, middle));
                    }
                }
            }
        }
        let Some((side, laid)) = chosen else {
            if let Some((shortfall_m, at)) = worst {
                dropped.push(DroppedPlatform {
                    stretch: line.id.clone(),
                    at,
                    shortfall_m,
                });
            }
            continue;
        };
        taken.push((span.line, side, from, to));
        let k = used.entry(base).or_insert(0);
        for (n, piece) in laid.into_iter().enumerate() {
            if *k >= SLOTS_PER_POINT {
                break;
            }
            let id = object_id(line, base.saturating_add(*k));
            *k = k.saturating_add(1);
            if let Some(height) = height_at(&line.id, piece.on) {
                out.push(PointObject {
                    object: GeneratedObject {
                        id,
                        model: piece.model.to_string(),
                        x: piece.at.0,
                        y: piece.at.1,
                        yaw: piece.yaw,
                        scale: 1.0,
                    },
                    height,
                    platform: n == 0,
                    platform_piece: true,
                });
            }
        }
    }
    out
}

/// A piece of a platform laid on a line: its model, its middle, its yaw and the point of the line it stands at.
struct PlatformPiece {
    model: &'static str,
    at: (f64, f64),
    yaw: f64,
    on: (f64, f64),
}

/// The pieces of a platform from `from` to `to` on `side` of `line`, laid.
fn laid_pieces(line: &RailLine, side: Side, from: f64, to: f64, total: f64) -> Vec<PlatformPiece> {
    let offset = side.sign()
        * if line.bed_m > RAIL_BED_SINGLE_M {
            line.bed_m / 2.0 + PLATFORM_HALF_WIDTH_M
        } else {
            PLATFORM_EDGE_CLEAR_M + PLATFORM_HALF_WIDTH_M
        };
    platform_pieces(from, to)
        .into_iter()
        .map(|(model, s, length, turned)| {
            let (at, yaw) = lay_piece(line, s, length, offset, turned);
            PlatformPiece {
                model,
                at,
                yaw,
                on: point_along(&line.points, s.clamp(0.0, total)),
            }
        })
        .collect()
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
