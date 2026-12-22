// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where roads and railways cross water, and what is made there (spec 2026-11-28, 5.6; water plan Task 7).
//!
//! [`classify`] reads the crossings of the lines **after** the corridor step, so that a line it moved crosses where it
//! runs now, and names both lines by id (the stretch and the reach), never by position. The table is: what
//! OpenStreetMap says first (an open bridge, a `ford`, a `tunnel=culvert` run of the water), then the class of the
//! water: a river gets an added bridge, a stream and a creek a culvert. A rail never fords, and an abandoned trackbed
//! gets no bridge: over a river it stays as it is. An OpenStreetMap bridge the build does not make as something open
//! underneath (a fill, an embankment, the pipes of a culvert bridge, a levelled bridge) closes the bed and is a
//! culvert. A tunnel crosses nothing, and a crossing inside a lake is none.
//!
//! [`leave_out`] turns the culverts and the fords into the spans of the reaches that
//! [`carve`](crate::water::beds::carve) and [`surface_objects`](crate::water::pieces::surface_objects) read. A river
//! crossing without an OpenStreetMap bridge is an added bridge that nothing builds yet: it gets no span, so its bed
//! is dug through, as before.
//!
//! No input makes it panic, and the work of a crossing is bounded by the boxes of the segments near it: the crossings
//! are found through an R-tree of the segments of the lines, and a span reaches no further than
//! [`CROSSING_REACH_MAX_M`] from its crossing.

use std::collections::{BTreeMap, BTreeSet};

use rstar::primitives::{GeomWithData, Line};
use rstar::{AABB, RTree};

use crate::bridgekind::BridgeKind;
use crate::corridor::{Pt, WaterClass};
use crate::features::{Feature, FeatureKind, WaterStep};
use crate::rail::{RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M, TRACKBED_PATH_M};
use crate::roadnet::{NO_NODE, Rails, RoadGraph, Stretch, stretch_ways};
use crate::water::beds::segment_crossing;
use crate::water::network::{FlowNetwork, Reach};
use crate::water::{BANK_FREEBOARD_M, FORD_DEPTH_M};

/// How far from the edge of a road or of a railway's bed the bed of a stream under it ends, in metres (spec 5.6).
pub const CULVERT_CLEAR_M: f64 = 2.0;

/// How far along the water one crossing may reach, in metres, to each side of it: a road that runs along a stream
/// must not wipe the stream out. A span of a flat crossing is longer the flatter it is, and is cut off here; how
/// often that happens is counted ([`LeftOut::capped`]).
pub const CROSSING_REACH_MAX_M: f64 = 40.0;

/// How many metres along the water the bed of a ford runs for every metre it falls back to the bed of the class (1:3).
pub const FORD_RAMP_RUN: f64 = 3.0;

/// How far from a `ford` node a crossing may lie and still be that ford, in metres, where the node names only one of
/// the two lines.
pub const FORD_MATCH_M: f64 = 15.0;

/// How far along a line two hits are the same crossing, in metres.
const SAME_CROSSING_M: f64 = 0.5;

/// How often the line of a reach is read where a span is measured, in metres.
const WALK_STEP_M: f64 = 0.25;

/// What is made of a crossing of a road or a railway and a reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossingKind {
    /// The line goes over the water on a bridge. `added` is a bridge OpenStreetMap does not have: nothing builds it
    /// yet, so the bed is dug through there.
    Bridge {
        /// Whether Náves adds the bridge (a river without one in OpenStreetMap).
        added: bool,
    },
    /// The water goes under the line: bed and water pieces stop short of it on both sides.
    Culvert,
    /// The road goes through the water on a raised bed.
    Ford,
}

/// A crossing of a road or a railway with a reach of the water.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterCrossing {
    /// The id of the road or rail stretch.
    pub line: String,
    /// Whether the line is a railway.
    pub rail: bool,
    /// The id of the reach.
    pub reach: String,
    /// Where they cross, in map metres.
    pub at: Pt,
    /// How far along the reach, in metres from where the water enters it.
    pub along_m: f64,
    /// The angle between the two lines, in degrees, 90 at most.
    pub angle_deg: f64,
    /// What is made of it.
    pub kind: CrossingKind,
}

/// One end of the interval of a reach that a crossing takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    /// No bed and no water piece: a culvert.
    LeftOut,
    /// The bed is raised to the depth a car fords, with ramps along the water; the water goes on.
    Ford,
}

/// The part of a reach that a crossing takes, from `from_m` to `to_m` metres along it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachSpan {
    /// Where it starts, in metres along the reach.
    pub from_m: f64,
    /// Where it ends.
    pub to_m: f64,
    /// What it is.
    pub kind: SpanKind,
    /// The segments of the road's or rail's line near the crossing: the ground within [`ReachSpan::clear_m`] of them
    /// is not this reach's to shape (a flat crossing would dig into the road otherwise).
    pub line: Vec<(Pt, Pt)>,
    /// How far from [`ReachSpan::line`] the carve keeps the ground, in metres.
    pub clear_m: f64,
}

impl ReachSpan {
    /// A span that only takes the metres from `from_m` to `to_m` of its reach, of no road.
    #[must_use]
    pub fn left_out(from_m: f64, to_m: f64) -> ReachSpan {
        ReachSpan {
            from_m,
            to_m,
            kind: SpanKind::LeftOut,
            line: Vec::new(),
            clear_m: 0.0,
        }
    }
}

/// The spans of every reach that has one, by the id of the reach, sorted by where they start.
pub type Spans = BTreeMap<String, Vec<ReachSpan>>;

