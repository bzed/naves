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
//! crossing without an OpenStreetMap bridge is an added bridge ([`bridges`](crate::water::bridges)); where none fits,
//! the same spans make a causeway: the road keeps its ground and the water stops beside it.
//!
//! No input makes it panic, and the work of a crossing is bounded by the boxes of the segments near it: the crossings
//! are found through an R-tree of the segments of the lines, and a span reaches no further than
//! [`CROSSING_REACH_MAX_M`] from its crossing.

mod fords;
mod spans;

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
    /// The line goes over the water on a bridge. `added` is a bridge OpenStreetMap does not have: it is built where one fits
    /// ([`bridges`](crate::water::bridges)) and is a causeway where none does.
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

/// How many crossings of one sort of line (roads or railways) there are of each kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct CrossingCounts {
    /// On a bridge of OpenStreetMap whose deck the build laid over the crossing.
    pub bridge: usize,
    /// On a bridge of OpenStreetMap that the build laid no deck for: the water stays open, and nothing carries the line.
    pub no_bridge: usize,
    /// On a bridge Náves added.
    pub added_bridge: usize,
    /// Over a river that asked for a bridge and got none: the line keeps its own ground and the water stops beside it.
    pub causeway: usize,
    /// The water goes under the line.
    pub culvert: usize,
    /// Through the water.
    pub ford: usize,
}

impl CrossingCounts {
    /// The counts of the crossings of the railways (`rail`) or of the roads; `covered` says whether a deck of the line
    /// stands over the crossing.
    #[must_use]
    pub fn of(
        crossings: &[WaterCrossing],
        rail: bool,
        covered: &dyn Fn(&WaterCrossing) -> bool,
    ) -> CrossingCounts {
        let mut counts = CrossingCounts::default();
        for crossing in crossings.iter().filter(|c| c.rail == rail) {
            let of_kind = match crossing.kind {
                CrossingKind::Bridge { added: false } if covered(crossing) => &mut counts.bridge,
                CrossingKind::Bridge { added: false } => &mut counts.no_bridge,
                CrossingKind::Bridge { added: true } if covered(crossing) => {
                    &mut counts.added_bridge
                }
                CrossingKind::Bridge { added: true } => &mut counts.causeway,
                CrossingKind::Culvert => &mut counts.culvert,
                CrossingKind::Ford => &mut counts.ford,
            };
            *of_kind = of_kind.saturating_add(1);
        }
        counts
    }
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

/// The part of a reach, from `from_m` to `to_m` metres along it, that lies in a [`Passage`].
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The id of the reach.
    pub reach: String,
    /// Where it starts, in metres along the reach.
    pub from_m: f64,
    /// Where it ends.
    pub to_m: f64,
}

/// A culvert crossing with the water it takes: what goes through a pipe there ([`crate::water::passages`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    /// The crossing.
    pub crossing: WaterCrossing,
    /// The water that is left out for it, in the reaches around the crossing.
    pub parts: Vec<Part>,
    /// The segments of the line of the road or the track near the crossing.
    pub line: Vec<(Pt, Pt)>,
    /// Half the width of the road or of the bed of the track, in metres.
    pub half_m: f64,
}

/// What [`leave_out`] made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeftOut {
    /// The spans of the reaches.
    pub spans: Spans,
    /// The fords.
    pub fords: Vec<FordZone>,
    /// How many times a crossing was cut off at [`CROSSING_REACH_MAX_M`], or lay past the cap of a chain of crossings.
    pub capped: usize,
    /// The culvert crossings with the water each takes, in the order of the crossings.
    pub passages: Vec<Passage>,
}

use fords::mark_fords;
pub use fords::{FordZone, ford_depth};
pub use spans::{Crossed, fords, leave_out};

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
        closes_water(self.stretch)
    }
}

/// Whether the stretch is a part of an OpenStreetMap bridge that closes what is under it.
pub(super) fn closes_water(stretch: &Stretch) -> bool {
    (stretch.bridge && stretch.id.contains("/level"))
        || matches!(
            stretch.bridge_kind,
            Some(BridgeKind::Fill | BridgeKind::Embankment | BridgeKind::Culvert { .. })
        )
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
        } else if closed.is_some() || reach.in_culvert(hit.along) {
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

/// How far `p` lies from the nearest of the segments `line`, infinite without any.
pub(crate) fn distance_to_line(p: Pt, line: &[(Pt, Pt)]) -> f64 {
    line.iter()
        .map(|&(a, b)| segment_at(p, a, b).0)
        .fold(f64::INFINITY, f64::min)
}

/// How far `p` lies from the segment `a`–`b`, and the share of the segment where the nearest place is.
fn segment_at(p: Pt, a: Pt, b: Pt) -> (f64, f64) {
    let (foot, t) = crate::railgraph::nearest_on_segment(a, b, p);
    ((p.0 - foot.0).hypot(p.1 - foot.1), t)
}
