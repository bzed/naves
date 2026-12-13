// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The points of a railway: switches, level crossings, signals, stops and the like, found on the rail stretches of the
//! road graph (see [`crate::roadnet`]).

use std::collections::BTreeMap;

use crate::catalog::LineKind;
use crate::roadnet::{RoadGraph, polyline_length};

/// How far from a rail stretch a point may lie and still be on it, in map metres.
pub const ON_LINE_M: f64 = 0.5;

/// How far a widened curve may move a rail line off its line of OpenStreetMap and still keep the points found on it, in map
/// metres: the widening has no cap of its own (the 2048 example moves up to 9 m in one run and 12 to 14 m in others, some of that
/// with a move away from a road on top).
const WIDEN_REACH_M: f64 = 8.0;

/// How far a moved rail stretch may lie from a point found on its line of OpenStreetMap ([`rail_points_moved`]), in map metres:
/// the furthest move away from a road ([`crate::railclear::MAX_PUSH_M`]) and a widened curve. A point beyond it is told
/// ([`rail_points_moved_with_lost`]).
pub const MOVED_REACH_M: f64 = crate::railclear::MAX_PUSH_M + WIDEN_REACH_M;

/// How much the distance to the moved line counts against the distance to the line of OpenStreetMap when two stretches have a
/// point on their lines of OpenStreetMap (the parts of one stretch, cut later, share the line of the whole).
const MOVED_WEIGHT: f64 = 0.01;

/// The distance of `p` from `line`, the place of its foot along the line and the foot; `None` for a line of no segment.
fn nearest_along(line: &[(f64, f64)], p: (f64, f64)) -> Option<(f64, f64, (f64, f64))> {
    let mut best: Option<(f64, f64, (f64, f64))> = None;
    let mut run = 0.0;
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let (foot, t) = nearest_on_segment(*a, *b, p);
        let gap = polyline_length(&[foot, p]);
        let length = polyline_length(&[*a, *b]);
        if best.is_none_or(|(g, ..)| gap < g) {
            best = Some((gap, run + t * length, foot));
        }
        run += length;
    }
    best
}

/// The kind of a point on a railway: the `railway=*` value of an OpenStreetMap node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RailPointKind {
    /// `railway=switch`.
    Switch,
    /// `railway=level_crossing`: a road crosses the line at the node.
    LevelCrossing,
    /// `railway=crossing`: a footway crosses the line at the node.
    Crossing,
    /// `railway=signal`.
    Signal,
    /// `railway=stop`: where a train stops.
    Stop,
    /// `railway=station`.
    Station,
    /// `railway=halt`.
    Halt,
    /// `railway=buffer_stop`: the end of a track.
    BufferStop,
}

impl RailPointKind {
    /// The kind of the `railway` tag value `value`, `None` for any other value.
    #[must_use]
    pub fn from_tag(value: &str) -> Option<Self> {
        Some(match value {
            "switch" => Self::Switch,
            "level_crossing" => Self::LevelCrossing,
            "crossing" => Self::Crossing,
            "signal" => Self::Signal,
            "stop" => Self::Stop,
            "station" => Self::Station,
            "halt" => Self::Halt,
            "buffer_stop" => Self::BufferStop,
            _ => return None,
        })
    }
}

/// An OpenStreetMap node with a `railway` tag, as the build reads it: where it is and what it is tagged with.
#[derive(Debug, Clone, PartialEq)]
pub struct RailNode {
    /// The OpenStreetMap node id.
    pub id: i64,
    /// Its position in map metres.
    pub point: (f64, f64),
    /// The tags the later stages read (`railway`, `railway:signal:position`, `name`, `public_transport`, `platform`,
    /// `local_ref` and the like).
    pub tags: BTreeMap<String, String>,
}

/// A railway point on a rail stretch of the graph.
#[derive(Debug, Clone, PartialEq)]
pub struct RailPointAt {
    /// The OpenStreetMap node id.
    pub node: i64,
    /// What it is.
    pub kind: RailPointKind,
    /// The rail stretch it lies on, an index into [`RoadGraph::stretches`].
    pub stretch: usize,
    /// The distance from the start of the stretch along its line, in map metres.
    pub along_m: f64,
    /// Its position on the line of the stretch, in map metres.
    pub point: (f64, f64),
    /// The tags of the node, as they were (`railway:signal:position`, `name`, platform information).
    pub tags: BTreeMap<String, String>,
}

/// The railway points among `nodes` that lie on a rail stretch of `graph` (within [`ON_LINE_M`] of its line), each on
/// the nearest one. A node that is the end of rail stretches (a switch) is found by its id and belongs to the stretch with
/// the lowest index among them. A node whose `railway` tag is not a point, or that lies on no rail stretch, is left out. The result
/// is in the order of the stretch, then the place along it, then the node id.
///
/// The stretches do not keep the ids of their inner nodes, so a node is found by its position.
#[must_use]
pub fn rail_points(graph: &RoadGraph, nodes: &[RailNode]) -> Vec<RailPointAt> {
    rail_points_moved(graph, nodes, &std::collections::BTreeMap::new())
}