/// A ford: where a road goes through a reach, and what of the ground belongs to it.
#[derive(Debug, Clone, PartialEq)]
pub struct FordZone {
    /// The id of the road stretch.
    pub line: String,
    /// The id of the reach.
    pub reach: String,
    /// Where they cross.
    pub at: Pt,
    /// The road's line near the crossing.
    road: Vec<(Pt, Pt)>,
    /// The part of the reach's line under the road, as segments with the metres along the reach where each starts.
    water: Vec<(Pt, Pt, f64)>,
    /// How far from [`FordZone::road`] the zone reaches.
    road_m: f64,
    /// Half the width of the bed of the reach.
    bed_half_m: f64,
    /// Half the width of the channel at the top of its banks.
    top_half_m: f64,
    /// How far below the bank top the bed of the ford lies.
    depth_m: f64,
}

impl FordZone {
    /// How deep the water over the bed of the ford is meant to be, in metres.
    #[must_use]
    pub fn water_depth_m(&self) -> f64 {
        self.depth_m - crate::water::BANK_FREEBOARD_M
    }

    /// The distance of `p` to the reach within the zone, and the metres along the reach of the place nearest.
    fn water_at(&self, p: Pt) -> Option<(f64, f64)> {
        self.water
            .iter()
            .map(|&(a, b, from)| {
                let (distance, t) = segment_at(p, a, b);
                (distance, from + (b.0 - a.0).hypot(b.1 - a.1) * t)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Whether `p` lies on the road within the zone.
    fn on_road(&self, p: Pt) -> bool {
        self.road
            .iter()
            .any(|&(a, b)| segment_at(p, a, b).0 <= self.road_m)
    }

    /// Whether `p` lies on the road and in the channel at the ford: the banks there are the road's to shape.
    #[must_use]
    pub fn holds(&self, p: Pt) -> bool {
        self.on_road(p)
            && self
                .water_at(p)
                .is_some_and(|(distance, _)| distance <= self.top_half_m)
    }

    /// Whether `p` lies on the road and in the bed of the ford, in the water the road goes through.
    #[must_use]
    pub fn wet(&self, p: Pt) -> bool {
        self.on_road(p)
            && self
                .water_at(p)
                .is_some_and(|(distance, _)| distance <= self.bed_half_m + 1e-6)
    }

    /// The height of the ford's bed at `p`, from the bank top of the reach there.
    #[must_use]
    pub fn floor(&self, levels: &crate::water::levels::Levels, p: Pt) -> Option<f64> {
        let (_, along) = self.water_at(p)?;
        Some(levels.bank_top(&self.reach, along)? - self.depth_m)
    }
}

/// What [`leave_out`] made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeftOut {
    /// The spans of the reaches.
    pub spans: Spans,
    /// The fords.
    pub fords: Vec<FordZone>,
    /// How many times a crossing was cut off at [`CROSSING_REACH_MAX_M`].
    pub capped: usize,
}

/// How deep below the bank top the bed of a ford of a reach of channel depth `depth_m` lies: [`FORD_DEPTH_M`] of
/// water under the surface, or the class's own depth where that is shallower.
#[must_use]
pub fn ford_depth(depth_m: f64) -> f64 {
    depth_m.min(FORD_DEPTH_M + BANK_FREEBOARD_M)
}

/// A road or rail line that may cross water.
struct CrossLine<'a> {
    stretch: &'a Stretch,
    rail: bool,
    trackbed: bool,
}

impl CrossLine<'_> {
    /// Whether the line is a bridge the build makes as something open underneath.
    fn open_bridge(&self) -> bool {
        self.stretch.bridge && !self.closed_bridge()
    }

    /// Whether the line is a part of an OpenStreetMap bridge that closes what is under it.
    fn closed_bridge(&self) -> bool {
        // the pieces of a road cut at a levelled junction carry `/level` too, so the bridge is asked for
        // and a bridge the fit closed is no bridge of the graph any more: its kind still says what it was
        (self.stretch.bridge && self.stretch.id.contains("/level"))
            || matches!(
                self.stretch.bridge_kind,
                Some(BridgeKind::Fill | BridgeKind::Embankment | BridgeKind::Culvert { .. })
            )
    }
}

/// The roads and rails that cross water at the surface: no tunnels, no interrupted trackbed.
fn cross_lines<'a>(
    graph: &'a RoadGraph,
    rails: &'a Rails,
    features: &[Feature],
) -> Vec<CrossLine<'a>> {
    let trackbeds: BTreeSet<i64> = features
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                FeatureKind::Rail {
                    trackbed_only: true,
                    ..
                }
            )
        })
        .map(|f| f.way_id)
        .collect();
    let roads = graph
        .stretches
        .iter()
        .filter(|s| !s.tunnel && !s.family.is_rail())
        .map(|stretch| CrossLine {
            stretch,
            rail: false,
            trackbed: false,
        });
    let tracks = rails
        .stretches
        .iter()
        .filter(|s| !s.tunnel && s.family.is_rail() && !rails.interrupted.contains(&s.id))
        .map(|stretch| CrossLine {
            stretch,
            rail: true,
            trackbed: stretch.path
                || stretch_ways(&stretch.id)
                    .iter()
                    .any(|way| trackbeds.contains(way)),
        });
    roads.chain(tracks).collect()
}

/// A segment of a line in the tree: which line and which of its segments.
type Segment = GeomWithData<Line<[f64; 2]>, (usize, usize)>;

