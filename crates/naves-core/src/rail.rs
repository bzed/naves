// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Railways: the numbers every rail stage shares, and how roads and rails cross.

use crate::catalog::LineKind;
use crate::heightmap::Heightmap;
use crate::junctions::{Junction, JunctionKind};
use crate::railgraph::{RailNode, RailPointKind, rail_points};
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

/// The height of the track surface above the model's origin for the rail bridge `model` (a file name, with or without
/// folder and extension), in metres: the model's roadway LOD (`docs/formats/rail-water-objects.md`, section 4). The
/// `15` family's deck lies at 6.25 to 6.55 m (the track on top of it: 6.55), `Rail_Bridge_40` at 4.015 m. A bridge
/// object is placed so that this height is at the rail profile. `None` for a model that is no rail bridge.
#[must_use]
pub fn bridge_deck_y(model: &str) -> Option<f64> {
    use crate::catalog::RailPart;
    match crate::catalog::rail::classify(model)? {
        RailPart::Bridge | RailPart::BridgeEnd => {
            if model.to_ascii_lowercase().contains("bridge_40") {
                Some(4.015)
            } else {
                Some(6.55)
            }
        }
        _ => None,
    }
}

/// The length of a platform when OpenStreetMap gives none, in real metres (scaled with the map like any length
/// along a line): 60 m (spec 5.2).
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