/// [`rail_points`] where the stretches of `osm_lines` (by id) were moved off the line of OpenStreetMap they had (away from a road,
/// widened in a curve).
#[must_use]
pub fn rail_points_moved(
    graph: &RoadGraph,
    nodes: &[RailNode],
    osm_lines: &std::collections::BTreeMap<String, Vec<(f64, f64)>>,
) -> Vec<RailPointAt> {
    rail_points_moved_with_lost(graph, nodes, osm_lines).0
}

/// A railway point that lies on the line of OpenStreetMap of a moved stretch whose moved line is further than [`MOVED_REACH_M`]
/// from it: it is put on no stretch.
#[derive(Debug, Clone, PartialEq)]
pub struct LostPoint {
    /// The OpenStreetMap node id.
    pub node: i64,
    /// What it is.
    pub kind: RailPointKind,
    /// Where it is, in map metres.
    pub point: (f64, f64),
    /// How far the nearest moved line lies from it, in map metres.
    pub moved_m: f64,
}

/// [`rail_points_moved`] and the points it found on a line of OpenStreetMap but could not put on the moved line (too far from it).
#[must_use]
pub fn rail_points_moved_with_lost(
    graph: &RoadGraph,
    nodes: &[RailNode],
    osm_lines: &std::collections::BTreeMap<String, Vec<(f64, f64)>>,
) -> (Vec<RailPointAt>, Vec<LostPoint>) {
    let mut found = Vec::new();
    let mut lost = Vec::new();
    for node in nodes {
        let Some(kind) = node
            .tags
            .get("railway")
            .and_then(|v| RailPointKind::from_tag(v))
        else {
            continue;
        };
        // a node that is the end of a rail stretch (a switch, a buffer stop, a change of attribute) is found by its id:
        // the stretch with the lowest index that starts or ends there
        let at_end = graph.stretches.iter().enumerate().find_map(|(index, s)| {
            if s.family.line_kind() != LineKind::Rail {
                return None;
            }
            if s.start == node.id {
                return s.points.first().map(|&p| (index, 0.0, p));
            }
            (s.end == node.id)
                .then(|| {
                    s.points
                        .last()
                        .map(|&p| (index, polyline_length(&s.points), p))
                })
                .flatten()
        });
        if let Some((stretch, along_m, point)) = at_end {
            found.push(RailPointAt {
                node: node.id,
                kind,
                stretch,
                along_m,
                point,
                tags: node.tags.clone(),
            });
            continue;
        }
        // an inner node: by its position on the nearest rail stretch
        // (a moved stretch by its line of OpenStreetMap, the place then the nearest of the moved line, within MOVED_REACH_M; of the
        // parts of a stretch cut later, which share the line of the whole, the part whose line is nearest)
        let mut best: Option<(f64, usize, f64, (f64, f64))> = None;
        // the nearest moved line of the stretches the point lies on by their lines of OpenStreetMap but that are out of reach
        let mut beyond: Option<f64> = None;
        for (index, stretch) in graph.stretches.iter().enumerate() {
            if stretch.family.line_kind() != LineKind::Rail {
                continue;
            }
            let osm = osm_lines.get(&stretch.id);
            let Some((gap, along, foot)) =
                nearest_along(osm.unwrap_or(&stretch.points), node.point)
            else {
                continue;
            };
            if gap > ON_LINE_M {
                continue;
            }
            let found = if osm.is_some() {
                let moved = nearest_along(&stretch.points, node.point);
                if let Some((far, ..)) = moved.filter(|(moved, ..)| *moved > MOVED_REACH_M) {
                    beyond = Some(beyond.map_or(far, |least: f64| least.min(far)));
                }
                moved
                    .filter(|(moved, ..)| *moved <= MOVED_REACH_M)
                    .map(|(moved, along, foot)| (gap + MOVED_WEIGHT * moved, along, foot))
            } else {
                Some((gap, along, foot))
            };
            if let Some((key, along, foot)) = found
                && best.is_none_or(|(least, ..)| key < least)
            {
                best = Some((key, index, along, foot));
            }
        }
        if let Some((_, stretch, along_m, point)) = best {
            found.push(RailPointAt {
                node: node.id,
                kind,
                stretch,
                along_m,
                point,
                tags: node.tags.clone(),
            });
        } else if let Some(moved_m) = beyond {
            lost.push(LostPoint {
                node: node.id,
                kind,
                point: node.point,
                moved_m,
            });
        }
    }
    found.sort_by(|a, b| {
        a.stretch
            .cmp(&b.stretch)
            .then(a.along_m.total_cmp(&b.along_m))
            .then(a.node.cmp(&b.node))
    });
    (found, lost)
}

/// The point of the segment `a`-`b` nearest to `p` and its place along the segment from 0 to 1.
#[expect(
    clippy::many_single_char_names,
    reason = "the names of the two segments and their intersection, as in the textbook formula"
)]
pub(crate) fn nearest_on_segment(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> ((f64, f64), f64) {
    let d = (b.0 - a.0, b.1 - a.1);
    let len2 = d.0 * d.0 + d.1 * d.1;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((a.0 + t * d.0, a.1 + t * d.1), t)
}