fn segment_tree(lines: &[CrossLine<'_>]) -> RTree<Segment> {
    let segments: Vec<Segment> = lines
        .iter()
        .enumerate()
        .flat_map(|(line, l)| {
            l.stretch
                .points
                .windows(2)
                .enumerate()
                .filter_map(move |(index, pair)| {
                    let &[a, b] = pair else {
                        return None;
                    };
                    let finite = [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite());
                    finite.then(|| Segment::new(Line::new([a.0, a.1], [b.0, b.1]), (line, index)))
                })
        })
        .collect();
    RTree::bulk_load(segments)
}

/// One place where a segment of a line meets a segment of a reach.
struct Hit {
    rail: bool,
    class: WaterClass,
    reach: usize,
    along: f64,
    line: usize,
    at: Pt,
    /// The sides of the reach the ends of the line's segment lie on: left, right.
    sides: (bool, bool),
    angle_deg: f64,
}

/// The hits of the crossings of the lines and the reaches of `net`.
fn hits(net: &FlowNetwork, lines: &[CrossLine<'_>]) -> Vec<Hit> {
    let tree = segment_tree(lines);
    let mut out = Vec::new();
    for (reach_index, reach) in net.reaches.iter().enumerate() {
        let mut met = 0.0_f64;
        for pair in reach.points.windows(2) {
            let &[a, b] = pair else {
                continue;
            };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if !(length.is_finite() && length > 0.0) {
                continue;
            }
            let envelope =
                AABB::from_corners([a.0.min(b.0), a.1.min(b.1)], [a.0.max(b.0), a.1.max(b.1)]);
            let mut near: Vec<(usize, usize)> = tree
                .locate_in_envelope_intersecting(envelope)
                .map(|s| s.data)
                .collect();
            near.sort_unstable();
            for (line, index) in near {
                let Some(crossed) = lines.get(line) else {
                    continue;
                };
                let Some(&[from, to]) = crossed.stretch.points.get(index..index + 2) else {
                    continue;
                };
                let Some(at) = segment_crossing(a, b, from, to) else {
                    continue;
                };
                let side = |p: Pt| {
                    let cross = (b.0 - a.0) * (p.1 - at.1) - (b.1 - a.1) * (p.0 - at.0);
                    cross / length
                };
                let (first, second) = (side(from), side(to));
                let across = (to.0 - from.0).hypot(to.1 - from.1);
                let turn = ((b.0 - a.0) * (to.1 - from.1) - (b.1 - a.1) * (to.0 - from.0)).abs()
                    / (length * across);
                out.push(Hit {
                    rail: crossed.rail,
                    class: reach.class,
                    reach: reach_index,
                    along: met + (at.0 - a.0).hypot(at.1 - a.1),
                    line,
                    at,
                    sides: (
                        first > 1e-6 || second > 1e-6,
                        first < -1e-6 || second < -1e-6,
                    ),
                    angle_deg: turn.clamp(0.0, 1.0).asin().to_degrees(),
                });
            }
            met += length;
        }
    }
    out
}

/// The hits that are one crossing: the same kind of line at the same place.
struct Group {
    /// The hit that stands for the group: the reach of the highest class, the first of them.
    first: Hit,
    lines: BTreeSet<usize>,
    sides: (bool, bool),
}

fn groups(mut hits: Vec<Hit>) -> Vec<Group> {
    hits.sort_by(|a, b| {
        (a.rail, a.class, a.reach)
            .cmp(&(b.rail, b.class, b.reach))
            .then_with(|| a.along.total_cmp(&b.along))
            .then_with(|| a.line.cmp(&b.line))
    });
    let mut out: Vec<Group> = Vec::new();
    // groups by the metre of the map they lie in, so that only the near ones are compared
    let mut cells: BTreeMap<(bool, i64, i64), Vec<usize>> = BTreeMap::new();
    for hit in hits {
        #[expect(clippy::cast_possible_truncation, reason = "a metre of a map position")]
        let cell = (hit.at.0.floor() as i64, hit.at.1.floor() as i64);
        let found = (cell.0 - 1..=cell.0 + 1)
            .flat_map(|x| (cell.1 - 1..=cell.1 + 1).map(move |y| (x, y)))
            .filter_map(|(x, y)| cells.get(&(hit.rail, x, y)))
            .flatten()
            .copied()
            .filter(|&g| {
                out.get(g).is_some_and(|group| {
                    (group.first.at.0 - hit.at.0).hypot(group.first.at.1 - hit.at.1)
                        < SAME_CROSSING_M
                })
            })
            .min();
        if let Some(group) = found.and_then(|g| out.get_mut(g)) {
            group.lines.insert(hit.line);
            group.sides.0 |= hit.sides.0;
            group.sides.1 |= hit.sides.1;
        } else {
            cells
                .entry((hit.rail, cell.0, cell.1))
                .or_default()
                .push(out.len());
            out.push(Group {
                lines: BTreeSet::from([hit.line]),
                sides: hit.sides,
                first: hit,
            });
        }
    }
    out
}

/// Whether `along` metres of `reach` lie in a run of it that OpenStreetMap draws in a culvert.
fn in_culvert_run(reach: &Reach, along: f64) -> bool {
    let length = reach.length_m();
    reach
        .culverts
        .iter()
        .any(|&(from, to)| along >= from * length - 0.5 && along <= to * length + 0.5)
}

/// The crossings of the roads of `graph` and the rails of `rails` with the reaches of `net`, what is made of each,
/// sorted by reach, the place along it and the line.
///
/// `features` are the map's roads, rails and water (the fords' nodes and ways are read from them), `ford_ways` the
/// ids of the road ways tagged `ford` other than `no`.
#[must_use]
pub fn classify(
    graph: &RoadGraph,
    rails: &Rails,
    net: &FlowNetwork,
    features: &[Feature],
    ford_ways: &BTreeSet<i64>,
) -> Vec<WaterCrossing> {
    let _span = tracing::debug_span!("fn.water.classify").entered();
    let lines = cross_lines(graph, rails, features);
    let mut out: Vec<WaterCrossing> = Vec::new();
    // the crossings under an OpenStreetMap bridge the build closes: no ford there
    let mut bridged: BTreeSet<(String, String)> = BTreeSet::new();
    for group in groups(hits(net, &lines)) {
        if !(group.sides.0 && group.sides.1) {
            continue;
        }
        let hit = group.first;
        let Some(reach) = net.reaches.get(hit.reach) else {
            continue;
        };
        if net
            .lakes
            .iter()
            .any(|lake| lake.has_level() && lake.in_water(hit.at))
        {
            continue;
        }
        let members: Vec<&CrossLine<'_>> =
            group.lines.iter().filter_map(|&i| lines.get(i)).collect();
        let open = members.iter().find(|l| l.open_bridge());
        let closed = members.iter().find(|l| l.closed_bridge());
        let Some(named) = open.or(closed).or_else(|| {
            members
                .iter()
                .min_by(|a, b| a.stretch.id.cmp(&b.stretch.id))
        }) else {
            continue;
        };
        let kind = if open.is_some() {
            CrossingKind::Bridge { added: false }
        } else if closed.is_some() || in_culvert_run(reach, hit.along) {
            CrossingKind::Culvert
        } else if reach.class == WaterClass::River {
            if members.iter().all(|l| l.trackbed) {
                continue;
            }
            CrossingKind::Bridge { added: true }
        } else {
            CrossingKind::Culvert
        };
        if open.is_none() && closed.is_some() {
            bridged.insert((reach.id.clone(), named.stretch.id.clone()));
        }
        out.push(WaterCrossing {
            line: named.stretch.id.clone(),
            rail: hit.rail,
            reach: reach.id.clone(),
            at: hit.at,
            along_m: hit.along,
            angle_deg: hit.angle_deg,
            kind,
        });
    }
    out.sort_by(|a, b| {
        a.reach
            .cmp(&b.reach)
            .then_with(|| a.along_m.total_cmp(&b.along_m))
            .then_with(|| a.line.cmp(&b.line))
    });
    mark_fords(&mut out, net, features, ford_ways, &bridged);
    out
}

/// One thing that says "ford": the road way and the water way it names, and where.
struct FordTag {
    road: Option<i64>,
    water: Option<i64>,
    /// A reach and the metres along it, for a tag on the water's own node: it follows the line where it was moved.
    reach: Option<(String, f64)>,
    at: Pt,
}

/// The way of a reach: the head of its id.
fn reach_way(id: &str) -> Option<i64> {
    id.split('#').next()?.parse().ok()
}

fn ford_tags(net: &FlowNetwork, features: &[Feature], ford_ways: &BTreeSet<i64>) -> Vec<FordTag> {
    let (mut tags, only_paths) = node_tags(features);
    tags.extend(water_node_tags(net, &only_paths));
    tags.extend(way_tags(features, ford_ways));
    tags
}

/// The tags of the `ford` nodes on a road, and the places of those that lie on a path only.
fn node_tags(features: &[Feature]) -> (Vec<FordTag>, Vec<Pt>) {
    let mut road_nodes: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    let mut water_nodes: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    let mut path_nodes: BTreeSet<i64> = BTreeSet::new();
    for feature in features {
        let into = match feature.kind {
            FeatureKind::Road { .. } => Some(&mut road_nodes),
            FeatureKind::Waterway { .. } => Some(&mut water_nodes),
            FeatureKind::Path { .. } => {
                path_nodes.extend(feature.nodes.iter().copied());
                None
            }
            _ => None,
        };
        if let Some(into) = into {
            for &node in &feature.nodes {
                into.entry(node).or_default().insert(feature.way_id);
            }
        }
    }
    let mut tags = Vec::new();
    let mut only_paths: Vec<Pt> = Vec::new();
    for feature in features {
        let FeatureKind::WaterPoint {
            kind: WaterStep::Ford,
            ..
        } = feature.kind
        else {
            continue;
        };
        let (Some(&node), Some(&at)) = (feature.nodes.first(), feature.points.first()) else {
            continue;
        };
        let roads = road_nodes.get(&node);
        let waters = water_nodes.get(&node);
        if roads.is_none() && path_nodes.contains(&node) {
            only_paths.push(at);
            continue;
        }
        for &road in roads.into_iter().flatten() {
            match waters {
                Some(waters) => tags.extend(waters.iter().map(|&water| FordTag {
                    road: Some(road),
                    water: Some(water),
                    reach: None,
                    at,
                })),
                None => tags.push(FordTag {
                    road: Some(road),
                    water: None,
                    reach: None,
                    at,
                }),
            }
        }
    }
    (tags, only_paths)
}

/// The tags of the `ford` nodes of the water, on its lines as they are now; `only_paths` are those a path alone fords.
fn water_node_tags(net: &FlowNetwork, only_paths: &[Pt]) -> Vec<FordTag> {
    let mut tags = Vec::new();
    for reach in &net.reaches {
        let length = reach.length_m();
        for &(share, step, _) in &reach.steps {
            let Some(at) = reach.at(share) else {
                continue;
            };
            if step != WaterStep::Ford
                || only_paths
                    .iter()
                    .any(|&p| (p.0 - at.0).hypot(p.1 - at.1) < 1.0)
            {
                continue;
            }
            tags.push(FordTag {
                road: None,
                water: None,
                reach: Some((reach.id.clone(), share * length)),
                at,
            });
        }
    }
    tags
}

/// The tags of the road ways tagged `ford`: where one crosses a water way as OpenStreetMap draws both.
fn way_tags(features: &[Feature], ford_ways: &BTreeSet<i64>) -> Vec<FordTag> {
    way_tags_counted(features, ford_ways).0
}

/// [`way_tags`], and how many pairs of a road and a water segment it compared.
fn way_tags_counted(features: &[Feature], ford_ways: &BTreeSet<i64>) -> (Vec<FordTag>, usize) {
    let mut compared = 0;
    let mut tags = Vec::new();
    if ford_ways.is_empty() {
        return (tags, compared);
    }
    // the segments of the water, so that a road is compared with those near it only
    let waters: Vec<GeomWithData<Line<[f64; 2]>, i64>> = features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Waterway { .. }))
        .flat_map(|f| f.points.windows(2).map(move |pair| (f.way_id, pair)))
        .filter_map(|(way, pair)| match pair {
            &[a, b] if [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) => {
                Some(GeomWithData::new(Line::new([a.0, a.1], [b.0, b.1]), way))
            }
            _ => None,
        })
        .collect();
    let tree = RTree::bulk_load(waters);
    for road in features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Road { .. }) && ford_ways.contains(&f.way_id))
    {
        for pair in road.points.windows(2) {
            let &[a, b] = pair else {
                continue;
            };
            if ![a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
                continue;
            }
            let envelope =
                AABB::from_corners([a.0.min(b.0), a.1.min(b.1)], [a.0.max(b.0), a.1.max(b.1)]);
            for water in tree.locate_in_envelope_intersecting(envelope) {
                let line = water.geom();
                let (c, d) = ((line.from[0], line.from[1]), (line.to[0], line.to[1]));
                compared += 1;
                if let Some(at) = segment_crossing(a, b, c, d) {
                    tags.push(FordTag {
                        road: Some(road.way_id),
                        water: Some(water.data),
                        reach: None,
                        at,
                    });
                }
            }
        }
    }
    (tags, compared)
}

/// Turns the crossing a `ford` tag names into a ford: the one of its two ways, the nearest to the tag. A bridge wins,
/// and a rail never fords.
fn mark_fords(
    crossings: &mut [WaterCrossing],
    net: &FlowNetwork,
    features: &[Feature],
    ford_ways: &BTreeSet<i64>,
    bridged: &BTreeSet<(String, String)>,
) {
    let tags = ford_tags(net, features, ford_ways);
    if tags.is_empty() {
        return;
    }
    let mut by_way: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    let mut by_reach: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, c) in crossings.iter().enumerate() {
        if c.rail {
            continue;
        }
        for way in stretch_ways(&c.line) {
            by_way.entry(way).or_default().push(i);
        }
        by_reach.entry(c.reach.clone()).or_default().push(i);
    }
    let mut fords: BTreeSet<usize> = BTreeSet::new();
    for tag in tags {
        let none = Vec::new();
        let candidates = match (&tag.reach, tag.road) {
            (Some((reach, _)), _) => by_reach.get(reach).unwrap_or(&none),
            (None, Some(road)) => by_way.get(&road).unwrap_or(&none),
            (None, None) => &none,
        };
        // a tag that names both ways is followed wherever they cross now, one that names a single line only near it
        let both = tag.road.is_some() && tag.water.is_some();
        let best = candidates
            .iter()
            .filter_map(|&i| {
                let c = crossings.get(i)?;
                if tag
                    .water
                    .is_some_and(|way| reach_way(&c.reach) != Some(way))
                {
                    return None;
                }
                let apart = match &tag.reach {
                    Some((_, along)) => (c.along_m - along).abs(),
                    None => (c.at.0 - tag.at.0).hypot(c.at.1 - tag.at.1),
                };
                (both || apart <= FORD_MATCH_M).then_some((apart, i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, i)) = best {
            fords.insert(i);
        }
    }
    for i in fords {
        if let Some(c) = crossings.get_mut(i)
            // an OpenStreetMap bridge wins, a closed one too
            && c.kind != (CrossingKind::Bridge { added: false })
            && !bridged.contains(&(c.reach.clone(), c.line.clone()))
        {
            c.kind = CrossingKind::Ford;
        }
    }
}

/// How far `p` lies from the segment `a`–`b`, and the share of the segment where the nearest place is.
fn segment_at(p: Pt, a: Pt, b: Pt) -> (f64, f64) {
    let (foot, t) = crate::railgraph::nearest_on_segment(a, b, p);
    ((p.0 - foot.0).hypot(p.1 - foot.1), t)
}

/// A reach's line with the metres along it of each of its points.
struct Walk {
    points: Vec<Pt>,
    along: Vec<f64>,
}

impl Walk {
    fn of(reach: &Reach) -> Walk {
        let mut along = Vec::with_capacity(reach.points.len());
        let mut met = 0.0;
        let mut before: Option<Pt> = None;
        for &p in &reach.points {
            if let Some(a) = before {
                let step = (p.0 - a.0).hypot(p.1 - a.1);
                met += if step.is_finite() { step } else { 0.0 };
            }
            along.push(met);
            before = Some(p);
        }
        Walk {
            points: reach.points.clone(),
            along,
        }
    }

    fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or(0.0)
    }

    fn at(&self, s: f64) -> Option<Pt> {
        let after = self.along.partition_point(|&a| a <= s);
        let index = after.saturating_sub(1);
        let &a = self.points.get(index)?;
        let (Some(&b), Some(&from), Some(&to)) = (
            self.points.get(index + 1),
            self.along.get(index),
            self.along.get(index + 1),
        ) else {
            return Some(a);
        };
        if to <= from {
            return Some(a);
        }
        let t = ((s - from) / (to - from)).clamp(0.0, 1.0);
        Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
    }
}

/// The reaches that end at each node, with the end (0 the start, 1 the end).
type Joins = BTreeMap<i64, Vec<(usize, usize)>>;

/// The walk along the water from a crossing: every interval of a reach within `limit` of the line `near`.
struct Span<'a> {
    walks: &'a [Walk],
    net: &'a FlowNetwork,
    joins: &'a Joins,
    near: &'a [(Pt, Pt)],
    limit: f64,
    found: Vec<(usize, f64, f64)>,
    capped: bool,
    seen: BTreeSet<(usize, usize)>,
}

impl Span<'_> {
    fn within(&self, p: Pt) -> bool {
        self.near
            .iter()
            .any(|&(a, b)| segment_at(p, a, b).0 <= self.limit)
    }

    /// Walks from `start` metres of the reach `index` in direction `dir` (1 or -1), with `budget` metres left.
    fn walk(&mut self, index: usize, start: f64, dir: f64, budget: f64) {
        let Some(walk) = self.walks.get(index) else {
            return;
        };
        let length = walk.length();
        let mut s = start;
        let mut left = budget;
        let end = loop {
            let next = (s + dir * WALK_STEP_M).clamp(0.0, length);
            let step = (next - s).abs();
            if step < 1e-9 {
                break true;
            }
            if step > left {
                self.capped = true;
                break false;
            }
            if !walk.at(next).is_some_and(|p| self.within(p)) {
                break false;
            }
            left -= step;
            s = next;
        };
        self.found.push((index, start.min(s), start.max(s)));
        if !end {
            return;
        }
        // the water goes on in the reaches that join at this end
        let which = usize::from(dir > 0.0);
        let node = self
            .net
            .reaches
            .get(index)
            .and_then(|r| r.nodes.get(which).copied())
            .unwrap_or(NO_NODE);
        if node == NO_NODE {
            return;
        }
        let joined = self.joins.get(&node).cloned().unwrap_or_default();
        for (other, at_end) in joined {
            if other == index || !self.seen.insert((other, at_end)) {
                continue;
            }
            let other_length = self.walks.get(other).map_or(0.0, Walk::length);
            let (from, way) = if at_end == 0 {
                (0.0, 1.0)
            } else {
                (other_length, -1.0)
            };
            self.walk(other, from, way, left);
        }
    }
}

/// The half width of what the line of a crossing takes: half the road, or half the rail bed.
/// The cosine of the most a road may turn at a node and still go straight on (60 degrees).
const THROUGH_COS: f64 = 0.5;

fn half_width(line: &CrossLine<'_>, tracks: &dyn Fn(&Stretch) -> u8) -> f64 {
    if !line.rail {
        line.stretch.family.width_m() / 2.0
    } else if line.trackbed {
        TRACKBED_PATH_M / 2.0
    } else if tracks(line.stretch) >= 2 {
        RAIL_BED_DOUBLE_M / 2.0
    } else {
        RAIL_BED_SINGLE_M / 2.0
    }
}

/// The lines and the water [`leave_out`] reads: what [`classify`] read, and the measures of the build.
pub struct Crossed<'a> {
    /// The roads [`classify`] read.
    pub graph: &'a RoadGraph,
    /// The railways [`classify`] read.
    pub rails: &'a Rails,
    /// The water.
    pub net: &'a FlowNetwork,
    /// The map's roads, rails and water.
    pub features: &'a [Feature],
    /// How many tracks a rail stretch has.
    pub tracks: &'a dyn Fn(&Stretch) -> u8,
    /// The size of a cell of the terrain, in metres.
    pub cell_m: f64,
}

/// The spans the culverts and the fords of `crossings` take of the reaches (water plan Task 7, ruling 4).
///
/// At a culvert it is the part of the water's line around the crossing that lies within half the road's width (half
/// the rail bed's) plus [`CULVERT_CLEAR_M`] of the line of the road or rail, going on into the reaches that join,
/// and no further than [`CROSSING_REACH_MAX_M`] to each side. A ford takes the part within half the road's width
/// plus a cell of the terrain, which is what the road's footprint reads. The `tunnel=culvert` runs of the reaches
/// are left out whether or not a road crosses them.
///
/// `covered` says that a crossing was bridged later (a dip), so that it takes no span.
#[must_use]
pub fn leave_out(
    crossings: &[WaterCrossing],
    crossed: &Crossed<'_>,
    covered: &dyn Fn(&WaterCrossing) -> bool,
) -> LeftOut {
    let _span = tracing::debug_span!("fn.water.leave_out").entered();
    let index = LineIndex::of(crossed);
    let net = crossed.net;
    let mut out = LeftOut::default();
    for crossing in crossings {
        if !covered(crossing) {
            take(&mut out, crossed, &index, crossing);
        }
    }
    for spans in out.spans.values_mut() {
        join_spans(spans, Some(2.0 * CROSSING_REACH_MAX_M));
    }
    // the runs OpenStreetMap draws in a culvert, however long
    for reach in &net.reaches {
        let length = reach.length_m();
        for &(from, to) in &reach.culverts {
            out.spans
                .entry(reach.id.clone())
                .or_default()
                .push(ReachSpan::left_out(from * length, to * length));
        }
    }
    for spans in out.spans.values_mut() {
        join_spans(spans, None);
    }
    out
}

/// What the walk from a crossing looks up.
struct LineIndex<'a> {
    lines: Vec<CrossLine<'a>>,
    by_id: BTreeMap<(bool, &'a str), usize>,
    at_node: BTreeMap<(bool, i64), Vec<usize>>,
    walks: Vec<Walk>,
    reaches: BTreeMap<&'a str, usize>,
    joins: Joins,
    cell: f64,
}

impl<'a> LineIndex<'a> {
    fn of(crossed: &Crossed<'a>) -> LineIndex<'a> {
        let (net, cell_m) = (crossed.net, crossed.cell_m);
        let lines = cross_lines(crossed.graph, crossed.rails, crossed.features);
        let cell = if cell_m.is_finite() && cell_m > 0.0 {
            cell_m
        } else {
            0.0
        };
        let by_id: BTreeMap<(bool, &str), usize> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| ((l.rail, l.stretch.id.as_str()), i))
            .collect();
        let mut at_node: BTreeMap<(bool, i64), Vec<usize>> = BTreeMap::new();
        for (i, l) in lines.iter().enumerate() {
            for node in [l.stretch.start, l.stretch.end] {
                if node != NO_NODE {
                    at_node.entry((l.rail, node)).or_default().push(i);
                }
            }
        }
        let walks: Vec<Walk> = net.reaches.iter().map(Walk::of).collect();
        let reaches: BTreeMap<&str, usize> = net
            .reaches
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.as_str(), i))
            .collect();
        let mut joins: Joins = BTreeMap::new();
        for (i, reach) in net.reaches.iter().enumerate() {
            for (end, &node) in reach.nodes.iter().enumerate() {
                if node != NO_NODE {
                    joins.entry(node).or_default().push((i, end));
                }
            }
        }
        LineIndex {
            lines,
            by_id,
            at_node,
            walks,
            reaches,
            joins,
            cell,
        }
    }
}

/// The spans (and the ford) of one crossing, added to `out`.
fn take(out: &mut LeftOut, crossed: &Crossed<'_>, index: &LineIndex<'_>, crossing: &WaterCrossing) {
    let LineIndex {
        lines,
        by_id,
        at_node,
        walks,
        reaches,
        joins,
        cell,
    } = index;
    let cell = *cell;
    let kind = match crossing.kind {
        CrossingKind::Culvert => SpanKind::LeftOut,
        CrossingKind::Ford => SpanKind::Ford,
        CrossingKind::Bridge { .. } => return,
    };
    let (Some(&line), Some(&reach_index)) = (
        by_id.get(&(crossing.rail, crossing.line.as_str())),
        reaches.get(crossing.reach.as_str()),
    ) else {
        return;
    };
    let Some(l) = lines.get(line) else {
        return;
    };
    let half = half_width(l, crossed.tracks);
    let limit = half
        + match kind {
            SpanKind::LeftOut => CULVERT_CLEAR_M,
            SpanKind::Ford => cell,
        };
    let clear_m = half + cell;
    // the line of the crossing and, where it lies on or next to an end of the line, the lines that carry the road on
    // from there, as far as the span can reach
    let far = CROSSING_REACH_MAX_M + clear_m + cell;
    let members = crossing_road(lines, at_node, line, crossing.at, clear_m + cell);
    let near: Vec<(Pt, Pt)> = members
        .iter()
        .filter_map(|&i| lines.get(i))
        .flat_map(|m| m.stretch.points.windows(2))
        .filter_map(|pair| match pair {
            &[a, b] => Some((a, b)),
            _ => None,
        })
        .filter(|&(a, b)| segment_at(crossing.at, a, b).0 <= far)
        .collect();
    let mut span = Span {
        walks,
        net: crossed.net,
        joins,
        near: &near,
        limit,
        found: Vec::new(),
        capped: false,
        seen: BTreeSet::from([(reach_index, 0), (reach_index, 1)]),
    };
    span.walk(reach_index, crossing.along_m, 1.0, CROSSING_REACH_MAX_M);
    span.walk(reach_index, crossing.along_m, -1.0, CROSSING_REACH_MAX_M);
    out.capped += usize::from(span.capped);
    let found = span.found;
    for &(index, from_m, to_m) in &found {
        let Some(reach) = crossed.net.reaches.get(index) else {
            continue;
        };
        out.spans
            .entry(reach.id.clone())
            .or_default()
            .push(ReachSpan {
                from_m,
                to_m,
                kind,
                line: near.clone(),
                clear_m,
            });
    }
    if kind == SpanKind::Ford
        && let Some(zone) = ford_zone(crossing, crossed.net, walks, &found, &near, clear_m, cell)
    {
        out.fords.push(zone);
    }
}

/// The line `line` and the lines that carry its road on through an end node at most `next_m` from the crossing `at`:
/// those that go straight on there, and the only other line of the same family at a node, however it bends. A road or
/// path that leaves the node to run beside the water is none of them.
fn crossing_road(
    lines: &[CrossLine<'_>],
    at_node: &BTreeMap<(bool, i64), Vec<usize>>,
    line: usize,
    at: Pt,
    next_m: f64,
) -> BTreeSet<usize> {
    let mut members = BTreeSet::from([line]);
    let Some(l) = lines.get(line) else {
        return members;
    };
    for (node, from_start) in [(l.stretch.start, true), (l.stretch.end, false)] {
        let Some(next) = at_node.get(&(l.rail, node)) else {
            continue;
        };
        let points = &l.stretch.points;
        let Some(&end) = (if from_start {
            points.first()
        } else {
            points.last()
        }) else {
            continue;
        };
        if (end.0 - at.0).hypot(end.1 - at.1) > next_m {
            continue;
        }
        let Some(back) = heading_from(points, from_start, next_m) else {
            continue;
        };
        let others: Vec<usize> = next.iter().copied().filter(|&i| i != line).collect();
        for &i in &others {
            let Some(other) = lines.get(i) else {
                continue;
            };
            let only = others.len() == 1 && other.stretch.family == l.stretch.family;
            let straight = heading_from(&other.stretch.points, other.stretch.start == node, next_m)
                .is_some_and(|out| -(out.0 * back.0 + out.1 * back.1) >= THROUGH_COS);
            if only || straight {
                members.insert(i);
            }
        }
    }
    members
}

/// The unit heading in which a line leaves its first (`from_start`) or last point, read to the first point `reach_m`
/// away, or to its other end.
fn heading_from(points: &[Pt], from_start: bool, reach_m: f64) -> Option<Pt> {
    let mut ordered: Vec<Pt> = points.to_vec();
    if !from_start {
        ordered.reverse();
    }
    let (&first, rest) = ordered.split_first()?;
    let far = rest
        .iter()
        .find(|p| (p.0 - first.0).hypot(p.1 - first.1) >= reach_m)
        .or_else(|| rest.last())?;
    let (dx, dy) = (far.0 - first.0, far.1 - first.1);
    let length = dx.hypot(dy);
    (length > 0.0).then(|| (dx / length, dy / length))
}

fn ford_zone(
    crossing: &WaterCrossing,
    net: &FlowNetwork,
    walks: &[Walk],
    found: &[(usize, f64, f64)],
    near: &[(Pt, Pt)],
    road_m: f64,
    cell: f64,
) -> Option<FordZone> {
    let reach = net.reaches.iter().find(|r| r.id == crossing.reach)?;
    let channel = reach.channel;
    let bed_half = (channel.bed_m / 2.0).max(cell / 2.0);
    let mut water = Vec::new();
    for &(index, from, to) in found {
        // the reach the zone is read on only: its stations are the ones the levels know
        if net.reaches.get(index).map(|r| r.id.as_str()) != Some(crossing.reach.as_str()) {
            continue;
        }
        let Some(walk) = walks.get(index) else {
            continue;
        };
        let mut s = from;
        while s < to {
            let ahead = (s + cell.max(1.0)).min(to);
            if let (Some(a), Some(b)) = (walk.at(s), walk.at(ahead)) {
                water.push((a, b, s));
            }
            s = ahead;
        }
    }
    Some(FordZone {
        line: crossing.line.clone(),
        reach: crossing.reach.clone(),
        at: crossing.at,
        road: near.to_vec(),
        water,
        road_m,
        bed_half_m: bed_half,
        top_half_m: bed_half + channel.depth_m / channel.bank_slope.max(1e-3),
        depth_m: ford_depth(channel.depth_m),
    })
}

/// Joins the spans of one reach that overlap or touch, each kind apart. With `cap_m` a joined span reaches at most
/// that far from where it starts: what crossings beyond it would take stays water.
fn join_spans(spans: &mut Vec<ReachSpan>, cap_m: Option<f64>) {
    spans.retain(|s| s.from_m.is_finite() && s.to_m.is_finite() && s.from_m <= s.to_m);
    spans.sort_by(|a, b| {
        (a.kind == SpanKind::Ford)
            .cmp(&(b.kind == SpanKind::Ford))
            .then_with(|| a.from_m.total_cmp(&b.from_m))
    });
    let mut out: Vec<ReachSpan> = Vec::with_capacity(spans.len());
    // where the spans joined into the last one end before the cap, and the segments it has
    let mut reached = 0.0_f64;
    let mut segments: BTreeSet<[u64; 4]> = BTreeSet::new();
    let bits = |&((ax, ay), (bx, by)): &(Pt, Pt)| [ax, ay, bx, by].map(f64::to_bits);
    for mut next in spans.drain(..) {
        match out.last_mut() {
            Some(last) if last.kind == next.kind && next.from_m <= reached + 0.01 => {
                reached = reached.max(next.to_m);
                let end = cap_m.map_or(f64::INFINITY, |cap| last.from_m + cap);
                if next.from_m > end {
                    continue;
                }
                last.to_m = last.to_m.max(next.to_m.min(end));
                last.clear_m = last.clear_m.max(next.clear_m);
                for segment in next.line {
                    if segments.insert(bits(&segment)) {
                        last.line.push(segment);
                    }
                }
            }
            _ => {
                reached = next.to_m;
                if let Some(cap) = cap_m {
                    next.to_m = next.to_m.min(next.from_m + cap);
                }
                segments = next.line.iter().map(bits).collect();
                out.push(next);
            }
        }
    }
    *spans = out;
}

/// Whether `p` lies where a culvert takes a part of the water: within the clearance of a left-out span of `spans`.
#[must_use]
pub fn at_culvert(spans: &Spans, net: &FlowNetwork, p: Pt) -> bool {
    net.reaches.iter().any(|reach| {
        let Some(taken) = spans.get(&reach.id) else {
            return false;
        };
        let walk = Walk::of(reach);
        taken
            .iter()
            .filter(|span| span.kind == SpanKind::LeftOut)
            .any(|span| {
                let mut s = span.from_m;
                loop {
                    let near = walk
                        .at(s)
                        .is_some_and(|q| (p.0 - q.0).hypot(p.1 - q.1) <= span.clear_m);
                    if near || s >= span.to_m {
                        break near;
                    }
                    s = (s + 1.0).min(span.to_m);
                }
            })
    })
}

/// The fords of `crossings`: [`leave_out`]'s zones, without the spans of the culverts.
#[must_use]
pub fn fords(crossings: &[WaterCrossing], crossed: &Crossed<'_>) -> Vec<FordZone> {
    let _span = tracing::debug_span!("fn.water.fords").entered();
    let index = LineIndex::of(crossed);
    let mut out = LeftOut::default();
    for crossing in crossings.iter().filter(|c| c.kind == CrossingKind::Ford) {
        take(&mut out, crossed, &index, crossing);
    }
    out.fords
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::way_tags_counted;
    use crate::corridor::WaterClass;
    use crate::features::{Feature, FeatureKind, Source, classify};

    fn feature(way_id: i64, kind: FeatureKind, points: Vec<(f64, f64)>) -> Feature {
        Feature {
            id: format!("osm/way/{way_id}/0"),
            way_id,
            source: Source::Osm,
            kind,
            nodes: (0..)
                .take(points.len())
                .map(|n: i64| way_id * 1000 + n)
                .collect(),
            points,
        }
    }

    #[test]
    fn a_ford_way_is_compared_with_the_water_near_it_only() {
        // 50 streams of 100 segments each, 100 m apart, and 50 short fords, each across one of them
        let stream = FeatureKind::Waterway {
            class: WaterClass::Stream,
            width_m: None,
            intermittent: false,
            culvert: false,
            tunnel: false,
        };
        let track = classify(&[("highway".to_string(), "track".to_string())].into()).unwrap();
        let mut features = Vec::new();
        for n in 0..50 {
            let y = f64::from(n) * 100.0;
            let water = (0..=100).map(|k| (f64::from(k) * 10.0, y)).collect();
            features.push(feature(i64::from(n) + 1, stream.clone(), water));
            let road = vec![(505.0, y - 5.0), (505.0, y + 5.0)];
            features.push(feature(i64::from(n) + 101, track.clone(), road));
        }
        let fords: BTreeSet<i64> = (101..151).collect();
        let (tags, compared) = way_tags_counted(&features, &fords);
        assert_eq!(tags.len(), 50);
        assert!(compared <= 200, "{compared} pairs compared");
    }
}
