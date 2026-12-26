// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The road graph: roads cut into stretches from crossing to crossing, and the chains of through roads.
//!
//! Ways are joined through nodes where exactly two of them meet and nothing changes (the single biggest
//! improvement of the fitting spike: a road that OSM stores as twenty ways is one line). A stretch ends at a
//! crossing, a dead end, or where the family, `drivable`, `bridge` or `tunnel` changes.
//!
//! Everything here is independent of the order of the input: stretches are stored in the order of their
//! ids, each in a canonical direction.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::{FRAC_PI_4, PI, TAU};

use crate::bridgekind::{BridgeKind, BridgeWater, LEVEL_MAX_M, straight_room, water_crossings};
use crate::catalog::{Family, LineKind, RoadLook};
use crate::features::{Feature, FeatureKind, Oneway};
use crate::lot::Paving;
use crate::profile::stretch_height_rank;
pub use crate::railgraph::{RailNode, RailPointAt, RailPointKind, rail_points};

/// A road from crossing to crossing.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent tags of the road, as in the feature they come from"
)]
pub struct Stretch {
    /// `<lowest way id>:<start node>-<end node>` as it was when the stretch was built: the stable part of the
    /// identity of everything placed on this stretch. It does not depend on the order of the ways. A clean-up step
    /// that moves an end of the stretch (a merged junction) keeps the id, so it then no longer spells the end
    /// nodes: read them from `start` and `end`, never from the id.
    pub id: String,
    /// The surface.
    pub family: Family,
    /// Whether a vehicle has to be able to drive it.
    pub drivable: bool,
    /// A bridge.
    pub bridge: bool,
    /// A tunnel.
    pub tunnel: bool,
    /// Part of a roundabout (`junction=roundabout` or `circular`); see [`rings`].
    pub roundabout: bool,
    /// The `layer` tag of the way, -5 to 5: of two stretches that cross, the one with the higher layer is
    /// above (see [`over_crossings`]).
    pub layer: i8,
    /// The one-way direction relative to `points` (from the `oneway` tag, or the default of a roundabout and a
    /// motorway). It cuts a stretch where it changes.
    pub oneway: Oneway,
    /// Positions in map metres, from `start` to `end`.
    pub points: Vec<(f64, f64)>,
    /// Node id at the first point. Of the two ends, this is the one with the lower id.
    pub start: i64,
    /// Node id at the last point.
    pub end: i64,
    /// For a stretch that is an OpenStreetMap bridge, what it is built from (see
    /// [`crate::bridgekind::fit_bridges`]); `None` for every other stretch and before the bridges are fitted.
    pub bridge_kind: Option<BridgeKind>,
    /// For an OpenStreetMap bridge built from a model that is shorter than the stretch: how far from the stretch's
    /// stored start the model's first end lies, in metres (decided by [`crate::bridgekind::fit_bridges`]); 0
    /// otherwise.
    pub bridge_offset: f64,
    /// A road tagged `foot=use_sidepath` (any of the ways it is made of): its pedestrians use a path beside it.
    pub use_sidepath: bool,
    /// The metres of the stretch's line whose way is tagged with a paved `surface`. Not one of the attributes that cut a
    /// stretch. A piece cut from a stretch takes the stretch's average share in proportion to its length, not the
    /// surface of the way it happens to lie on: whoever needs the metres inside an area must clip by geometry. A
    /// line that is moved or shortened (a merged junction, a bridge approach, smoothing) keeps its share of its new
    /// length, so the sum over the pieces equals the original only for pure cuts; a line under 1 micrometre long has 0
    /// metres of each.
    pub paved_m: f64,
    /// The metres of the line whose way is tagged with an unpaved `surface` (see [`Stretch::paved_m`]).
    pub unpaved_m: f64,
    /// A hand-made road kept as drawn (`naves:keep=yes`): the network steps must not drop it, merge it in a way
    /// that moves its nodes, smooth it or reroute it. A held run is its own stretch.
    pub held: bool,
    /// `naves:plan=yes`: road planning may improve this stretch although it is held.
    pub plan: bool,
    /// `naves:earthwork=no` turns this off: the ground is not shaped to the stretch (default true).
    pub earthwork: bool,
    /// Tagged `highway=*_link`: the ramp or slip road of the class it is held as (`motorway_link` is a motorway piece,
    /// not a class of its own). The ramp of a levelled crossing may be dropped (see [`drop_levelled_ramps`]).
    pub link: bool,
    /// Tagged `highway=unclassified` (held as the tertiary family) all along: no barriers at a level crossing. Not one
    /// of the attributes that cut a stretch: a tertiary road that goes on as an unclassified one is one stretch, and
    /// that stretch is not unclassified (a level crossing on it keeps its barriers, the higher class wins).
    pub unclassified: bool,
    /// A town street made small (see [`crate::features::small_streets`]): held as the tertiary family,
    /// ranked below a real tertiary road. It is a stretch of its own.
    pub small_street: bool,
    /// Which set of pieces the road is laid with (see [`RoadLook`]). It cuts a stretch where it changes; a road that
    /// goes on with another look is one chain all the same, and its pieces change at a piece boundary.
    pub look: RoadLook,
    /// Tagged `highway=service` all along: a service road. A minor road, which the corridor step may cut out of a
    /// railway's bed (see [`crate::corridor::droppable_stretch`]). Not one of the attributes that cut a stretch: a
    /// residential road that goes on as a service road is one stretch, and that stretch is not a service road.
    pub service: bool,
    /// An abandoned railway (a trackbed): a path on the old line. It keeps the rail's profile limits but ranks below
    /// every road and asks no more clearance than a road. Set by the build's rail stage.
    pub path: bool,
    /// The OpenStreetMap ways the stretch was made of, ascending (two ways are one stretch where they meet at a
    /// plain joint). Empty where it is not known: read the way from the id then (see [`stretch_ways`]).
    pub ways: Vec<i64>,
}

impl Stretch {
    /// The ways the stretch was made of: [`Stretch::ways`], or the ways its id names where that is empty.
    #[must_use]
    pub fn made_of(&self) -> Vec<i64> {
        if self.ways.is_empty() {
            stretch_ways(&self.id)
        } else {
            self.ways.clone()
        }
    }

    /// The metres of the line that no way tags paved or unpaved: the line's length less [`Stretch::paved_m`] and
    /// [`Stretch::unpaved_m`], never below 0 (the sums are made in a different order from the length's, so a fully
    /// tagged stretch can come out about 1e-13 short).
    #[must_use]
    pub fn untagged_m(&self) -> f64 {
        (polyline_length(&self.points) - self.paved_m - self.unpaved_m).max(0.0)
    }

    /// The stretch with its metres paved and unpaved scaled to its line: they were those of a line of `from_m` metres
    /// (the line before it was cut, shortened or moved), so each keeps its share of the length. A line that is
    /// shorter than 1 micrometre before or not a finite length after gets 0 metres of each, never NaN.
    #[must_use]
    pub(crate) fn rescaled(mut self, from_m: f64) -> Stretch {
        self.rescale(from_m);
        self
    }

    /// Turns the stretch around: the ends swap, the points and the one-way direction are reversed.
    pub(crate) fn turn_around(&mut self) {
        std::mem::swap(&mut self.start, &mut self.end);
        self.points.reverse();
        self.oneway = self.oneway.reversed();
    }

    /// [`Stretch::rescaled`] in place.
    pub(crate) fn rescale(&mut self, from_m: f64) {
        let factor = if from_m > EPS_M {
            polyline_length(&self.points) / from_m
        } else {
            0.0
        };
        let factor = if factor.is_finite() && factor >= 0.0 {
            factor
        } else {
            0.0
        };
        self.paved_m *= factor;
        self.unpaved_m *= factor;
    }
}

/// The stretch ids that the stretch of a placed object's slot names: a junction's slot is `<id>|<id>`, and a slot may
/// carry a `/<part>` after an id. What lies before the `/` is the id of a stretch of the graph.
pub fn slot_stretch_ids(slot_stretch: &str) -> impl Iterator<Item = &str> {
    slot_stretch
        .split('|')
        .map(|id| id.split('/').next().unwrap_or(id))
}

/// The ways of all `parts` ([`Stretch::made_of`]), ascending, without repeats: the `ways` of a stretch made from them.
#[must_use]
pub fn union_ways<'a>(parts: impl IntoIterator<Item = &'a Stretch>) -> Vec<i64> {
    let mut ways: Vec<i64> = parts.into_iter().flat_map(Stretch::made_of).collect();
    ways.sort_unstable();
    ways.dedup();
    ways
}

/// A node where stretches meet.
#[derive(Debug, Clone, PartialEq)]
pub struct Crossing {
    /// The node id.
    pub node: i64,
    /// Its position in map metres.
    pub point: (f64, f64),
    /// The stretches that start or end here, by index into [`RoadGraph::stretches`], each once. For a crossing of a
    /// road and a railway (`kinds` is `(Road, Rail)`) the two stretches that cross, the road first: they do not end
    /// here (unless their line does), so a reader that walks the arms of a node must filter by `kinds`. The graphs the
    /// road stages work on never have such an entry (see [`split_rails`]).
    pub stretches: Vec<usize>,
    /// What the stretches here are: `(Road, Road)` for a junction of roads, `(Rail, Rail)` where rails meet: a switch
    /// (three or more stretches) or a degree-2 node where an attribute changes (a trackbed turns active, one track
    /// becomes two; two stretches),
    /// `(Road, Rail)` for a road and a railway that cross. A road and a rail never form a junction.
    pub kinds: (LineKind, LineKind),
}

/// The node of a [`Crossing`] of a road and a railway that share no OpenStreetMap node, or whose node is not known:
/// the crossing lies at the computed intersection.
pub const NO_NODE: i64 = i64::MIN;

/// All stretches and the crossings between them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RoadGraph {
    /// The stretches, in the order of their ids.
    pub stretches: Vec<Stretch>,
    /// The crossings, in the order of their node ids.
    pub crossings: Vec<Crossing>,
}

/// One stretch in a chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainLink {
    /// Index into [`RoadGraph::stretches`].
    pub stretch: usize,
    /// The chain runs through the stretch from its `end` to its `start`.
    pub reversed: bool,
}

/// A through road: stretches that continue each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    /// The stretches in driving order.
    pub links: Vec<ChainLink>,
}

/// What must be equal for two segments to belong to one stretch.
#[derive(Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent tags of the road, as in the feature they come from"
)]
struct Attrs {
    family: Family,
    drivable: bool,
    bridge: bool,
    tunnel: bool,
    roundabout: bool,
    layer: i8,
    held: bool,
    plan: bool,
    earthwork: bool,
    link: bool,
    /// A town street made small: it cuts a stretch from a tertiary road, as its own family did.
    small_street: bool,
    /// The set of pieces: it cuts a stretch, not a chain.
    look: RoadLook,
    /// An abandoned railway (only its trackbed is made): not a road's attribute, cuts a railway from an active line.
    trackbed_only: bool,
    /// The number of tracks of a railway (1 for a road).
    tracks: u8,
}

/// The piece of a way between two consecutive nodes.
struct Seg {
    a: i64,
    b: i64,
    pa: (f64, f64),
    pb: (f64, f64),
    attrs: Attrs,
    way: i64,
    /// Not part of `attrs`: the tags must not cut a stretch.
    use_sidepath: bool,
    /// The direction from `a` to `b`. It cuts a stretch, but is compared through the node (see `through`).
    oneway: Oneway,
    /// Not part of `attrs` either: the surface tag counts metres, it does not cut.
    paving: Option<Paving>,
    /// Tagged `highway=unclassified`. Not part of `attrs`: the tag decides only the barriers at a level crossing and
    /// must not cut a tertiary road that goes on as an unclassified one (see [`Stretch::unclassified`]).
    unclassified: bool,
    /// Tagged `highway=service`. Not part of `attrs` either: a residential road that goes on as a service road is one
    /// stretch (see [`Stretch::service`]).
    service: bool,
}

/// What a way tags besides the attributes that cut a stretch: not one of them makes a stretch of its own.
struct WayFlags {
    /// `foot=use_sidepath`: the way says its pedestrians use a path beside it.
    use_sidepath: bool,
    /// The direction of the way.
    oneway: Oneway,
    /// The surface the way is tagged with, for the metres paved and unpaved.
    paving: Option<Paving>,
    /// Every segment is tagged `highway=unclassified`.
    unclassified: bool,
    /// Every segment is tagged `highway=service`.
    service: bool,
}

impl Seg {
    /// The direction as seen when the segment is walked from `a` to `b` (`forward`) or the other way.
    fn oneway_walked(&self, forward: bool) -> Oneway {
        if forward {
            self.oneway
        } else {
            self.oneway.reversed()
        }
    }

    /// The direction as seen when walking along the segment so that it ends at `node`.
    fn oneway_into(&self, node: i64) -> Oneway {
        if self.b == node {
            self.oneway
        } else {
            self.oneway.reversed()
        }
    }

    /// The direction as seen when walking along the segment so that it starts at `node`.
    fn oneway_from(&self, node: i64) -> Oneway {
        if self.a == node {
            self.oneway
        } else {
            self.oneway.reversed()
        }
    }
}

fn segments(features: &[Feature]) -> Vec<Seg> {
    let mut segs = Vec::new();
    for feature in features {
        if let FeatureKind::Rail {
            set,
            trackbed_only,
            bridge,
            tunnel,
            layer,
            tracks,
            ..
        } = feature.kind
        {
            // a line of rails: no `highway` attribute but the ones that make it another stretch
            let attrs = Attrs {
                family: set,
                drivable: false,
                bridge,
                tunnel,
                roundabout: false,
                layer,
                held: false,
                plan: false,
                earthwork: true,
                link: false,
                small_street: false,
                look: RoadLook::Own,
                trackbed_only,
                tracks,
            };
            push_segments(
                &mut segs,
                feature,
                attrs,
                &WayFlags {
                    use_sidepath: false,
                    oneway: Oneway::default(),
                    paving: None,
                    unclassified: false,
                    service: false,
                },
            );
            continue;
        }
        let FeatureKind::Road {
            family,
            drivable,
            bridge,
            tunnel,
            roundabout,
            layer,
            use_sidepath,
            oneway,
            paving,
            held,
            plan,
            earthwork,
            link,
            unclassified,
            small_street,
            look,
            service,
        } = feature.kind
        else {
            continue;
        };
        let attrs = Attrs {
            family,
            drivable,
            bridge,
            tunnel,
            roundabout,
            layer,
            held,
            plan,
            earthwork,
            link,
            small_street,
            look,
            trackbed_only: false,
            tracks: 1,
        };
        push_segments(
            &mut segs,
            feature,
            attrs,
            &WayFlags {
                use_sidepath,
                oneway,
                paving,
                unclassified,
                service,
            },
        );
    }
    segs
}

/// The segments of `feature`, with the attributes of its stretch and the flags of its way.
fn push_segments(segs: &mut Vec<Seg>, feature: &Feature, attrs: Attrs, flags: &WayFlags) {
    let pairs = feature.nodes.iter().zip(&feature.points);
    for ((&a, &pa), (&b, &pb)) in pairs.clone().zip(pairs.skip(1)) {
        if a != b {
            segs.push(Seg {
                a,
                b,
                pa,
                pb,
                attrs,
                way: feature.way_id,
                use_sidepath: flags.use_sidepath,
                oneway: flags.oneway,
                paving: flags.paving,
                unclassified: flags.unclassified,
                service: flags.service,
            });
        }
    }
}

/// A stretch as the walk finds it, before it gets its canonical form.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the flags of the way, each from a tag of its own"
)]
struct Walked {
    nodes: Vec<i64>,
    points: Vec<(f64, f64)>,
    attrs: Attrs,
    way: i64,
    /// Every way the segments come from, ascending.
    ways: Vec<i64>,
    use_sidepath: bool,
    /// Relative to the walked order of `points`.
    oneway: Oneway,
    /// The metres of its segments whose way is tagged paved and unpaved.
    paved_m: f64,
    unpaved_m: f64,
    /// Every segment is tagged `highway=unclassified`.
    unclassified: bool,
    /// Every segment is tagged `highway=service`.
    service: bool,
    /// Every node on it is a plain joint: nothing marks where it starts.
    ring: bool,
}

/// Cuts the roads among `features` into stretches and finds their crossings. Paths are not roads.
#[must_use]
pub fn build_graph(features: &[Feature]) -> RoadGraph {
    let segs = segments(features);
    // a road and a railway never meet in a junction: the nodes are counted for each kind of line apart
    let mut incident: BTreeMap<(LineKind, i64), Vec<usize>> = BTreeMap::new();
    for (i, s) in segs.iter().enumerate() {
        let kind = s.attrs.family.line_kind();
        incident.entry((kind, s.a)).or_default().push(i);
        incident.entry((kind, s.b)).or_default().push(i);
    }
    // a node is a joint when exactly two segments with the same attributes meet there
    let joint = |kind: LineKind, node: i64| match incident.get(&(kind, node)).map(Vec::as_slice) {
        Some(&[x, y]) => match (segs.get(x), segs.get(y)) {
            (Some(sx), Some(sy)) => {
                sx.attrs == sy.attrs && sx.oneway_into(node) == sy.oneway_from(node)
            }
            _ => false,
        },
        _ => false,
    };
    let other = |kind: LineKind, node: i64, current: usize| {
        incident
            .get(&(kind, node))
            .and_then(|v| v.iter().copied().find(|&i| i != current))
    };
    let mut visited = vec![false; segs.len()];
    let mut walked = Vec::new();
    // stretches that start at a break first, then the rings that have none
    for pass in 0..2 {
        for s in 0..segs.len() {
            let Some(seg) = segs.get(s) else { continue };
            let kind = seg.attrs.family.line_kind();
            let starts_at_break = !joint(kind, seg.a) || !joint(kind, seg.b);
            if visited.get(s).copied().unwrap_or(true) || (pass == 0 && !starts_at_break) {
                continue;
            }
            walked.push(walk(s, &segs, &mut visited, &joint, &other));
        }
    }
    let mut stretches: Vec<Stretch> = walked.into_iter().filter_map(canonical).collect();
    stretches.sort_by(|a, b| {
        a.id.cmp(&b.id).then_with(|| {
            let key = |s: &Stretch| s.points.first().copied().unwrap_or_default();
            key(a)
                .0
                .total_cmp(&key(b).0)
                .then(key(a).1.total_cmp(&key(b).1))
        })
    });
    // the same id twice (two loops from one way at one node): number them
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for s in &mut stretches {
        let n = seen.entry(s.id.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            s.id = format!("{}#{n}", s.id);
        }
    }
    let mut crossings = crossings(&stretches);
    // the node ids of the shared vertices of a road and a railway: the stretches do not keep the ids of their inner nodes
    let mut nodes: BTreeMap<(LineKind, (u64, u64)), i64> = BTreeMap::new();
    for seg in &segs {
        for (node, p) in [(seg.a, seg.pa), (seg.b, seg.pb)] {
            nodes.insert((seg.attrs.family.line_kind(), point_key(p)), node);
        }
    }
    let known = |p: (f64, f64)| {
        let key = point_key(p);
        match (
            nodes.get(&(LineKind::Road, key)),
            nodes.get(&(LineKind::Rail, key)),
        ) {
            (Some(a), Some(b)) if a == b => *a,
            _ => NO_NODE,
        }
    };
    crossings.extend(road_rail_crossings(&stretches).into_iter().map(|mut c| {
        if c.node == NO_NODE {
            c.node = known(c.point);
        }
        c
    }));
    RoadGraph {
        stretches,
        crossings,
    }
}

/// The bits of a point, to find a vertex that two lines share.
fn point_key(p: (f64, f64)) -> (u64, u64) {
    (p.0.to_bits(), p.1.to_bits())
}

/// The railways put aside by [`split_rails`]: their stretches, and the OpenStreetMap nodes that a road and a railway
/// shared when the graph was built, which the stretches do not keep (they spell only their end nodes).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rails {
    /// The rail stretches, in the order of their ids.
    pub stretches: Vec<Stretch>,
    /// The position and node id of each vertex a road and a railway shared when the graph was built (the node of a
    /// build-time [`Crossing`] of kinds `(Road, Rail)` that has one). [`join_rails`] gives a crossing at that vertex its
    /// node again. The corridor step puts a position on the crossing of the two moved lines ([`Rails::reanchor_shared`]),
    /// so that the vertex is found again where the lines cross now.
    pub shared: Vec<((f64, f64), i64)>,
    /// The line of a stretch as OpenStreetMap has it, by the id of the stretch, for each stretch whose line the rail
    /// stage moved (the widening of tight curves). [`join_rails`] drops a crossing that the moved line makes with a road
    /// the OpenStreetMap line does not cross ([`false_rail_crossings`]).
    pub osm_lines: BTreeMap<String, Vec<(f64, f64)>>,
    /// The line of a road stretch as it was drawn, by the id of the stretch, for each road a later step moved (the corridor
    /// step). Whether a road and a railway cross on the map is asked of this line, not of the moved one.
    pub drawn_roads: BTreeMap<String, Vec<(f64, f64)>>,
    /// The ids of the stretches that are the interrupted part of an abandoned railway (a trackbed cut out where it stands
    /// in water or would need a large cut or fill), as opposed to a bridge of OpenStreetMap. Set by the build after
    /// [`rails_with_bridge_spans`].
    pub interrupted: BTreeSet<String>,
}

/// The roads of `graph` and its railways apart: a graph of the stretches that are roads, with the crossings among
/// them, and the [`Rails`]. Every stage of the road network that is not made for railways runs on the first (see
/// [`join_rails`] for putting them back).
#[must_use]
pub fn split_rails(graph: &RoadGraph) -> (RoadGraph, Rails) {
    let (rails, roads): (Vec<Stretch>, Vec<Stretch>) = graph
        .stretches
        .iter()
        .cloned()
        .partition(|s| s.family.line_kind() == LineKind::Rail);
    let crossings = crossings(&roads);
    let shared = graph
        .crossings
        .iter()
        .filter(|c| c.kinds == (LineKind::Road, LineKind::Rail) && c.node != NO_NODE)
        .map(|c| (c.point, c.node))
        .collect();
    (
        RoadGraph {
            stretches: roads,
            crossings,
        },
        Rails {
            stretches: rails,
            shared,
            osm_lines: BTreeMap::new(),
            drawn_roads: BTreeMap::new(),
            interrupted: BTreeSet::new(),
        },
    )
}

/// A place where a rail line that was moved (widened) crosses a road, but the OpenStreetMap lines of the two do not
/// cross there: the road runs beside the rail, and the moved line cut into it.
#[derive(Debug, Clone, PartialEq)]
pub struct FalseCrossing {
    /// Where the moved line crosses the road, in map metres.
    pub at: (f64, f64),
    /// The id of the road stretch.
    pub road: String,
    /// The id of the rail stretch.
    pub rail: String,
}

/// How far from a rail stretch's own line an OpenStreetMap crossing still counts as one of that stretch (a part of the
/// stretch has the crossings that lie near it), in metres: more than the widening ever moves a line.
const OSM_CROSSING_NEAR_M: f64 = 30.0;

/// The places where the lines `first` and `second` cross or touch, each once, in the order along `first`.
#[must_use]
pub fn lines_cross_at(first: &[(f64, f64)], second: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut places: Vec<((f64, f64), f64)> = Vec::new();
    for (pt, along) in segment_touches(first, second) {
        if !places
            .iter()
            .any(|(q, _)| polyline_length(&[*q, pt]) < 0.01)
        {
            places.push((pt, along));
        }
    }
    places.sort_by(|a, b| a.1.total_cmp(&b.1));
    places.into_iter().map(|(p, _)| p).collect()
}

/// The distance from `at` to the line `points`.
pub(crate) fn distance_to_line(points: &[(f64, f64)], at: (f64, f64)) -> f64 {
    points
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] => Some(crate::railgraph::nearest_on_segment(*a, *b, at).0),
            _ => None,
        })
        .map(|foot| (foot.0 - at.0).hypot(foot.1 - at.1))
        .fold(f64::INFINITY, f64::min)
}

/// The line of the road `stretch` as it was drawn: its own, or that of the stretch it was cut from (`<id>/bridge0`), else
/// the line it has.
fn line_as_drawn<'a>(
    stretch: &'a Stretch,
    drawn: &'a BTreeMap<String, Vec<(f64, f64)>>,
) -> &'a [(f64, f64)] {
    let mut id = stretch.id.as_str();
    loop {
        if let Some(line) = drawn.get(id) {
            return line;
        }
        let Some((up, _)) = id.rsplit_once('/') else {
            return &stretch.points;
        };
        id = up;
    }
}

/// Which of `crossings` (road, rail pairs, as [`road_rail_crossings`] makes them) are false: crossings of a road with a rail
/// stretch that has an OpenStreetMap line in `osm_lines` (it was moved), where the moved line crosses the road more often
/// than the road as drawn (`drawn_roads`, else its own line) crosses the OpenStreetMap line near the stretch. The crossings that lie nearest to a crossing of the OpenStreetMap
/// line are the real ones (as many as it has); the rest are false. A crossing at a shared node is never false. No
/// distance decides: an oblique real crossing that the move shifted along the road stays.
fn false_flags(
    stretches: &[Stretch],
    crossings: &[Crossing],
    osm_lines: &BTreeMap<String, Vec<(f64, f64)>>,
    drawn_roads: &BTreeMap<String, Vec<(f64, f64)>>,
) -> Vec<bool> {
    let mut flags = vec![false; crossings.len()];
    // the crossings of each (road, rail) pair, by their place in `crossings`
    let mut pairs: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (k, c) in crossings.iter().enumerate() {
        if c.node == NO_NODE
            && c.kinds == (LineKind::Road, LineKind::Rail)
            && let [road, rail] = c.stretches[..]
        {
            pairs.entry((road, rail)).or_default().push(k);
        }
    }
    for ((road, rail), places) in pairs {
        let (Some(road), Some(rail)) = (stretches.get(road), stretches.get(rail)) else {
            continue;
        };
        let Some(osm) = osm_lines.get(&rail.id) else {
            continue;
        };
        let real: Vec<(f64, f64)> = lines_cross_at(line_as_drawn(road, drawn_roads), osm)
            .into_iter()
            .filter(|p| distance_to_line(&rail.points, *p) <= OSM_CROSSING_NEAR_M)
            .collect();
        if places.len() <= real.len() {
            continue;
        }
        // the crossings nearest to a real one are kept, as many as there are real ones
        let mut by_distance: Vec<(f64, usize)> = places
            .iter()
            .filter_map(|&k| {
                let at = crossings.get(k)?.point;
                let d = real
                    .iter()
                    .map(|p| polyline_length(&[*p, at]))
                    .fold(f64::INFINITY, f64::min);
                Some((d, k))
            })
            .collect();
        by_distance.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for &(_, k) in by_distance.iter().skip(real.len()) {
            if let Some(flag) = flags.get_mut(k) {
                *flag = true;
            }
        }
    }
    flags
}

/// The false crossings of the road lines of `roads` with the moved lines of `rails` (see [`FalseCrossing`]), in the
/// order of the crossings of [`join_rails`].
#[must_use]
pub fn false_rail_crossings(roads: &RoadGraph, rails: &Rails) -> Vec<FalseCrossing> {
    let mut stretches: Vec<Stretch> = roads
        .stretches
        .iter()
        .chain(&rails.stretches)
        .cloned()
        .collect();
    stretches.sort_by(|a, b| a.id.cmp(&b.id));
    let found = shared_nodes(road_rail_crossings(&stretches), rails);
    let flags = false_flags(&stretches, &found, &rails.osm_lines, &rails.drawn_roads);
    found
        .iter()
        .zip(flags)
        .filter(|(_, f)| *f)
        .filter_map(|(c, _)| {
            let [road, rail] = c.stretches[..] else {
                return None;
            };
            Some(FalseCrossing {
                at: c.point,
                road: stretches.get(road)?.id.clone(),
                rail: stretches.get(rail)?.id.clone(),
            })
        })
        .collect()
}

/// How far from where a shared node stood the crossing of its two lines is still looked for, in metres (spec 5.4, plan
/// Task 13): a crossing is held ten metres either side on both its lines ([`crate::reroute::PLAN_CROSSING_END_M`]), and the
/// lines beyond that hold are what a move shifts.
pub const SHARED_SEARCH_M: f64 = 12.0;

/// How close a line must come to the place a shared node stood to be one of the node's own two lines, in metres: the node is
/// a vertex both of them have, so a centimetre is generous (the same tolerance that gives a crossing its node again).
pub const SHARED_NODE_M: f64 = 0.01;

impl Rails {
    /// Puts every shared node where its own road and its own railway cross as they are now (spec 5.4, plan Task 13), after
    /// the corridor step moved the lines around it.
    ///
    /// `roads` are the road stretches as the step left them, `drawn` the same stretches as they were drawn. A node's two lines
    /// are the road of `drawn` and the railway whose line of OpenStreetMap ([`Rails::osm_lines`], which the widening fills)
    /// pass through the place the node stood ([`SHARED_NODE_M`]); only that one pair is searched for a crossing, so a node
    /// cannot be carried to the crossing of a parallel line. A node whose two lines are not found crossing within
    /// [`SHARED_SEARCH_M`] of where it stood keeps its place, and how many did is told once. The number of nodes that kept
    /// their place is returned.
    pub fn reanchor_shared(&mut self, roads: &[Stretch], drawn: &[Stretch]) -> usize {
        if self.shared.is_empty() {
            return 0;
        }
        // the line of OpenStreetMap of every railway: the widening moves a rail stretch off the line it is drawn on
        let rail_lines: Vec<&[(f64, f64)]> = self
            .stretches
            .iter()
            .map(|stretch| {
                self.osm_lines
                    .get(&stretch.id)
                    .map_or(stretch.points.as_slice(), Vec::as_slice)
            })
            .collect();
        let road_bounds: Vec<LineBounds> = drawn.iter().map(line_bounds).collect();
        let mut found: Vec<(f64, f64)> = Vec::with_capacity(self.shared.len());
        let mut kept = 0_usize;
        for (point, _) in &self.shared {
            let at = node_crossing(
                &self.stretches,
                &rail_lines,
                drawn,
                &road_bounds,
                roads,
                *point,
            );
            if let Some(at) = at {
                found.push(at);
            } else {
                kept = kept.saturating_add(1);
                found.push(*point);
            }
        }
        for ((point, _), at) in self.shared.iter_mut().zip(found) {
            *point = at;
        }
        if kept > 0 {
            tracing::warn!(
                "{kept} shared node(s) of a road and a railway have no crossing of their own two lines within {SHARED_SEARCH_M} m: they keep the position they stood at"
            );
        }
        kept
    }
}

/// The place where `road` and `rail` cross within [`SHARED_SEARCH_M`] of `was`, along both lines and in a straight line;
/// the nearer one where they cross twice.
fn crossing_near(road: &Stretch, rail: &Stretch, was: (f64, f64)) -> Option<(f64, f64)> {
    let along = |s: &Stretch, at: (f64, f64)| {
        (crate::rail::along_line(&s.points, at) - crate::rail::along_line(&s.points, was)).abs()
    };
    lines_cross_at(&road.points, &rail.points)
        .into_iter()
        .filter(|&at| {
            polyline_length(&[was, at]) <= SHARED_SEARCH_M
                && along(rail, at) <= SHARED_SEARCH_M
                && along(road, at) <= SHARED_SEARCH_M
        })
        .min_by(|a, b| polyline_length(&[was, *a]).total_cmp(&polyline_length(&[was, *b])))
}

/// Where the two lines that share the node standing at `was` cross now: the one road of `drawn` and the one railway of
/// `rails` whose lines pass through `was` (a centimetre, [`SHARED_NODE_M`]), searched for a crossing within
/// [`SHARED_SEARCH_M`]. `roads` are those roads as the step left them, by id. `None` where no line of either kind runs
/// through `was`, so that the node's own two cannot be told, or where its own two no longer cross that near it.
fn node_crossing(
    rails: &[Stretch],
    rail_lines: &[&[(f64, f64)]],
    drawn: &[Stretch],
    drawn_bounds: &[LineBounds],
    roads: &[Stretch],
    was: (f64, f64),
) -> Option<(f64, f64)> {
    // the railway whose line of OpenStreetMap passes through the place the node stood
    let rail = rails
        .iter()
        .zip(rail_lines)
        .find(|(_, line)| distance_to_line(line, was) <= SHARED_NODE_M)?
        .0;
    // the road whose line passes through it, as it was drawn, and the same road as the step left it
    let road = drawn
        .iter()
        .zip(drawn_bounds)
        .find(|(stretch, box_of)| {
            box_of.0 <= was.0 + SHARED_NODE_M
                && was.0 - SHARED_NODE_M <= box_of.2
                && box_of.1 <= was.1 + SHARED_NODE_M
                && was.1 - SHARED_NODE_M <= box_of.3
                && distance_to_line(&stretch.points, was) <= SHARED_NODE_M
        })?
        .0;
    let road = roads.iter().find(|moved| moved.id == road.id)?;
    crossing_near(road, rail, was)
}

/// `found` with the node of a vertex that a road and a rail shared when the graph was built.
fn shared_nodes(found: Vec<Crossing>, rails: &Rails) -> Vec<Crossing> {
    found
        .into_iter()
        .map(|mut c| {
            if c.node == NO_NODE
                && let Some(&(_, node)) = rails
                    .shared
                    .iter()
                    .find(|(p, _)| polyline_length(&[*p, c.point]) < 0.01)
            {
                c.node = node;
            }
            c
        })
        .collect()
}

/// The graph of `roads` with the `rails` among its stretches again, in the order of their ids, and its crossings:
/// the junctions of the roads, the switches of the rails and the places where a road and a railway cross. A crossing at
/// a vertex of a rail that a road and the rail shared when the graph was built has that node again; the rail does not
/// move, so the vertex is found by its position (within 1 cm).
#[must_use]
pub fn join_rails(roads: &RoadGraph, rails: &Rails) -> RoadGraph {
    let mut stretches: Vec<Stretch> = roads
        .stretches
        .iter()
        .chain(&rails.stretches)
        .cloned()
        .collect();
    stretches.sort_by(|a, b| a.id.cmp(&b.id));
    let mut crossings = crossings(&stretches);
    let found = shared_nodes(road_rail_crossings(&stretches), rails);
    let flags = false_flags(&stretches, &found, &rails.osm_lines, &rails.drawn_roads);
    // a crossing that only the moved line of the rail makes is no crossing (see `false_rail_crossings`)
    crossings.extend(
        found
            .into_iter()
            .zip(flags)
            .filter(|(_, f)| !*f)
            .map(|(c, _)| c),
    );
    RoadGraph {
        stretches,
        crossings,
    }
}

/// The bounds of a line: least x, least y, greatest x, greatest y.
type LineBounds = (f64, f64, f64, f64);

/// The bounds of the line of `stretch`.
fn line_bounds(stretch: &Stretch) -> LineBounds {
    stretch
        .points
        .iter()
        .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| {
            (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
        })
}

/// Where a road and a railway among `stretches` cross: at a vertex they share (the node is the stretch's end node when
/// the vertex is the end of one of them, otherwise [`NO_NODE`]) or at the point where their lines intersect. One
/// [`Crossing`] with `kinds` `(Road, Rail)` for each place, in the order of the road, the rail and the place along the
/// road; `stretches` are the road and the rail.
#[must_use]
pub fn road_rail_crossings(stretches: &[Stretch]) -> Vec<Crossing> {
    // the rails and their bounds once: a graph without a railway (every road-only build) is done here
    let rails: Vec<(usize, &Stretch, LineBounds)> = stretches
        .iter()
        .enumerate()
        .filter(|(_, s)| s.family.line_kind() == LineKind::Rail)
        .map(|(j, s)| (j, s, line_bounds(s)))
        .collect();
    let mut found = Vec::new();
    if rails.is_empty() {
        return found;
    }
    for (i, road) in stretches.iter().enumerate() {
        if road.family.line_kind() != LineKind::Road {
            continue;
        }
        let rb = line_bounds(road);
        for &(j, rail, tb) in &rails {
            if rb.0 > tb.2 || tb.0 > rb.2 || rb.1 > tb.3 || tb.1 > rb.3 {
                continue;
            }
            let mut places: Vec<((f64, f64), f64)> = Vec::new();
            for (pt, along) in segment_touches(&road.points, &rail.points) {
                // the same place found from two neighbouring segments
                if !places
                    .iter()
                    .any(|(q, _)| polyline_length(&[*q, pt]) < 0.01)
                {
                    places.push((pt, along));
                }
            }
            places.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (point, _) in places {
                let end_node = |s: &Stretch| {
                    (s.points.first() == Some(&point))
                        .then_some(s.start)
                        .or_else(|| (s.points.last() == Some(&point)).then_some(s.end))
                };
                let node = match (end_node(road), end_node(rail)) {
                    (Some(a), Some(b)) if a == b => a,
                    _ => NO_NODE,
                };
                found.push(Crossing {
                    node,
                    point,
                    stretches: vec![i, j],
                    kinds: (LineKind::Road, LineKind::Rail),
                });
            }
        }
    }
    found
}

/// The points where the lines `first` and `second` touch or cross, each with the distance along `first`. A vertex that
/// both lines have is that vertex exactly; two segments that run along each other have no point.
#[expect(
    clippy::many_single_char_names,
    reason = "the names of the two segments and their intersection, as in the textbook formula"
)]
fn segment_touches(first: &[(f64, f64)], second: &[(f64, f64)]) -> Vec<((f64, f64), f64)> {
    let mut found = Vec::new();
    let mut run = 0.0;
    for pair in first.windows(2) {
        let [a, b] = pair else { continue };
        let length = polyline_length(&[*a, *b]);
        for other in second.windows(2) {
            let [c, d] = other else { continue };
            let shared = [*a, *b]
                .into_iter()
                .find(|p| p == c || p == d)
                .or_else(|| [*c, *d].into_iter().find(|p| p == a || p == b));
            if let Some(p) = shared {
                found.push((p, run + polyline_length(&[*a, p])));
                continue;
            }
            let dir = (b.0 - a.0, b.1 - a.1);
            let o_dir = (d.0 - c.0, d.1 - c.1);
            let denom = dir.0 * o_dir.1 - dir.1 * o_dir.0;
            if denom.abs() <= 1e-12 {
                continue;
            }
            let gap = (c.0 - a.0, c.1 - a.1);
            let t = (gap.0 * o_dir.1 - gap.1 * o_dir.0) / denom;
            let u = (gap.0 * dir.1 - gap.1 * dir.0) / denom;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                found.push(((a.0 + t * dir.0, a.1 + t * dir.1), run + t * length));
            }
        }
        run += length;
    }
    found
}

/// The stretch through segment `s`, extended in both directions up to the next break.
fn walk(
    s: usize,
    segs: &[Seg],
    visited: &mut [bool],
    joint: &impl Fn(LineKind, i64) -> bool,
    other: &impl Fn(LineKind, i64, usize) -> Option<usize>,
) -> Walked {
    let kind = segs
        .get(s)
        .map_or(LineKind::Road, |x| x.attrs.family.line_kind());
    if let Some(v) = visited.get_mut(s) {
        *v = true;
    }
    // (segment, walked from a to b)
    let mut seq: VecDeque<(usize, bool)> = VecDeque::from([(s, true)]);
    let mut ring = false;
    let first = segs.get(s);
    let mut node = first.map_or(0, |x| x.b);
    let mut current = s;
    while joint(kind, node) {
        let Some(next) = other(kind, node, current) else {
            break;
        };
        if next == s {
            ring = true;
            break;
        }
        if visited.get(next).copied().unwrap_or(true) {
            break;
        }
        if let Some(v) = visited.get_mut(next) {
            *v = true;
        }
        let Some(n) = segs.get(next) else { break };
        let forward = n.a == node;
        seq.push_back((next, forward));
        node = if forward { n.b } else { n.a };
        current = next;
    }
    if !ring {
        node = first.map_or(0, |x| x.a);
        current = s;
        while joint(kind, node) {
            let Some(next) = other(kind, node, current) else {
                break;
            };
            if visited.get(next).copied().unwrap_or(true) {
                break;
            }
            if let Some(v) = visited.get_mut(next) {
                *v = true;
            }
            let Some(n) = segs.get(next) else { break };
            // walked so that it ends at `node`
            let forward = n.b == node;
            seq.push_front((next, forward));
            node = if forward { n.a } else { n.b };
            current = next;
        }
    }
    assemble(&seq, segs, ring)
}

/// The walked segments `seq` (segment, walked from `a` to `b`) as one stretch.
fn assemble(seq: &VecDeque<(usize, bool)>, segs: &[Seg], ring: bool) -> Walked {
    let first = seq.front().and_then(|&(i, _)| segs.get(i));
    let mut nodes = Vec::new();
    let mut points = Vec::new();
    let mut way = i64::MAX;
    let mut ways: Vec<i64> = Vec::new();
    let (mut paved_m, mut unpaved_m) = (0.0, 0.0);
    let attrs = first.map(|x| x.attrs);
    let oneway = seq
        .front()
        .and_then(|&(i, forward)| segs.get(i).map(|x| x.oneway_walked(forward)))
        .unwrap_or_default();
    for &(i, forward) in seq {
        let Some(seg) = segs.get(i) else { continue };
        way = way.min(seg.way);
        ways.push(seg.way);
        let length = polyline_length(&[seg.pa, seg.pb]);
        match seg.paving {
            Some(Paving::Paved) => paved_m += length,
            Some(Paving::Unpaved) => unpaved_m += length,
            None => {}
        }
        let (na, pa, nb, pb) = if forward {
            (seg.a, seg.pa, seg.b, seg.pb)
        } else {
            (seg.b, seg.pb, seg.a, seg.pa)
        };
        if nodes.is_empty() {
            nodes.push(na);
            points.push(pa);
        }
        nodes.push(nb);
        points.push(pb);
    }
    Walked {
        nodes,
        points,
        attrs: attrs.unwrap_or(Attrs {
            family: Family::Asf3,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            small_street: false,
            look: RoadLook::Own,
            trackbed_only: false,
            tracks: 1,
        }),
        way,
        ways: {
            ways.sort_unstable();
            ways.dedup();
            ways
        },
        oneway,
        use_sidepath: seq
            .iter()
            .any(|&(i, _)| segs.get(i).is_some_and(|x| x.use_sidepath)),
        paved_m,
        unpaved_m,
        unclassified: !seq.is_empty()
            && seq
                .iter()
                .all(|&(i, _)| segs.get(i).is_some_and(|x| x.unclassified)),
        service: !seq.is_empty()
            && seq
                .iter()
                .all(|&(i, _)| segs.get(i).is_some_and(|x| x.service)),
        ring,
    }
}

/// The stretch in its canonical direction and, for a ring, starting at its lowest node.
fn canonical(mut w: Walked) -> Option<Stretch> {
    if w.nodes.len() < 2 {
        return None;
    }
    if w.ring && w.nodes.len() >= 3 {
        // rotate the closed loop so that it starts at the lowest node
        w.nodes.pop();
        w.points.pop();
        let at = w
            .nodes
            .iter()
            .enumerate()
            .min_by_key(|&(_, n)| *n)
            .map_or(0, |(i, _)| i);
        w.nodes.rotate_left(at);
        w.points.rotate_left(at);
        w.nodes.extend(w.nodes.first().copied());
        w.points.extend(w.points.first().copied());
    }
    let (start, end) = (*w.nodes.first()?, *w.nodes.last()?);
    let n = w.nodes.len();
    let turn = if start == end {
        // a loop: leave towards the lower neighbour
        n >= 3 && w.nodes.get(1) > w.nodes.get(n - 2)
    } else {
        start > end
    };
    if turn {
        w.nodes.reverse();
        w.points.reverse();
        w.oneway = w.oneway.reversed();
    }
    let (start, end) = (*w.nodes.first()?, *w.nodes.last()?);
    Some(Stretch {
        id: format!("{}:{start}-{end}", w.way),
        family: w.attrs.family,
        drivable: w.attrs.drivable,
        bridge: w.attrs.bridge,
        tunnel: w.attrs.tunnel,
        roundabout: w.attrs.roundabout,
        layer: w.attrs.layer,
        oneway: w.oneway,
        points: w.points,
        start,
        end,
        bridge_kind: None,
        bridge_offset: 0.0,
        use_sidepath: w.use_sidepath,
        paved_m: w.paved_m,
        unpaved_m: w.unpaved_m,
        held: w.attrs.held,
        plan: w.attrs.plan,
        earthwork: w.attrs.earthwork,
        link: w.attrs.link,
        unclassified: w.unclassified,
        small_street: w.attrs.small_street,
        look: w.attrs.look,
        service: w.service,
        path: false,
        ways: w.ways,
    })
}

/// The OpenStreetMap ways a stretch id was made from (see the id `canonical` writes): `"123:1-5"` is way 123, a
/// part cut from it (`"123:1-5/bridge0"`, `"123:1-5/after1"`) names its way too, and a junction of two stretches
/// (`"123:1-5|124:5-6"`) both of theirs. A part that names no way is left out; the order is the order of the id,
/// without repeats.
#[must_use]
pub fn stretch_ways(id: &str) -> Vec<i64> {
    let mut ways: Vec<i64> = Vec::new();
    for part in id.split('|') {
        let head = part.split('/').next().unwrap_or(part);
        let way = head.split(':').next().unwrap_or(head);
        if let Ok(way) = way.parse::<i64>()
            && !ways.contains(&way)
        {
            ways.push(way);
        }
    }
    ways
}

/// A node's position and the stretches that end there.
type NodeEntry = (Option<(f64, f64)>, BTreeSet<usize>);

/// The crossings of `stretches`: every node where two or more stretches of one kind of line end, with the indices of
/// those stretches into `stretches` and the place of the node as the first of them gives it. A graph whose stretches
/// change (their order, their number or the place of a node) gets its crossings from this again.
#[must_use]
pub fn crossings_of(stretches: &[Stretch]) -> Vec<Crossing> {
    crossings(stretches)
}

fn crossings(stretches: &[Stretch]) -> Vec<Crossing> {
    // a road and a railway that end at one node are no junction: each kind of line has its own
    let mut at: BTreeMap<(LineKind, i64), NodeEntry> = BTreeMap::new();
    for (i, s) in stretches.iter().enumerate() {
        let kind = s.family.line_kind();
        for (node, point) in [
            (s.start, s.points.first().copied()),
            (s.end, s.points.last().copied()),
        ] {
            let entry = at.entry((kind, node)).or_default();
            entry.0 = entry.0.or(point);
            entry.1.insert(i);
        }
    }
    at.into_iter()
        .filter(|(_, (_, set))| set.len() >= 2)
        .map(|((kind, node), (point, set))| Crossing {
            node,
            point: point.unwrap_or_default(),
            stretches: set.into_iter().collect(),
            kinds: (kind, kind),
        })
        .collect()
}

/// Two stretches whose lines cross, the first on a bridge over the second (see [`over_crossings`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverCrossing {
    /// The bridge, an index into [`RoadGraph::stretches`].
    pub upper: usize,
    /// The road below it.
    pub lower: usize,
    /// Where their lines cross, in map metres.
    pub at: (f64, f64),
    /// The distance of `at` from the start of the upper stretch along its line.
    pub upper_s: f64,
    /// The distance of `at` from the start of the lower stretch along its line.
    pub lower_s: f64,
    /// The angle between the two lines at `at`, in radians from 0 (along each other) to a right angle (square);
    /// never negative, never above a right angle, whichever way the lines run.
    pub angle: f64,
}

/// Stretches that cross without a shared node and are not at one height: `upper` is a bridge and `lower` is no
/// tunnel and no bridge of a higher or equal layer. Untagged crossings are not here (nothing says which is
/// above). Stretches that share a node join there (see [`RoadGraph::crossings`]), so a crossing within the deck's
/// half width plus the road's half width (at least a metre) of a shared node is none; a road that leaves the
/// bridge's end node, loops and crosses the bridge's line further on is an over-crossing at that place. Sorted by
/// the two stretches and the place.
#[must_use]
pub fn over_crossings(graph: &RoadGraph) -> Vec<OverCrossing> {
    let boxes: Vec<Bounds> = graph.stretches.iter().map(|s| bounds(&s.points)).collect();
    let mut out = Vec::new();
    for i in 0..graph.stretches.len() {
        for j in i + 1..graph.stretches.len() {
            out.extend(crossings_of_pair(graph, &boxes, i, j));
        }
    }
    out
}

/// The corners of a box, the lower left and the upper right.
type Bounds = ((f64, f64), (f64, f64));

/// The [`OverCrossing`]s of bridge stretch `upper` over any road of `graph` (before the bridges are fitted, a
/// bridge is a stretch with `bridge` set). Sorted by the road below and the place.
#[must_use]
pub fn crossings_under(graph: &RoadGraph, upper: usize) -> Vec<OverCrossing> {
    let boxes: Vec<Bounds> = graph.stretches.iter().map(|s| bounds(&s.points)).collect();
    let mut out = Vec::new();
    for j in 0..graph.stretches.len() {
        if j == upper {
            continue;
        }
        out.extend(
            crossings_of_pair(graph, &boxes, upper.min(j), upper.max(j))
                .into_iter()
                .filter(|c| c.upper == upper),
        );
    }
    out
}

/// The longest tunnel, in metres, that a bridge over it turns into an underpass: a tunnel stretch no longer than
/// this that a bridge stretch crosses (see [`open_underpasses`]) is a road below the bridge, not a tunnel. A longer
/// tunnel keeps out of the placement as a tunnel does (see [`crate::roadplace`]).
pub const UNDERPASS_MAX_M: f64 = 40.0;

/// Every tunnel stretch of `graph` that is at most [`UNDERPASS_MAX_M`] long and that a bridge stretch crosses,
/// turned into a plain road (`tunnel` cleared), and the ids of the stretches that were opened, in the order of
/// their ids.
///
/// The crossing is the one [`over_crossings`] finds for the pair, read with the tunnel as a plain road: two lines
/// that cross, no node shared, and not within the two roads' half widths of a node the two have in common. The
/// bridge is the upper one because it is a bridge and the tunnel is not, whatever their `layer` tags say, so
/// nothing else has to change for the crossing to be found: `layer` is only read between two bridges.
///
/// An underpass is placed like any road, so the bridge above it finds it ([`crossings_under`]) and gives it the
/// room a bridge over a road keeps. A tunnel longer than [`UNDERPASS_MAX_M`] and a tunnel no bridge crosses stay
/// tunnels.
#[must_use]
pub fn open_underpasses(graph: &RoadGraph) -> (RoadGraph, Vec<String>) {
    let boxes: Vec<Bounds> = graph.stretches.iter().map(|s| bounds(&s.points)).collect();
    let mut out = graph.clone();
    let mut opened = Vec::new();
    for i in 0..out.stretches.len() {
        let short = out.stretches.get(i).is_some_and(|s| {
            let length = polyline_length(&s.points);
            s.tunnel && !s.bridge && length.is_finite() && length <= UNDERPASS_MAX_M
        });
        if !short {
            continue;
        }
        // read as a plain road, the tunnel is a lower stretch of a pair with a bridge (see `crossings_of_pair`)
        if let Some(c) = out.stretches.get_mut(i) {
            c.tunnel = false;
        }
        let under = (0..out.stretches.len()).any(|j| {
            out.stretches.get(j).is_some_and(|s| s.bridge)
                && crossings_of_pair(&out, &boxes, i.min(j), i.max(j))
                    .iter()
                    .any(|c| c.upper == j)
        });
        match out.stretches.get_mut(i) {
            Some(c) if under => opened.push(c.id.clone()),
            Some(c) => c.tunnel = true,
            None => {}
        }
    }
    (out, opened)
}

/// A bridge that was levelled into a crossing with a road it crossed (see [`level_low_crossings`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Levelled {
    /// The stretch id of the bridge, before it was split at the crossing.
    pub bridge: String,
    /// The stretch id of the road below it, before it was split at the crossing.
    pub road: String,
    /// Where the two lines cross, in map metres.
    pub at: (f64, f64),
    /// How far the bridge's line stood above the original ground of the road below there, in metres.
    pub height_m: f64,
    /// The line the bridge's pieces keep at the crossing (see [`LevelledLine`]): `Some` where the bridge's road
    /// ranks at or above the road below it, so that the lower road climbs or falls to the bridge instead of the
    /// bridge coming down to the lower road's ground. `None` where the road below ranks higher, and where an end of
    /// the bridge has no ground data: the bridge's pieces then follow the ground at their own ends, as every other
    /// road does.
    pub line: Option<LevelledLine>,
    /// The stretch ids the bridge was cut into, in the order of their ids: the bridge's own id first, then
    /// `<id>/level<n>` for the pieces that follow it. Empty for a bridge that was not split at all.
    pub pieces: Vec<String>,
}

/// The line a levelled bridge's pieces keep: the bridge's own line before it was cut at the crossing and the
/// original ground at its two ends (see [`Levelled`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LevelledLine {
    /// The bridge's own line before the cut, in map metres.
    pub points: Vec<(f64, f64)>,
    /// The original ground at the first and the last of [`LevelledLine::points`].
    pub heights: (f64, f64),
}

/// How far from a place a cut of the same stretch counts as that place, in metres: two roads that cross one stretch
/// at the same place meet in one node.
const SAME_CUT_M: f64 = 0.01;

/// The graph with every bridge that stands less than [`LEVEL_MAX_M`] above a road it crosses levelled into a crossing
/// with it, and what was levelled in the order of the crossings.
///
/// Each such crossing ([`over_crossings`]) cuts both stretches at the crossing point and gives them one node there, so
/// the two roads meet in an ordinary junction (an X, or a T where the crossing lies at the end of one of them). The
/// pieces of a stretch that follow the first are named `<id>/level<n>` and none of a stretch's attributes change: a
/// bridge's pieces stay bridges, and with nothing below them any more (no road, no water, no gap of [`LEVEL_MAX_M`])
/// [`crate::bridgekind::choose`] builds them as plain road on an embankment.
///
/// A bridge is measured at the crossing: the straight line between the original ground at its two ends
/// (`ground`, a height at a map position) less the original ground of the road below there. Water under the bridge
/// ([`BridgeWater`], the lines and areas that pass under it) keeps it an overpass whatever its height, and so does a
/// crossing that cannot be measured (a stretch without a line, a crossing without ground data).
///
/// The new nodes are above all others in the graph, in the order of the crossings, so the result does not depend on
/// anything but the graph. A stretch with several crossings is cut at all of them.
#[must_use]
pub fn level_low_crossings(
    graph: &RoadGraph,
    ground: &dyn Fn((f64, f64)) -> f64,
    water: &BridgeWater<'_>,
) -> (RoadGraph, Vec<Levelled>) {
    let mut cuts: BTreeMap<usize, Vec<(f64, i64)>> = BTreeMap::new();
    let mut levelled: Vec<Levelled> = Vec::new();
    let mut next_node = first_free_node(graph);
    for crossing in over_crossings(graph) {
        let (Some(bridge), Some(road)) = (
            graph.stretches.get(crossing.upper),
            graph.stretches.get(crossing.lower),
        ) else {
            continue;
        };
        let length = polyline_length(&bridge.points);
        if !(length.is_finite() && length > EPS_M) {
            continue;
        }
        // water under the bridge keeps it an overpass, whatever its height
        if !water_crossings(&bridge.points, length, water).is_empty() {
            continue;
        }
        let line = line_height(&bridge.points, length, ground, crossing.upper_s);
        let below = ground(crossing.at);
        let height = line - below;
        if !height.is_finite() || height >= LEVEL_MAX_M {
            continue;
        }
        // a place that an earlier crossing already cut one of the two stretches at is that crossing's node
        let known = [
            (crossing.upper, crossing.upper_s),
            (crossing.lower, crossing.lower_s),
        ]
        .into_iter()
        .find_map(|(stretch, along)| {
            cuts.get(&stretch)?
                .iter()
                .find(|(at, _)| (at - along).abs() <= SAME_CUT_M)
                .map(|&(_, node)| node)
        });
        let node = if let Some(node) = known {
            node
        } else {
            let node = next_node;
            next_node = next_node.saturating_add(1);
            node
        };
        for (stretch, along) in [
            (crossing.upper, crossing.upper_s),
            (crossing.lower, crossing.lower_s),
        ] {
            if !along.is_finite() {
                continue;
            }
            let list = cuts.entry(stretch).or_default();
            if list.iter().any(|(at, _)| (at - along).abs() <= SAME_CUT_M) {
                continue;
            }
            list.push((along, node));
        }
        // the bridge's road keeps its height where it ranks at or above the road below (the order of the junction
        // height solve): the pieces are held to the line of the whole bridge, not to the ground at their own ends,
        // one of which is the crossing, where the ground is the lower road's
        let line = if stretch_height_rank(bridge) >= stretch_height_rank(road) {
            levelled_line(&bridge.points, ground)
        } else {
            None
        };
        levelled.push(Levelled {
            bridge: bridge.id.clone(),
            road: road.id.clone(),
            at: crossing.at,
            height_m: height,
            line,
            pieces: Vec::new(),
        });
    }
    if cuts.is_empty() {
        return (graph.clone(), levelled);
    }
    let mut stretches: Vec<Stretch> = Vec::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        let Some(list) = cuts.get(&i) else {
            stretches.push(s.clone());
            continue;
        };
        let mut marks: Vec<Mark> = list
            .iter()
            .map(|&(along, node)| Mark::Split { along, node })
            .collect();
        marks.sort_by(|x, y| x.start().total_cmp(&y.start()));
        rebuild_stretch(s, &marks, "level", &mut stretches);
    }
    stretches.sort_by(|a, b| a.id.cmp(&b.id));
    pieces_of(&mut levelled, &stretches);
    let crossings = crossings(&stretches);
    (
        RoadGraph {
            stretches,
            crossings,
        },
        levelled,
    )
}

/// The pieces each levelled bridge ended up as in `stretches`, in the order of their ids: its own id and the pieces
/// `<id>/level<n>` that follow it.
fn pieces_of(levelled: &mut [Levelled], stretches: &[Stretch]) {
    let ids: Vec<&str> = stretches.iter().map(|s| s.id.as_str()).collect();
    for l in levelled {
        let level = format!("{}/level", l.bridge);
        l.pieces = ids
            .iter()
            .filter(|id| **id == l.bridge || id.starts_with(&level))
            .map(|id| (*id).to_string())
            .collect();
    }
}

/// The [`LevelledLine`] of a bridge whose own points are `points`, with the original ground at its two ends: `None`
/// where an end has no ground data.
fn levelled_line(
    points: &[(f64, f64)],
    ground: &dyn Fn((f64, f64)) -> f64,
) -> Option<LevelledLine> {
    let heights = (ground(*points.first()?), ground(*points.last()?));
    (heights.0.is_finite() && heights.1.is_finite()).then(|| LevelledLine {
        points: points.to_vec(),
        heights,
    })
}

/// How far from the crossing a chain of link stretches may lie and still be a ramp of it, in metres.
pub const RAMP_REACH_M: f64 = 300.0;

/// A ramp that a levelled crossing made unnecessary: the chain of link stretches that was removed, the bridge and the
/// road of the crossing, and the middle of the ramp's line (see [`drop_levelled_ramps`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RampDropped {
    /// The lowest stretch id of the chain, which names the ramp in the finding.
    pub ramp: String,
    /// The stretch id of the bridge of the crossing, before it was split there.
    pub bridge: String,
    /// The stretch id of the road below it, before it was split there.
    pub road: String,
    /// The middle of the ramp's line, in map metres.
    pub at: (f64, f64),
}

/// A chain of link stretches: the ramps of one side of a crossing.
struct LinkChain {
    /// The stretches in the order along the chain, each with whether its stored points run that way.
    stretches: Vec<(usize, bool)>,
    /// The node at the chain's head and the one at its tail.
    ends: (i64, i64),
}

/// The graph without the ramps that the levelled crossings made unnecessary, and what was dropped in the order of the
/// crossings.
///
/// A ramp is a chain of stretches tagged `highway=*_link` ([`Stretch::link`]) that are joined at nodes where exactly
/// two stretches meet and both are links. It is dropped where its two end nodes lie on the two roads of one levelled
/// crossing — the bridge's own stretches and the road's, with their `<id>/level<n>` pieces and whatever those are
/// chained to through nodes where exactly two stretches meet — and where it lies wholly within [`RAMP_REACH_M`] of the
/// crossing: with the two roads meeting level there, the ramp that brought one of them up to the other has nothing to
/// do any more.
///
/// A chain stays where an end node holds a road other than the two (the ramp serves a third road too), where any of
/// its stretches is held (`naves:keep=yes`), a bridge, a tunnel or a roundabout, and where no levelled crossing serves
/// it. Every dropped ramp is reported, and the result does not depend on the order of the graph's stretches.
#[must_use]
pub fn drop_levelled_ramps(
    graph: &RoadGraph,
    levelled: &[Levelled],
) -> (RoadGraph, Vec<RampDropped>) {
    if levelled.is_empty() || !graph.stretches.iter().any(|s| s.link) {
        return (graph.clone(), Vec::new());
    }
    let at_node = stretches_at_nodes(graph);
    let chains = link_chains(graph, &at_node);
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    let mut dropped: Vec<RampDropped> = Vec::new();
    for crossing in levelled {
        let bridge = road_of(graph, &at_node, &crossing.bridge);
        let road = road_of(graph, &at_node, &crossing.road);
        for chain in &chains {
            if chain.stretches.iter().any(|&(i, _)| gone.contains(&i)) {
                continue;
            }
            if !chain_may_go(graph, chain, crossing.at, &at_node, (&bridge, &road)) {
                continue;
            }
            let Some(ramp) = chain
                .stretches
                .iter()
                .filter_map(|(i, _)| graph.stretches.get(*i))
                .map(|s| s.id.as_str())
                .min()
            else {
                continue;
            };
            let Some(at) = chain_middle(graph, chain) else {
                continue;
            };
            gone.extend(chain.stretches.iter().map(|&(i, _)| i));
            dropped.push(RampDropped {
                ramp: ramp.to_string(),
                bridge: crossing.bridge.clone(),
                road: crossing.road.clone(),
                at,
            });
        }
    }
    if gone.is_empty() {
        return (graph.clone(), dropped);
    }
    let stretches: Vec<Stretch> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, s)| s.clone())
        .collect();
    let crossings = crossings(&stretches);
    (
        RoadGraph {
            stretches,
            crossings,
        },
        dropped,
    )
}

/// The stretch indices at each node, in the order of the graph.
fn stretches_at_nodes(graph: &RoadGraph) -> BTreeMap<i64, Vec<usize>> {
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        for node in [s.start, s.end] {
            let list = at.entry(node).or_default();
            if !list.contains(&i) {
                list.push(i);
            }
        }
    }
    at
}

/// The stretches of the road that stretch `id` belongs to: `id` itself, its `<id>/level<n>` pieces and whatever those
/// are chained to through nodes where exactly two stretches meet.
fn road_of(graph: &RoadGraph, at_node: &BTreeMap<i64, Vec<usize>>, id: &str) -> BTreeSet<usize> {
    let level = format!("{id}/level");
    let mut road: BTreeSet<usize> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(_, s)| s.id == id || s.id.starts_with(&level))
        .map(|(i, _)| i)
        .collect();
    let mut queue: Vec<usize> = road.iter().copied().collect();
    while let Some(i) = queue.pop() {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        for node in [s.start, s.end] {
            let Some(list) = at_node.get(&node) else {
                continue;
            };
            // the road goes on through a node where no other road meets it: a link there is a ramp, not a junction
            let others: Vec<usize> = list
                .iter()
                .copied()
                .filter(|o| *o != i && !is_link(graph, *o))
                .collect();
            if let [next] = others.as_slice()
                && road.insert(*next)
            {
                queue.push(*next);
            }
        }
    }
    road
}

/// The link chains of the graph, in the order of their lowest stretch id.
fn link_chains(graph: &RoadGraph, at_node: &BTreeMap<i64, Vec<usize>>) -> Vec<LinkChain> {
    let order: Vec<usize> = {
        let mut order: Vec<usize> = (0..graph.stretches.len()).collect();
        order.sort_by(|a, b| {
            let key = |i: &usize| graph.stretches.get(*i).map_or("", |s| s.id.as_str());
            key(a).cmp(key(b))
        });
        order
    };
    let mut used = vec![false; graph.stretches.len()];
    let mut chains = Vec::new();
    for &start in &order {
        if used.get(start).copied().unwrap_or(true) || !is_link(graph, start) {
            continue;
        }
        if let Some(u) = used.get_mut(start) {
            *u = true;
        }
        let mut chain = vec![(start, true)];
        // on along the chain from the start stretch's end node
        let mut last = start;
        let mut node = graph.stretches.get(start).map_or(0, |s| s.end);
        while let Some(next) = link_step(graph, at_node, node, last, &used) {
            let forward = graph.stretches.get(next).is_some_and(|s| s.start == node);
            if let Some(u) = used.get_mut(next) {
                *u = true;
            }
            chain.push((next, forward));
            node = far_end(graph, next, node);
            last = next;
        }
        let tail = node;
        // back along the chain from the start stretch's start node
        let mut first = start;
        let mut node = graph.stretches.get(start).map_or(0, |s| s.start);
        while let Some(before) = link_step(graph, at_node, node, first, &used) {
            let forward = graph.stretches.get(before).is_some_and(|s| s.end == node);
            if let Some(u) = used.get_mut(before) {
                *u = true;
            }
            chain.insert(0, (before, forward));
            node = far_end(graph, before, node);
            first = before;
        }
        chains.push(LinkChain {
            stretches: chain,
            ends: (node, tail),
        });
    }
    chains
}

/// Whether stretch `i` is a link.
fn is_link(graph: &RoadGraph, i: usize) -> bool {
    graph.stretches.get(i).is_some_and(|s| s.link)
}

/// The other stretch at `node`, where exactly two stretches meet and both are links, unless it is `own` or used.
fn link_step(
    graph: &RoadGraph,
    at_node: &BTreeMap<i64, Vec<usize>>,
    node: i64,
    own: usize,
    used: &[bool],
) -> Option<usize> {
    let [a, b] = at_node.get(&node)?.as_slice() else {
        return None;
    };
    let next = if *a == own { *b } else { *a };
    (next != own
        && is_link(graph, next)
        && is_link(graph, own)
        && !used.get(next).copied().unwrap_or(true))
    .then_some(next)
}

/// The node at the other end of stretch `i` than `node`.
fn far_end(graph: &RoadGraph, i: usize, node: i64) -> i64 {
    graph
        .stretches
        .get(i)
        .map_or(node, |s| if s.start == node { s.end } else { s.start })
}

/// Whether `chain` may be dropped for the crossing at `at`: its two ends lie on the two roads (`bridge`, `lower`) —
/// one on each —, nothing else meets there, no stretch of it is held, a bridge, a tunnel or a roundabout, and its
/// whole line lies within [`RAMP_REACH_M`] of the crossing.
fn chain_may_go(
    graph: &RoadGraph,
    chain: &LinkChain,
    at: (f64, f64),
    at_node: &BTreeMap<i64, Vec<usize>>,
    roads: (&BTreeSet<usize>, &BTreeSet<usize>),
) -> bool {
    let (bridge, lower) = roads;
    let plain = chain.stretches.iter().all(|&(i, _)| {
        graph
            .stretches
            .get(i)
            .is_some_and(|s| !s.held && !s.bridge && !s.tunnel && !s.roundabout)
    });
    if !plain {
        return false;
    }
    let near = chain.stretches.iter().all(|&(i, _)| {
        graph.stretches.get(i).is_some_and(|s| {
            s.points
                .iter()
                .all(|p| (p.0 - at.0).hypot(p.1 - at.1) <= RAMP_REACH_M)
        })
    });
    if !near {
        return false;
    }
    let (head, tail) = chain.ends;
    let on = |roads: &BTreeSet<usize>, node: i64| {
        at_node
            .get(&node)
            .is_some_and(|list| list.iter().any(|i| roads.contains(i)))
    };
    let joins = (on(bridge, head) && on(lower, tail)) || (on(lower, head) && on(bridge, tail));
    joins && !serves_another(graph, chain, at_node, (bridge, lower))
}

/// Whether a road other than the two of the crossing (`bridge` and `lower`) meets a chain at one of its end nodes: the
/// ramp then serves that road as well and stays.
fn serves_another(
    graph: &RoadGraph,
    chain: &LinkChain,
    at_node: &BTreeMap<i64, Vec<usize>>,
    roads: (&BTreeSet<usize>, &BTreeSet<usize>),
) -> bool {
    let (bridge, lower) = roads;
    let own: BTreeSet<usize> = chain.stretches.iter().map(|&(i, _)| i).collect();
    [chain.ends.0, chain.ends.1].into_iter().any(|node| {
        at_node.get(&node).is_some_and(|list| {
            list.iter().any(|i| {
                !own.contains(i) && !bridge.contains(i) && !lower.contains(i) && !is_link(graph, *i)
            })
        })
    })
}

/// The middle of a chain's line, taken in the order along the chain; `None` for a chain without length.
fn chain_middle(graph: &RoadGraph, chain: &LinkChain) -> Option<(f64, f64)> {
    let mut total = 0.0;
    for &(i, _) in &chain.stretches {
        let length = polyline_length(&graph.stretches.get(i)?.points);
        if !length.is_finite() {
            return None;
        }
        total += length;
    }
    if total <= EPS_M {
        return None;
    }
    let mut left = total / 2.0;
    for &(i, forward) in &chain.stretches {
        let points = &graph.stretches.get(i)?.points;
        let length = polyline_length(points);
        if left <= length {
            return Some(if forward {
                point_along(points, left)
            } else {
                point_along(points, length - left)
            });
        }
        left -= length;
    }
    None
}

/// The height at `along` metres of the straight line between the original ground at the two ends of `points` (`length`
/// metres long): the deck line of a bridge (see `bridge_height` in [`crate::bridgekind`]).
fn line_height(
    points: &[(f64, f64)],
    length: f64,
    ground: &dyn Fn((f64, f64)) -> f64,
    along: f64,
) -> f64 {
    let (Some(first), Some(last)) = (points.first().copied(), points.last().copied()) else {
        return f64::NAN;
    };
    let (h0, h1) = (ground(first), ground(last));
    if !(h0.is_finite() && h1.is_finite() && along.is_finite() && length > EPS_M) {
        return f64::NAN;
    }
    h0 + (h1 - h0) * (along / length).clamp(0.0, 1.0)
}

/// The crossings of stretches `i < j` with the one that is on a bridge above (none if neither is).
fn crossings_of_pair(
    graph: &RoadGraph,
    boxes: &[Bounds],
    first: usize,
    second: usize,
) -> Vec<OverCrossing> {
    let (Some(a), Some(b)) = (graph.stretches.get(first), graph.stretches.get(second)) else {
        return Vec::new();
    };
    let upper_is_a = match (a.bridge, b.bridge) {
        (true, false) => true,
        (false, true) => false,
        (true, true) if a.layer != b.layer => a.layer > b.layer,
        _ => return Vec::new(),
    };
    let (upper, lower) = if upper_is_a { (a, b) } else { (b, a) };
    let (u, l) = if upper_is_a {
        (first, second)
    } else {
        (second, first)
    };
    if upper.tunnel || lower.tunnel {
        return Vec::new();
    }
    let apart = boxes
        .get(first)
        .zip(boxes.get(second))
        .is_some_and(|(p, q)| p.1.0 < q.0.0 || q.1.0 < p.0.0 || p.1.1 < q.0.1 || q.1.1 < p.0.1);
    if apart {
        return Vec::new();
    }
    // where the two meet at a node they join: a hit near it is no crossing
    let near = f64::midpoint(upper.family.width_m(), lower.family.width_m());
    let near = near.max(1.0);
    let nodes: Vec<(f64, f64)> = [
        (upper.start, upper.points.first()),
        (upper.end, upper.points.last()),
    ]
    .into_iter()
    .filter(|(n, _)| *n == lower.start || *n == lower.end)
    .filter_map(|(_, p)| p.copied())
    .collect();
    line_crossings(&upper.points, &lower.points)
        .into_iter()
        .filter(|(at, ..)| nodes.iter().all(|n| (at.0 - n.0).hypot(at.1 - n.1) >= near))
        .map(|(at, upper_s, lower_s, angle)| OverCrossing {
            upper: u,
            lower: l,
            at,
            upper_s,
            lower_s,
            angle,
        })
        .collect()
}

/// Where two polylines cross: the point, the distance along each, and the angle between the lines there in
/// radians (0 along each other, a right angle square).
pub(crate) fn line_crossings(
    first: &[(f64, f64)],
    second: &[(f64, f64)],
) -> Vec<((f64, f64), f64, f64, f64)> {
    let mut found = Vec::new();
    let mut along_first = 0.0;
    for pair in first.windows(2) {
        let [from, to] = pair else { continue };
        let dir = (to.0 - from.0, to.1 - from.1);
        let mut along_second = 0.0;
        for other in second.windows(2) {
            let [o_from, o_to] = other else { continue };
            let o_dir = (o_to.0 - o_from.0, o_to.1 - o_from.1);
            let denom = dir.0 * o_dir.1 - dir.1 * o_dir.0;
            if denom.abs() > 1e-12 {
                let gap = (o_from.0 - from.0, o_from.1 - from.1);
                let on_first = (gap.0 * o_dir.1 - gap.1 * o_dir.0) / denom;
                let on_second = (gap.0 * dir.1 - gap.1 * dir.0) / denom;
                if (0.0..=1.0).contains(&on_first) && (0.0..=1.0).contains(&on_second) {
                    let (l1, l2) = (dir.0.hypot(dir.1), o_dir.0.hypot(o_dir.1));
                    // the sine of the angle between the lines is |cross| / (l1 l2); the cosine |dot| / (l1 l2)
                    let angle = (denom.abs()).atan2((dir.0 * o_dir.0 + dir.1 * o_dir.1).abs());
                    found.push((
                        (from.0 + on_first * dir.0, from.1 + on_first * dir.1),
                        along_first + on_first * l1,
                        along_second + on_second * l2,
                        if angle.is_finite() { angle } else { 0.0 },
                    ));
                }
            }
            along_second += o_dir.0.hypot(o_dir.1);
        }
        along_first += dir.0.hypot(dir.1);
    }
    found
}

/// A bridge over a road, as the height solve's clearance sees it.
#[derive(Debug, Clone, Copy)]
pub struct BridgeOverRoad<'a> {
    /// The bridge's stretch.
    pub upper: &'a Stretch,
    /// The stretch of the road below.
    pub lower: &'a Stretch,
    /// Where they cross.
    pub crossing: &'a OverCrossing,
}

/// A stretch end at a crossing.
type Arm = (usize, bool);

/// Where a stretch leaves a crossing, as a compass heading in radians clockwise from north: towards the
/// first point at least 4 m away, or the last point.
pub(crate) fn arm_heading(stretch: &Stretch, at_start: bool, from: (f64, f64)) -> f64 {
    let along: Vec<(f64, f64)> = if at_start {
        stretch.points.clone()
    } else {
        stretch.points.iter().rev().copied().collect()
    };
    let target = along
        .iter()
        .copied()
        .find(|p| (p.0 - from.0).hypot(p.1 - from.1) >= 4.0)
        .or_else(|| along.last().copied())
        .unwrap_or(from);
    (target.0 - from.0).atan2(target.1 - from.1)
}

/// The angle in [0, π] between two directions.
pub(crate) fn angle_between(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(TAU);
    if d > PI { TAU - d } else { d }
}

/// How far from straight a road turns that arrives along arm `a` and leaves along arm `b`.
fn deviation(a: f64, b: f64) -> f64 {
    PI - angle_between(a, b)
}

/// The shortest segment, in metres, that gives a line a direction: a stretch of a shorter one is a point.
const MIN_STEP_M: f64 = 1e-9;

/// The smallest angle in degrees at which a side arm may leave the through road's axis for a junction piece to
/// be used there (see [`JunctionAngles::fits`]).
pub const T_ARM_MIN_DEG: f64 = 70.0;

/// The largest angle in degrees at which a side arm may leave the through road's axis for a junction piece to be
/// used there (see [`JunctionAngles::fits`]).
pub const T_ARM_MAX_DEG: f64 = 110.0;

/// The sharpest bend in degrees that the through road may have at a crossing for a junction piece to be used
/// there: a bend of this angle or more gets none (see [`JunctionAngles::fits`]).
pub const T_THROUGH_BEND_MAX_DEG: f64 = 10.0;

/// How far either way from the crossing the through road's bend is measured, in metres: half the length of a
/// junction piece (12.5 m / 2), which is where the piece's two through ports come to lie.
pub const T_BEND_REACH_M: f64 = 6.25;

/// How far out along a side arm its direction is taken, in metres: the length of a junction piece (12.5 m), so
/// that a kink of a metre or two at the node does not decide the angle, and the first piece behind the side port
/// does.
pub const T_ARM_REACH_M: f64 = 12.5;

/// The angles a junction piece has to fit at a crossing, in degrees (see [`junction_angles`]).
#[derive(Debug, Clone, PartialEq)]
pub struct JunctionAngles {
    /// How far the through road turns at the crossing: 0 for a straight road.
    pub bend_deg: f64,
    /// For each side arm, the angle between the through road's axis and the arm, 0 to 180: 90 for an arm that
    /// leaves square.
    pub arm_deg: Vec<f64>,
}

impl JunctionAngles {
    /// Whether a square junction piece fits here: the through road bends by less than
    /// [`T_THROUGH_BEND_MAX_DEG`] and every side arm leaves within [`T_ARM_MIN_DEG`] to [`T_ARM_MAX_DEG`].
    #[must_use]
    pub fn fits(&self) -> bool {
        self.bend_deg < T_THROUGH_BEND_MAX_DEG
            && self
                .arm_deg
                .iter()
                .all(|d| (T_ARM_MIN_DEG..=T_ARM_MAX_DEG).contains(d))
    }
}

/// The point `reach` metres along `line` from its first point (the crossing), or the end of a line that is
/// shorter; `None` where the line has no direction, that is no finite point further than [`MIN_STEP_M`] from its
/// first.
pub(crate) fn reach_point(line: &[(f64, f64)], reach: f64) -> Option<(f64, f64)> {
    line.first()?;
    let mut walked = 0.0;
    let mut last: Option<(f64, f64)> = None;
    for pair in line.windows(2) {
        let [from, to] = pair else { continue };
        let len = (to.0 - from.0).hypot(to.1 - from.1);
        if len.is_nan() || len <= MIN_STEP_M {
            continue;
        }
        if walked + len >= reach {
            let t = (reach - walked) / len;
            return Some((from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1)));
        }
        walked += len;
        last = Some(*to);
    }
    last
}

/// The heading in radians from `from` towards `to`; `None` where the two points are not finite or coincide.
pub(crate) fn heading_between(from: (f64, f64), to: (f64, f64)) -> Option<f64> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx.hypot(dy) <= MIN_STEP_M {
        return None;
    }
    let heading = dy.atan2(dx);
    heading.is_finite().then_some(heading)
}

/// The angles a junction piece has to fit at a crossing (see [`JunctionAngles`]).
///
/// `before` and `after` are the through road seen from the crossing outwards (their first point is the
/// crossing), `arms` the side arms, each also from the crossing outwards. The bend is the one between the way the
/// road comes in and the way it goes on, measured [`T_BEND_REACH_M`] each way; the axis is the line between those
/// two places, the way the piece would lie; an arm's angle is the one between the axis and the arm
/// [`T_ARM_REACH_M`] out, or its end where it is shorter.
///
/// `None` where a line has no direction: fewer than two distinct finite points, a stretch of one point, or a
/// point that is not a number.
#[must_use]
pub fn junction_angles(
    before: &[(f64, f64)],
    after: &[(f64, f64)],
    arms: &[&[(f64, f64)]],
) -> Option<JunctionAngles> {
    let crossing = *before.first()?;
    let back = reach_point(before, T_BEND_REACH_M)?;
    let ahead = reach_point(after, T_BEND_REACH_M)?;
    let arriving = (crossing.0 - back.0, crossing.1 - back.1);
    let leaving = (ahead.0 - crossing.0, ahead.1 - crossing.1);
    // `atan2(|cross|, dot)`: the turn in [0, π], so that a right angle stays a right angle
    let cross = (arriving.0 * leaving.1 - arriving.1 * leaving.0).abs();
    let dot = arriving.0 * leaving.0 + arriving.1 * leaving.1;
    let bend_deg = cross.atan2(dot).to_degrees();
    if !bend_deg.is_finite() {
        return None;
    }
    let axis = heading_between(back, ahead)?;
    let mut arm_deg = Vec::with_capacity(arms.len());
    for arm in arms {
        let out = heading_between(crossing, reach_point(arm, T_ARM_REACH_M)?)?;
        arm_deg.push(angle_between(axis, out).to_degrees());
    }
    Some(JunctionAngles { bend_deg, arm_deg })
}

/// The sharpest bend, in degrees, at which the two arms of a node with no other arm continue each other
/// (three or more arms: 45 degrees, see [`chains`]).
pub const TWO_ARM_PAIR_MAX_DEG: f64 = 150.0;

/// At each crossing, the two arms that continue each other (see [`chains`]), both ways round.
fn through_pairs(graph: &RoadGraph, rings: &[Ring]) -> BTreeMap<Arm, Arm> {
    let mut partner: BTreeMap<Arm, Arm> = BTreeMap::new();
    let on_ring: BTreeSet<usize> = rings
        .iter()
        .flat_map(|r| r.stretches.iter().copied())
        .collect();
    // the arms at each node, in the order of the stretches, a stretch's start before its end
    let mut arms_at: BTreeMap<i64, Vec<Arm>> = BTreeMap::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        arms_at.entry(s.start).or_default().push((i, true));
        arms_at.entry(s.end).or_default().push((i, false));
    }
    for crossing in &graph.crossings {
        let arms: Vec<Arm> = arms_at.get(&crossing.node).cloned().unwrap_or_default();
        let heading = |arm: Arm| {
            graph
                .stretches
                .get(arm.0)
                .map_or(0.0, |s| arm_heading(s, arm.1, crossing.point))
        };
        // the two arms of a ring are the ring, whatever else leaves here
        if let [a, b] = arms
            .iter()
            .copied()
            .filter(|arm| on_ring.contains(&arm.0))
            .collect::<Vec<Arm>>()
            .as_slice()
        {
            partner.insert(*a, *b);
            partner.insert(*b, *a);
            continue;
        }
        let family = |arm: Arm| graph.stretches.get(arm.0).map(|s| s.family);
        // a node with only two arms is no choice of a through road: the road goes on, round any bend
        // short of a turn back
        let limit = if arms.len() == 2 {
            TWO_ARM_PAIR_MAX_DEG.to_radians()
        } else {
            FRAC_PI_4
        };
        // a street made small is not the through road of a tertiary one while another tertiary arm is
        let small = |arm: Arm| graph.stretches.get(arm.0).is_some_and(|s| s.small_street);
        let mut best: Option<((bool, f64), Arm, Arm)> = None;
        for (i, &a) in arms.iter().enumerate() {
            for &b in arms.iter().skip(i + 1) {
                if family(a) != family(b) {
                    continue;
                }
                let d = deviation(heading(a), heading(b));
                let mixed = small(a) != small(b);
                if d < limit && best.is_none_or(|((bm, bd), _, _)| (mixed, d) < (bm, bd)) {
                    best = Some(((mixed, d), a, b));
                }
            }
        }
        if let Some((_, a, b)) = best {
            partner.insert(a, b);
            partner.insert(b, a);
        }
    }
    partner
}

/// The stretch that continues stretch `i` at its start (`at_start`) or its end by the chain rule (see [`chains`]), with
/// the end of it that meets there (`true` for its start); `None` if the road stops there.
pub(crate) fn continuation(graph: &RoadGraph, i: usize, at_start: bool) -> Option<(usize, bool)> {
    through_pairs(graph, &rings(graph))
        .get(&(i, at_start))
        .copied()
}

/// The stretch end that continues each stretch end at a crossing by the chain rule, both ways round (see
/// [`continuation`], which looks one up; this finds all in one pass).
pub(crate) fn through_arms(graph: &RoadGraph) -> BTreeMap<(usize, bool), (usize, bool)> {
    through_pairs(graph, &rings(graph))
}

/// A roundabout: stretches tagged `junction=roundabout` (or `circular`) that form one closed loop. Also, from
/// [`collapse_small_rings`] only, a turning loop: one stretch of an ordinary road that starts and ends at the same
/// node (`roundabout` is false).
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    /// The stretches of the loop, by index into [`RoadGraph::stretches`], in ascending order.
    pub stretches: Vec<usize>,
    /// The middle of the loop, in map metres: the mean of its points, each weighted by the road length
    /// beside it.
    pub centre: (f64, f64),
    /// The mean distance of the loop's centre line from `centre`, in metres.
    pub radius: f64,
    /// The surface of the loop.
    pub family: Family,
    /// A roundabout; false for a turning loop of an ordinary road.
    pub roundabout: bool,
}

/// The roundabouts of the graph: the closed loops of `roundabout` stretches. A loop is a set of stretches that
/// meet each other only two at a node (so that no third roundabout way leaves it), all of one family and
/// drivability and none a bridge or a tunnel. An open arc, a loop with a way that is not tagged as a
/// roundabout in it, or one with a branch is not a ring: its stretches stay ordinary roads. The rings are
/// ordered by their lowest stretch.
#[must_use]
pub fn rings(graph: &RoadGraph) -> Vec<Ring> {
    let candidates: Vec<usize> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(_, s)| s.roundabout && !s.bridge && !s.tunnel)
        .map(|(i, _)| i)
        .collect();
    // candidate arms at each node: a loop stretch has two at its one node
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for &i in &candidates {
        if let Some(s) = graph.stretches.get(i) {
            at.entry(s.start).or_default().push(i);
            at.entry(s.end).or_default().push(i);
        }
    }
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    let mut found = Vec::new();
    for &first in &candidates {
        if seen.contains(&first) {
            continue;
        }
        let mut component: BTreeSet<usize> = BTreeSet::from([first]);
        let mut todo = vec![first];
        while let Some(i) = todo.pop() {
            let Some(s) = graph.stretches.get(i) else {
                continue;
            };
            for node in [s.start, s.end] {
                for &j in at.get(&node).map(Vec::as_slice).unwrap_or_default() {
                    if component.insert(j) {
                        todo.push(j);
                    }
                }
            }
        }
        seen.extend(component.iter().copied());
        let members: Vec<&Stretch> = component
            .iter()
            .filter_map(|i| graph.stretches.get(*i))
            .collect();
        let simple = members.iter().all(|s| {
            [s.start, s.end]
                .iter()
                .all(|n| at.get(n).is_some_and(|v| v.len() == 2))
        });
        let uniform = members.windows(2).all(|w| match w {
            [a, b] => {
                a.family == b.family && a.small_street == b.small_street && a.drivable == b.drivable
            }
            _ => true,
        });
        let Some(family) = members.first().map(|s| s.family) else {
            continue;
        };
        if !simple || !uniform {
            continue;
        }
        let (centre, radius) = circle_of(&members);
        found.push(Ring {
            stretches: component.into_iter().collect(),
            centre,
            radius,
            family,
            roundabout: true,
        });
    }
    found
}

/// The turning loops of the graph: stretches that are no roundabout, no bridge and no tunnel and that start and end
/// at the same node, so that the road returns to where the loop began.
fn turning_loops(graph: &RoadGraph) -> Vec<Ring> {
    graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(_, s)| s.start == s.end && !s.roundabout && !s.bridge && !s.tunnel)
        .map(|(i, s)| {
            let (centre, radius) = circle_of(&[s]);
            Ring {
                stretches: vec![i],
                centre,
                radius,
                family: s.family,
                roundabout: false,
            }
        })
        .collect()
}

/// A roundabout whose radius is below this stays no roundabout, whatever the pieces allow, in map metres (about
/// 20 m in reality at scale 0.5).
pub const ROUNDABOUT_KEEP_M: f64 = 10.0;

/// The graph with every ring of a radius below [`ROUNDABOUT_KEEP_M`] or below `tightest(family)` (its family's
/// tightest arc; no arc: any ring) replaced by a plain crossing: the ring's stretches go, and the roads that joined it end at one node at the
/// ring's centre, where the usual rules for roads that meet (a junction piece or the overlay rule) apply. A road
/// that joined the ring at two of its nodes is a chord of nothing and goes with it. A stretch whose end is
/// moved keeps its id; it is turned round if its ends are no longer in the order of their node ids. A turning loop
/// (an ordinary road that returns to its own node, see [`Ring::roundabout`]) below the same radius goes the same way:
/// the road that led to it runs on to the loop's centre and ends there, as its continuation. The collapsed rings and
/// loops are returned with the graph, for the report.
#[must_use]
pub fn collapse_small_rings(
    graph: &RoadGraph,
    tightest: &dyn Fn(Family) -> Option<f64>,
) -> (RoadGraph, Vec<Ring>) {
    let small: Vec<Ring> = rings(graph)
        .into_iter()
        .chain(turning_loops(graph))
        .filter(|r| r.radius < ROUNDABOUT_KEEP_M || tightest(r.family).is_none_or(|t| r.radius < t))
        .collect();
    if small.is_empty() {
        return (graph.clone(), small);
    }
    let gone: BTreeSet<usize> = small
        .iter()
        .flat_map(|r| r.stretches.iter().copied())
        .collect();
    // ring node -> (the node of the crossing, its place)
    let mut merged: BTreeMap<i64, (i64, (f64, f64))> = BTreeMap::new();
    for ring in &small {
        let nodes: BTreeSet<i64> = ring
            .stretches
            .iter()
            .filter_map(|i| graph.stretches.get(*i))
            .flat_map(|s| [s.start, s.end])
            .collect();
        if let Some(&first) = nodes.first() {
            for node in nodes {
                merged.insert(node, (first, ring.centre));
            }
        }
    }
    let mut stretches: Vec<Stretch> = Vec::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        if gone.contains(&i) {
            continue;
        }
        let (at_start, at_end) = (merged.get(&s.start), merged.get(&s.end));
        if let (Some(a), Some(b)) = (at_start, at_end)
            && a.0 == b.0
        {
            continue;
        }
        let mut s = s.clone();
        let before = polyline_length(&s.points);
        if let Some(&(node, centre)) = at_start {
            s.start = node;
            if let Some(p) = s.points.first_mut() {
                *p = centre;
            }
        }
        if let Some(&(node, centre)) = at_end {
            s.end = node;
            if let Some(p) = s.points.last_mut() {
                *p = centre;
            }
        }
        if s.start > s.end {
            s.turn_around();
        }
        s.rescale(before);
        stretches.push(s);
    }
    let crossings = crossings(&stretches);
    (
        RoadGraph {
            stretches,
            crossings,
        },
        small,
    )
}

/// The centre and mean radius of the closed line of `members`, every point weighted by half the length of the
/// segments on both sides of it.
fn circle_of(members: &[&Stretch]) -> ((f64, f64), f64) {
    let mut weighted: Vec<((f64, f64), f64)> = Vec::new();
    for s in members {
        for pair in s.points.windows(2) {
            if let [a, b] = pair {
                let half = (b.0 - a.0).hypot(b.1 - a.1) / 2.0;
                weighted.push((*a, half));
                weighted.push((*b, half));
            }
        }
    }
    let total: f64 = weighted.iter().map(|(_, w)| w).sum();
    if total <= 0.0 {
        return ((0.0, 0.0), 0.0);
    }
    let centre = (
        weighted.iter().map(|(p, w)| p.0 * w).sum::<f64>() / total,
        weighted.iter().map(|(p, w)| p.1 * w).sum::<f64>() / total,
    );
    let radius = weighted
        .iter()
        .map(|(p, w)| (p.0 - centre.0).hypot(p.1 - centre.1) * w)
        .sum::<f64>()
        / total;
    (centre, radius)
}

/// The placement rank of a family: lower is more important.
pub(crate) fn family_rank(f: Family) -> u8 {
    match f {
        Family::Asf1 => 0,
        Family::Asf2 => 1,
        Family::City => 2,
        Family::Asf3 => 3,
        // 4 is [`SMALL_STREET_RANK`]
        Family::Grav => 5,
        Family::Mud => 6,
        Family::Rail => 7,
        Family::RailSmall => 8,
        // a water piece is no line of the graph and is never placed: it is answered last
        Family::Water => 9,
    }
}

/// The rank of a town street made small: it gives way to a real road of its family and to nothing below it.
pub(crate) const SMALL_STREET_RANK: u8 = 4;

/// The placement rank of a stretch: [`family_rank`], or [`SMALL_STREET_RANK`] for a street made small.
pub(crate) fn stretch_rank(s: &Stretch) -> u8 {
    if s.small_street {
        SMALL_STREET_RANK
    } else {
        family_rank(s.family)
    }
}

/// The rank of a chain: its first stretch's. A chain that is a tertiary road anywhere along it does not rank as a
/// small street.
pub(crate) fn chain_rank(graph: &RoadGraph, c: &Chain) -> u8 {
    let parts = || {
        c.links
            .iter()
            .filter_map(|l| graph.stretches.get(l.stretch))
    };
    let first = parts().next().map_or(0, stretch_rank);
    if first == SMALL_STREET_RANK && parts().any(|s| s.family == Family::Asf3 && !s.small_street) {
        family_rank(Family::Asf3)
    } else {
        first
    }
}

/// The length of a chain along its stretches.
fn chain_length(graph: &RoadGraph, c: &Chain) -> f64 {
    c.links
        .iter()
        .filter_map(|l| graph.stretches.get(l.stretch))
        .map(|s| polyline_length(&s.points))
        .sum()
}

/// Which of two chains lies on top where they meet without a junction piece: `Less` if `a` does. The family
/// rank decides (Asf1, Asf2, City, Asf3, small street, Grav, Mud), then the longer chain, then the lower stretch id, so
/// that the answer does not depend on the order of the arguments' roads.
#[must_use]
pub fn overlay_rank(a: &Chain, b: &Chain, graph: &RoadGraph) -> std::cmp::Ordering {
    let key = |c: &Chain| {
        let id = c
            .links
            .iter()
            .filter_map(|l| graph.stretches.get(l.stretch))
            .map(|s| s.id.as_str())
            .min()
            .unwrap_or_default();
        (chain_rank(graph, c), id)
    };
    let (ka, kb) = (key(a), key(b));
    ka.0.cmp(&kb.0)
        .then_with(|| chain_length(graph, b).total_cmp(&chain_length(graph, a)))
        .then_with(|| ka.1.cmp(kb.1))
}

/// The chains of through roads, in placement order: by rank (Asf1, Asf2, City, Asf3, small street, Grav, Mud),
/// then longest first, then by id.
///
/// At each crossing the two arms of the same family whose way through turns least, if less than 45° (at a node
/// with only two arms: at most [`TWO_ARM_PAIR_MAX_DEG`]), are one
/// through road. The other arms start or end there.
#[must_use]
pub fn chains(graph: &RoadGraph) -> Vec<Chain> {
    chains_with(graph, &rings(graph))
}

/// [`chains`] with `rings` taken as the roundabouts: at every node of a ring its two ring arms are one
/// through road, whatever their angle, so that a ring is one closed chain.
#[must_use]
pub fn chains_with(graph: &RoadGraph, rings: &[Ring]) -> Vec<Chain> {
    let partner = through_pairs(graph, rings);
    let mut visited = vec![false; graph.stretches.len()];
    let mut found: Vec<Chain> = Vec::new();
    for s in 0..graph.stretches.len() {
        if visited.get(s).copied().unwrap_or(true) {
            continue;
        }
        // go back to the head: enter stretch `head.0` at its start (`head.1`) or its end
        let mut head: Arm = (s, true);
        for _ in 0..=graph.stretches.len() {
            let Some(&(t, t_arm)) = partner.get(&head) else {
                break;
            };
            let before = (t, !t_arm);
            if before == (s, true) {
                // the loop is closed: start where we began
                break;
            }
            head = before;
        }
        let mut links = Vec::new();
        let mut enter = head;
        loop {
            if visited.get(enter.0).copied().unwrap_or(true) {
                break;
            }
            if let Some(v) = visited.get_mut(enter.0) {
                *v = true;
            }
            links.push(ChainLink {
                stretch: enter.0,
                reversed: !enter.1,
            });
            match partner.get(&(enter.0, !enter.1)) {
                Some(&next) => enter = next,
                None => break,
            }
        }
        found.push(Chain { links });
    }
    let length = |c: &Chain| chain_length(graph, c);
    let key = |c: &Chain| {
        let first = c.links.first().and_then(|l| graph.stretches.get(l.stretch));
        (
            chain_rank(graph, c),
            first.map_or(String::new(), |s| s.id.clone()),
        )
    };
    found.sort_by(|a, b| {
        key(a)
            .0
            .cmp(&key(b).0)
            .then_with(|| length(b).total_cmp(&length(a)))
            .then_with(|| key(a).1.cmp(&key(b).1))
    });
    found
}

/// The road each stretch of a graph belongs to: the chain of through roads [`chains`] puts it in.
///
/// A placed piece carries the id of the stretch its middle lies in, so a stretch shorter than a piece is in no
/// piece of its own: the pieces that cover it start in the stretches it continues (a 5 m tunnel under a bridge is
/// covered by the pieces of the road on either side). What a bridge over a road below, and the height solve under
/// it, look for at a crossing is therefore the road through the stretch, not the stretch itself.
#[derive(Debug, Clone, Default)]
pub(crate) struct Roads {
    /// The chain each stretch belongs to, by stretch id.
    chain: BTreeMap<String, usize>,
    /// The ids of the stretches of each chain.
    ids: Vec<Vec<String>>,
}

impl Roads {
    /// The roads of `graph`, by [`chains`]: the stretches that continue each other at their two-arm nodes.
    pub(crate) fn of(graph: &RoadGraph) -> Roads {
        let mut roads = Roads::default();
        for chain in chains(graph) {
            let ids: Vec<String> = chain
                .links
                .iter()
                .filter_map(|link| graph.stretches.get(link.stretch))
                .map(|s| s.id.clone())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let index = roads.ids.len();
            for id in &ids {
                roads.chain.insert(id.clone(), index);
            }
            roads.ids.push(ids);
        }
        roads
    }

    /// The ids of the stretches of the road through `id`, `id` first; just `id` where the graph does not know it.
    pub(crate) fn through(&self, id: &str) -> Vec<String> {
        let mut ids = self
            .chain
            .get(id)
            .and_then(|c| self.ids.get(*c))
            .cloned()
            .unwrap_or_default();
        ids.retain(|other| other != id);
        ids.insert(0, id.to_string());
        ids
    }

    /// Whether the slot of a placed piece (its stretch id, a `<lower>|<higher>` junction pair or a `/before` part)
    /// is the stretch `id` or another stretch of the road through it.
    pub(crate) fn holds(&self, slot: &str, id: &str) -> bool {
        let chain = self.chain.get(id);
        slot.split('|').any(|part| {
            part == id
                || chain
                    .zip(self.chain.get(part))
                    .is_some_and(|(one, other)| one == other)
        })
    }
}

/// A part of a stretch that is to be a bridge, in metres along the stretch from its start.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeSpan {
    /// Index into [`RoadGraph::stretches`].
    pub stretch: usize,
    /// Where the bridge starts.
    pub from_m: f64,
    /// Where the bridge ends.
    pub to_m: f64,
}

/// A span shorter than this is dropped, a remainder shorter than this is not a piece.
pub(crate) const EPS_M: f64 = 1e-6;
/// A span stops this far short of a junction, a dead end or a bend.
const CLEARANCE_M: f64 = 1.0;

/// A polyline.
type Points = Vec<(f64, f64)>;

/// The length of `points` along its segments, in metres.
#[must_use]
pub fn polyline_length(points: &[(f64, f64)]) -> f64 {
    points
        .windows(2)
        .map(|p| match p {
            [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum()
}

/// The part of `points` between the distances `from` and `to` along it, with interpolated ends.
pub(crate) fn slice_points(points: &[(f64, f64)], from: f64, to: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut at = 0.0;
    for w in points.windows(2) {
        let &[a, b] = w else { continue };
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        let (s0, s1) = (at, at + seg);
        at = s1;
        if s1 < from || s0 > to || seg <= 0.0 {
            continue;
        }
        let lerp = |d: f64| {
            let f = ((d - s0) / seg).clamp(0.0, 1.0);
            (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
        };
        let mut candidates = Vec::with_capacity(2);
        if out.is_empty() {
            candidates.push(lerp(from));
        }
        if to <= s1 {
            candidates.push(lerp(to));
        } else {
            candidates.push(b);
        }
        for p in candidates {
            if out.last() != Some(&p) {
                out.push(p);
            }
        }
        if to <= s1 {
            break;
        }
    }
    out
}

/// A node id above all the ids in `graph`.
pub(crate) fn first_free_node(graph: &RoadGraph) -> i64 {
    graph
        .stretches
        .iter()
        .flat_map(|s| [s.start, s.end])
        .max()
        .map_or(1, |m| m.saturating_add(1))
}

/// The part of stretch `i`, in metres along it, that a span may cover: an end where the road goes on straight
/// beyond the stretch ([`straight_room`] is not 0 there) may be reached; a junction, a dead end, another bridge or
/// a bend right after the end is kept 1 m clear. `None` for a stretch that is not in the graph.
pub(crate) fn span_room(graph: &RoadGraph, i: usize) -> Option<(f64, f64)> {
    let s = graph.stretches.get(i)?;
    let (before, after) = straight_room(graph, i);
    let lo = if before > 0.0 { 0.0 } else { CLEARANCE_M };
    let hi = polyline_length(&s.points) - if after > 0.0 { 0.0 } else { CLEARANCE_M };
    Some((lo, hi))
}

/// Whether stretch `s` is an OpenStreetMap bridge that is built from its own part (panels, a model or a chain of
/// models along a curve): no span is cut from it. A fill and an embankment are plain road.
pub(crate) fn built_as_bridge(s: &Stretch) -> bool {
    s.bridge_kind.as_ref().is_some_and(|k| {
        matches!(
            k,
            BridgeKind::Panels { .. } | BridgeKind::Model { .. } | BridgeKind::Curve { .. }
        )
    })
}

/// The graph with the spans cut out of their stretches as bridge stretches. The part before the first
/// span keeps the stretch's id; a span is `<id>/bridge<n>` and the road after it `<id>/after<n>`, `n`
/// counted from the stretch's start. A span stops 1 m before a crossing with
/// three or more stretches, the end of a dead end, another bridge or a bend right after the stretch's end.
/// Overlapping spans are merged. Spans on bridges, on OpenStreetMap bridges built from their own part and on
/// tunnels are ignored; the cut pieces have no [`Stretch::bridge_kind`].
///
/// The new ends get node ids above all others, in the order of the stretches and along each stretch, so
/// the result does not depend on anything else. A cut piece is therefore not always in the canonical
/// direction (lower node id first) that [`build_graph`] gives its stretches; it keeps the direction of
/// the stretch it was cut from.
#[must_use]
pub fn with_bridge_spans(graph: &RoadGraph, spans: &[BridgeSpan]) -> RoadGraph {
    with_bridge_spans_from(graph, spans, 0)
}

/// What [`with_water_spans`] made of the roads.
#[derive(Debug, Clone)]
pub struct WaterCut {
    /// The graph, cut once for all its spans.
    pub graph: RoadGraph,
    /// The ids of the bridge pieces that stand over water.
    pub over_water: BTreeSet<String>,
    /// The ids of the bridge pieces that do not.
    pub dry: BTreeSet<String>,
    /// For every stretch cut for water, its id and the ids of the road pieces cut from it.
    pub roads: BTreeMap<String, Vec<String>>,
}

/// Spans over water and other spans that are less than this apart on a stretch are one bridge, in metres: the
/// shortest road piece would not fit between them.
pub const WATER_SPAN_GAP_M: f64 = 6.0;

/// [`with_bridge_spans`] with the spans over water (`water`) cut in the same go as the other `spans`, so that the
/// ids of the pieces are counted once.
///
/// Unlike another span, a span over water reaches the end of its stretch wherever the road goes on there, whatever the
/// turn, so that the bridge has no gap over the bed; and it is made one with any span less than
/// [`WATER_SPAN_GAP_M`] from it. The road left of an embankment that is cut stays marked as one. With no `water`
/// the graph is the one [`with_bridge_spans`] makes.
#[must_use]
pub fn with_water_spans(graph: &RoadGraph, spans: &[BridgeSpan], water: &[BridgeSpan]) -> WaterCut {
    cut_spans(graph, spans, water, 0)
}

/// The first node id the pieces cut from the rails get ([`rails_with_bridge_spans`]): far above any id the roads' own
/// cuts ([`with_bridge_spans`]) hand out, so that a rail's new node is never a road's.
pub const RAIL_CUT_NODE_BASE: i64 = 1 << 52;

/// The rails with the spans cut out of their stretches as bridge stretches, as [`with_bridge_spans`] does for roads
/// (`spans` index [`Rails::stretches`]). The new ends get node ids from [`RAIL_CUT_NODE_BASE`] up, so that they cannot
/// meet the ones the roads' spans add.
#[must_use]
pub fn rails_with_bridge_spans(rails: &Rails, spans: &[BridgeSpan]) -> Rails {
    let stretches = rails.stretches.clone();
    let graph = RoadGraph {
        crossings: crossings(&stretches),
        stretches,
    };
    let stretches = with_bridge_spans_from(&graph, spans, RAIL_CUT_NODE_BASE).stretches;
    // a part cut from a stretch (`<id>/bridgeN`, `<id>/afterN`) takes the OpenStreetMap line of the stretch it came from
    let mut osm_lines = rails.osm_lines.clone();
    for stretch in &stretches {
        let mut parent = stretch.id.as_str();
        while !osm_lines.contains_key(&stretch.id)
            && let Some((up, _)) = parent.rsplit_once('/')
        {
            parent = up;
            if let Some(line) = rails.osm_lines.get(parent) {
                osm_lines.insert(stretch.id.clone(), line.clone());
            }
        }
    }
    Rails {
        stretches,
        shared: rails.shared.clone(),
        osm_lines,
        drawn_roads: rails.drawn_roads.clone(),
        interrupted: rails.interrupted.clone(),
    }
}

/// The rails as a graph of their own, for the questions a road graph answers (the room of a bridge).
pub(crate) fn rail_graph(rails: &Rails) -> RoadGraph {
    let stretches = rails.stretches.clone();
    RoadGraph {
        crossings: crossings(&stretches),
        stretches,
    }
}

/// [`with_bridge_spans`] with the new nodes numbered from at least `min_node`.
fn with_bridge_spans_from(graph: &RoadGraph, spans: &[BridgeSpan], min_node: i64) -> RoadGraph {
    cut_spans(graph, spans, &[], min_node).graph
}

/// [`with_water_spans`] with the new nodes numbered from at least `min_node`.
#[expect(clippy::too_many_lines, reason = "the one walk that cuts a stretch")]
fn cut_spans(
    graph: &RoadGraph,
    spans: &[BridgeSpan],
    water: &[BridgeSpan],
    min_node: i64,
) -> WaterCut {
    let mut next_node = first_free_node(graph).max(min_node);
    let mut stretches: Vec<Stretch> = Vec::new();
    let mut over_water = BTreeSet::new();
    let mut dry = BTreeSet::new();
    let mut roads: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        let total = polyline_length(&s.points);
        let within = |list: &[BridgeSpan], (lo, hi): (f64, f64), wet: bool| {
            list.iter()
                .filter(|sp| sp.stretch == i && sp.from_m.is_finite() && sp.to_m.is_finite())
                .map(|sp| (sp.from_m.max(lo), sp.to_m.min(hi), wet))
                .filter(|(f, t, _)| t - f > EPS_M)
                .collect::<Vec<_>>()
        };
        let mut mine = within(spans, span_room(graph, i).unwrap_or((0.0, total)), false);
        let goes_on = |at_start: bool| crate::bridgekind::continuation(graph, i, at_start).is_ok();
        let clear = |on: bool| if on { 0.0 } else { CLEARANCE_M };
        let wet = within(
            water,
            (clear(goes_on(true)), total - clear(goes_on(false))),
            true,
        );
        let cut_for_water = !wet.is_empty();
        mine.extend(wet);
        if s.bridge || s.tunnel || built_as_bridge(s) || mine.is_empty() {
            stretches.push(s.clone());
            continue;
        }
        mine.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut merged: Vec<(f64, f64, bool)> = Vec::new();
        for (f, t, wet) in mine {
            match merged.last_mut() {
                Some(last)
                    if f <= last.1
                        + if wet || last.2 {
                            WATER_SPAN_GAP_M
                        } else {
                            EPS_M
                        } =>
                {
                    last.1 = last.1.max(t);
                    last.2 |= wet;
                }
                _ => merged.push((f, t, wet)),
            }
        }
        let embankment = s
            .bridge_kind
            .clone()
            .filter(|k| cut_for_water && *k == BridgeKind::Embankment);
        let mut node = s.start;
        let mut cursor = 0.0;
        let mut piece = |from: f64, to: f64, id: String, bridge: bool, node: &mut i64| {
            let end = if to >= total - EPS_M {
                s.end
            } else {
                let n = next_node;
                next_node = next_node.saturating_add(1);
                n
            };
            if cut_for_water && !bridge {
                roads.entry(s.id.clone()).or_default().push(id.clone());
            }
            stretches.push(
                Stretch {
                    id,
                    bridge,
                    points: slice_points(&s.points, from, to),
                    start: *node,
                    end,
                    bridge_kind: embankment.clone().filter(|_| !bridge),
                    bridge_offset: 0.0,
                    ..s.clone()
                }
                .rescaled(total),
            );
            *node = end;
        };
        for (k, &(f, t, wet)) in merged.iter().enumerate() {
            if f - cursor > EPS_M {
                let id = if k == 0 {
                    s.id.clone()
                } else {
                    format!("{}/after{}", s.id, k - 1)
                };
                piece(cursor, f, id, false, &mut node);
            }
            let id = format!("{}/bridge{k}", s.id);
            if wet { &mut over_water } else { &mut dry }.insert(id.clone());
            piece(f, t, id, true, &mut node);
            cursor = t;
        }
        if total - cursor > EPS_M {
            let id = format!("{}/after{}", s.id, merged.len() - 1);
            piece(cursor, total, id, false, &mut node);
        }
    }
    stretches.sort_by(|a, b| a.id.cmp(&b.id));
    let crossings = crossings(&stretches);
    WaterCut {
        graph: RoadGraph {
            stretches,
            crossings,
        },
        over_water,
        dry,
        roads,
    }
}

/// Splits `points` at distance `d` from its start into the part up to there and the part from there.
fn split_points(points: &[(f64, f64)], d: f64) -> (Points, Points) {
    let total = polyline_length(points);
    (
        slice_points(points, 0.0, d),
        slice_points(points, d, total.max(d)),
    )
}

/// Moves `t` metres of stretch `n`, from the crossing at its `bridge_at_start` side of bridge `i`, over to
/// the bridge. The crossings are not updated.
pub(crate) fn grow_into(graph: &mut RoadGraph, i: usize, bridge_at_start: bool, n: usize, t: f64) {
    if t <= EPS_M {
        return;
    }
    let Some(bridge) = graph.stretches.get(i) else {
        return;
    };
    let node = if bridge_at_start {
        bridge.start
    } else {
        bridge.end
    };
    let Some(neighbour) = graph.stretches.get(n) else {
        return;
    };
    let from_node = neighbour.start == node;
    let neighbour_ways = neighbour.made_of();
    let mut away = neighbour.points.clone();
    if !from_node {
        away.reverse();
    }
    let (mut head, mut rest) = split_points(&away, t);
    if !from_node {
        rest.reverse();
    }
    // the metres of the part that moves to the bridge go with it
    let mut moved = (0.0, 0.0);
    if let Some(s) = graph.stretches.get_mut(n) {
        let before = (polyline_length(&s.points), s.paved_m, s.unpaved_m);
        s.points = rest;
        s.rescale(before.0);
        moved = (before.1 - s.paved_m, before.2 - s.unpaved_m);
    }
    if let Some(b) = graph.stretches.get_mut(i) {
        // the moved metres are the neighbour's: the bridge is made of its ways as well
        let mut ways = b.made_of();
        ways.extend(neighbour_ways);
        ways.sort_unstable();
        ways.dedup();
        b.ways = ways;
        b.paved_m += moved.0;
        b.unpaved_m += moved.1;
        if bridge_at_start {
            head.reverse();
            head.extend(b.points.iter().skip(1).copied());
            b.points = head;
        } else {
            b.points.pop();
            b.points.extend(head);
        }
    }
}

/// Moves the last `t` metres of bridge `i` at its `bridge_at_start` side over to stretch `n`, the road beyond that end: the
/// reverse of [`grow_into`]. The node keeps its id and moves to the new end. The crossings are not updated.
pub(crate) fn shrink_into(
    graph: &mut RoadGraph,
    i: usize,
    bridge_at_start: bool,
    n: usize,
    t: f64,
) {
    let Some(bridge) = graph.stretches.get(i) else {
        return;
    };
    let length = polyline_length(&bridge.points);
    if t <= EPS_M || t >= length {
        return;
    }
    let node = if bridge_at_start {
        bridge.start
    } else {
        bridge.end
    };
    // the bridge's line from this end inwards: the part that moves, and the part that stays
    let mut inward = bridge.points.clone();
    if !bridge_at_start {
        inward.reverse();
    }
    let (given, mut kept) = split_points(&inward, t);
    if !bridge_at_start {
        kept.reverse();
    }
    let Some(neighbour) = graph.stretches.get(n) else {
        return;
    };
    let from_node = neighbour.start == node;
    let mut away = neighbour.points.clone();
    if !from_node {
        away.reverse();
    }
    // the road beyond now starts where the bridge ends: the part given, from the new end outwards, then its own line
    let mut longer: Points = given.iter().rev().copied().collect();
    longer.extend(away.iter().skip(1).copied());
    if !from_node {
        longer.reverse();
    }
    let mut moved = (0.0, 0.0);
    if let Some(b) = graph.stretches.get_mut(i) {
        let before = (polyline_length(&b.points), b.paved_m, b.unpaved_m);
        b.points = kept;
        b.rescale(before.0);
        moved = (before.1 - b.paved_m, before.2 - b.unpaved_m);
    }
    if let Some(s) = graph.stretches.get_mut(n) {
        s.paved_m += moved.0;
        s.unpaved_m += moved.1;
        s.points = longer;
    }
}

/// Two roads along each other for at least this long are one road drawn twice.
pub const DUPLICATE_MIN_M: f64 = 25.0;
/// Two roads whose headings differ by more than this (in degrees, a road and its reverse count as equal)
/// are no duplicates.
pub const DUPLICATE_MAX_HEADING_DEG: f64 = 15.0;
/// The distance between the points where a stretch is compared with the roads that rank higher.
pub(crate) const DUPLICATE_STEP_M: f64 = 1.0;
/// A leaving point closer than this to another on the same stretch is the same node.
const LEAVE_MERGE_M: f64 = 0.01;

/// A part of a road that is dropped because a higher-ranked road runs along it.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedDuplicate {
    /// The id of the stretch the part was dropped from.
    pub stretch: String,
    /// The id of the stretch that stays.
    pub kept: String,
    /// Where the dropped part starts, in metres along the original stretch.
    pub from_m: f64,
    /// Where it ends.
    pub to_m: f64,
    /// The middle of the dropped part, in map metres.
    pub at: (f64, f64),
}

/// A part of a stretch that stays, which the lower-ranked stretches are compared with.
pub(crate) struct KeptPiece {
    pub(crate) stretch: usize,
    chain: usize,
    /// Metres along the original stretch where this piece starts.
    offset: f64,
    pub(crate) points: Vec<(f64, f64)>,
    /// The width of its family.
    width: f64,
    /// Bridge and tunnel: only like is compared with like.
    class: (bool, bool),
    pub(crate) min: (f64, f64),
    pub(crate) max: (f64, f64),
}

impl KeptPiece {
    /// The whole of stretch `index` (`s`) as a piece to be compared with: for the clean-up of the graph, which
    /// looks for lower roads beside it.
    pub(crate) fn whole(index: usize, s: &Stretch, width: f64) -> KeptPiece {
        let (min, max) = bounds(&s.points);
        KeptPiece {
            stretch: index,
            chain: 0,
            offset: 0.0,
            points: s.points.clone(),
            width,
            class: (s.bridge, s.tunnel),
            min,
            max,
        }
    }
}

/// Where a point of a lower road lies on a higher one.
#[derive(Clone, Copy)]
pub(crate) struct Hit {
    pub(crate) stretch: usize,
    /// Metres along the original stretch.
    pub(crate) along: f64,
    pub(crate) at: (f64, f64),
}

/// A part of a stretch to be dropped.
pub(crate) struct Run {
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) first: Hit,
    pub(crate) last: Hit,
    /// The stretch's start is joined to the road at `first` although the part begins at it (the clean-up of the
    /// graph: another stretch that met the part there goes on to the road). Never set by the duplicate drop.
    pub(crate) join_start: bool,
    /// The same for the stretch's end and `last`.
    pub(crate) join_end: bool,
}

/// A node that a cut made on a road for the end of a dropped part (see [`cut_runs_named`]).
pub(crate) struct Joint {
    /// The stretch whose part was dropped.
    pub(crate) stretch: usize,
    /// Whether it is the stretch's end (else its start).
    pub(crate) at_end: bool,
    /// The node on the road.
    pub(crate) node: i64,
    /// Where it is, in map metres.
    pub(crate) at: (f64, f64),
}

/// The node where a lower road leaves a higher one.
struct Leave {
    stretch: usize,
    along: f64,
    node: i64,
    at: (f64, f64),
    /// The higher stretch has to be cut here (not at one of its ends).
    split: bool,
}

/// What happens to a stretch when it is rebuilt.
enum Mark {
    Split {
        along: f64,
        node: i64,
    },
    Drop {
        from: f64,
        to: f64,
        before: Option<(i64, (f64, f64))>,
        after: Option<(i64, (f64, f64))>,
    },
}

impl Mark {
    fn start(&self) -> f64 {
        match self {
            Mark::Split { along, .. } => *along,
            Mark::Drop { from, .. } => *from,
        }
    }
}

pub(crate) fn bounds(points: &[(f64, f64)]) -> Bounds {
    let mut min = (f64::INFINITY, f64::INFINITY);
    let mut max = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in points {
        min = (min.0.min(p.0), min.1.min(p.1));
        max = (max.0.max(p.0), max.1.max(p.1));
    }
    (min, max)
}

/// A point of a stretch that is compared with the higher roads.
pub(crate) struct Sample {
    /// Metres along the stretch.
    pub(crate) along: f64,
    pub(crate) at: (f64, f64),
    /// The unit direction of the segment it lies on.
    pub(crate) dir: (f64, f64),
}

/// The points at every `DUPLICATE_STEP_M` along `points` and at its end.
pub(crate) fn samples(points: &[(f64, f64)]) -> Vec<Sample> {
    let mut out = Vec::new();
    let total = polyline_length(points);
    let mut at = 0.0;
    let mut next = 0.0;
    for w in points.windows(2) {
        let &[a, b] = w else { continue };
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        if seg <= 0.0 {
            continue;
        }
        let dir = ((b.0 - a.0) / seg, (b.1 - a.1) / seg);
        while next < at + seg {
            let f = (next - at) / seg;
            out.push(Sample {
                along: next,
                at: (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f),
                dir,
            });
            next += DUPLICATE_STEP_M;
        }
        at += seg;
        if (at - total).abs() < EPS_M && out.last().is_some_and(|last| at - last.along > EPS_M) {
            out.push(Sample {
                along: at,
                at: b,
                dir,
            });
        }
    }
    out
}

/// The nearest point of the kept pieces within half the narrower width, on a segment whose direction is
/// within [`DUPLICATE_MAX_HEADING_DEG`] of `dir`.
fn nearest_hit(at: (f64, f64), dir: (f64, f64), width: f64, pieces: &[&KeptPiece]) -> Option<Hit> {
    let aligned = DUPLICATE_MAX_HEADING_DEG.to_radians().cos();
    nearest_hit_within(
        at,
        dir,
        &|piece| width.min(piece.width) / 2.0,
        aligned,
        pieces,
    )
    .map(|(_, hit)| hit)
}

/// The nearest point of the kept pieces within `reach(piece)` of `at`, on a segment whose direction makes an angle
/// of at least `cos_limit` (the cosine of the angle) with `dir`, and its distance. The duplicate drop looks within half the narrower
/// width; the clean-up of the graph looks further, for lower roads beside a road.
pub(crate) fn nearest_hit_within(
    at: (f64, f64),
    dir: (f64, f64),
    reach: &dyn Fn(&KeptPiece) -> f64,
    cos_limit: f64,
    pieces: &[&KeptPiece],
) -> Option<(f64, Hit)> {
    let mut best: Option<(f64, Hit)> = None;
    for piece in pieces {
        let half = reach(piece);
        if at.0 < piece.min.0 - half
            || at.0 > piece.max.0 + half
            || at.1 < piece.min.1 - half
            || at.1 > piece.max.1 + half
        {
            continue;
        }
        let mut along = 0.0;
        for pair in piece.points.windows(2) {
            let &[from, to] = pair else { continue };
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let len = dx.hypot(dy);
            if len <= 0.0 {
                continue;
            }
            let frac =
                (((at.0 - from.0) * dx + (at.1 - from.1) * dy) / (len * len)).clamp(0.0, 1.0);
            let foot = (from.0 + dx * frac, from.1 + dy * frac);
            let dist = (at.0 - foot.0).hypot(at.1 - foot.1);
            let aligned = (dir.0 * dx + dir.1 * dy).abs() / len >= cos_limit;
            if dist < half && aligned && best.is_none_or(|(nearest, _)| dist < nearest) {
                best = Some((
                    dist,
                    Hit {
                        stretch: piece.stretch,
                        along: piece.offset + along + len * frac,
                        at: foot,
                    },
                ));
            }
            along += len;
        }
    }
    best
}

/// The point `d` metres along `points`.
pub(crate) fn point_along(points: &[(f64, f64)], d: f64) -> (f64, f64) {
    slice_points(points, d, d)
        .first()
        .copied()
        .or_else(|| points.first().copied())
        .unwrap_or_default()
}

/// The runs of consecutive samples that have a hit and are at least [`DUPLICATE_MIN_M`] long.
fn duplicate_runs(samples: &[Sample], hits: &[Option<Hit>]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut start: Option<usize> = None;
    for k in 0..=samples.len() {
        let hit = hits.get(k).copied().flatten();
        match (start, hit) {
            (None, Some(_)) => start = Some(k),
            (Some(a), None) => {
                start = None;
                let b = k - 1;
                let (Some(first), Some(last)) = (
                    hits.get(a).copied().flatten(),
                    hits.get(b).copied().flatten(),
                ) else {
                    continue;
                };
                let (Some(from), Some(to)) = (samples.get(a), samples.get(b)) else {
                    continue;
                };
                if to.along - from.along >= DUPLICATE_MIN_M {
                    runs.push(Run {
                        from: from.along,
                        to: to.along,
                        first,
                        last,
                        join_start: false,
                        join_end: false,
                    });
                }
            }
            _ => {}
        }
    }
    runs
}

/// Drops the parts of lower-ranked roads that run along a higher-ranked road: one road drawn twice in the
/// source. Two stretches of different chains are one road when they run for at least [`DUPLICATE_MIN_M`]
/// closer than half the narrower road's width and within [`DUPLICATE_MAX_HEADING_DEG`] of each other; the
/// one that [`overlay_rank`] puts lower loses that part (equal family and length: the higher stretch id). A
/// part is compared with what stays of the higher roads, in order of rank.
///
/// The rest of a road that goes on after the dropped part ends on the kept road: the kept stretch is cut
/// there and the rest ends at the new crossing, so that the overlay rule of the placement meets them. Cut
/// pieces are named (`<id>`, then `<id>/rest<n>`, so they cannot collide with the
/// `/after<n>` pieces of [`with_bridge_spans`]) and the new nodes get ids above all others. Bridges are compared
/// only with bridges and tunnels only with tunnels; such a stretch is never cut: where it runs along a kept one
/// for [`DUPLICATE_MIN_M`] it is dropped whole. The dropped parts come sorted by stretch id and
/// position.
#[must_use]
pub fn drop_duplicates(graph: &RoadGraph) -> (RoadGraph, Vec<DroppedDuplicate>) {
    let (runs_of, mut dropped) = find_duplicates(graph);
    if dropped.is_empty() {
        return (graph.clone(), dropped);
    }
    dropped.sort_by(|x, y| {
        x.stretch
            .cmp(&y.stretch)
            .then(x.from_m.total_cmp(&y.from_m))
    });
    (cut_runs_named(graph, &runs_of, "rest").0, dropped)
}

/// A bridge or tunnel is never cut: if any part of it is to be dropped, all of it is.
fn whole(runs: &[Run], total: f64) -> Vec<Run> {
    match (runs.first(), runs.last()) {
        (Some(first), Some(last)) => vec![Run {
            from: 0.0,
            to: total,
            first: first.first,
            last: last.last,
            join_start: false,
            join_end: false,
        }],
        _ => Vec::new(),
    }
}

/// The parts to drop, by stretch, and their report, in order of rank.
fn find_duplicates(graph: &RoadGraph) -> (BTreeMap<usize, Vec<Run>>, Vec<DroppedDuplicate>) {
    let all = chains(graph);
    let mut chain_of = vec![0_usize; graph.stretches.len()];
    for (ci, c) in all.iter().enumerate() {
        for l in &c.links {
            if let Some(slot) = chain_of.get_mut(l.stretch) {
                *slot = ci;
            }
        }
    }
    let chain_index = |i: usize| chain_of.get(i).copied().unwrap_or(0);
    let mut order: Vec<usize> = (0..graph.stretches.len())
        .filter(|&i| graph.stretches.get(i).is_some_and(|s| s.points.len() >= 2))
        .collect();
    order.sort_by(|&x, &y| {
        match (all.get(chain_index(x)), all.get(chain_index(y))) {
            (Some(cx), Some(cy)) => overlay_rank(cx, cy, graph),
            _ => std::cmp::Ordering::Equal,
        }
        .then(x.cmp(&y))
    });
    let mut pieces: Vec<KeptPiece> = Vec::new();
    let mut runs_of: BTreeMap<usize, Vec<Run>> = BTreeMap::new();
    let mut dropped: Vec<DroppedDuplicate> = Vec::new();
    for &i in &order {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        let width = s.family.width_m();
        let (min, max) = bounds(&s.points);
        let here = chain_index(i);
        let class = (s.bridge, s.tunnel);
        let near: Vec<&KeptPiece> = pieces
            .iter()
            .filter(|k| {
                let reach = width.max(k.width) / 2.0;
                k.chain != here
                    && k.class == class
                    && k.min.0 <= max.0 + reach
                    && k.max.0 >= min.0 - reach
                    && k.min.1 <= max.1 + reach
                    && k.max.1 >= min.1 - reach
            })
            .collect();
        let sampled = samples(&s.points);
        let hits: Vec<Option<Hit>> = if near.is_empty() {
            Vec::new()
        } else {
            sampled
                .iter()
                .map(|sample| nearest_hit(sample.at, sample.dir, width, &near))
                .collect()
        };
        let mut runs = duplicate_runs(&sampled, &hits);
        let total = polyline_length(&s.points);
        if class != (false, false) {
            runs = whole(&runs, total);
        }
        let mut cursor = 0.0;
        let retain = |from: f64, to: f64, pieces: &mut Vec<KeptPiece>| {
            if to - from > EPS_M {
                let points = slice_points(&s.points, from, to);
                let (min, max) = bounds(&points);
                pieces.push(KeptPiece {
                    stretch: i,
                    chain: here,
                    offset: from,
                    points,
                    width,
                    class,
                    min,
                    max,
                });
            }
        };
        for run in &runs {
            retain(cursor, run.from, &mut pieces);
            cursor = run.to;
            let mid = f64::midpoint(run.from, run.to);
            let kept_id = sampled
                .iter()
                .position(|sample| sample.along >= mid)
                .and_then(|k| hits.get(k).copied().flatten())
                .and_then(|h| graph.stretches.get(h.stretch))
                .map(|k| k.id.clone())
                .unwrap_or_default();
            dropped.push(DroppedDuplicate {
                stretch: s.id.clone(),
                kept: kept_id,
                from_m: run.from,
                to_m: run.to,
                at: point_along(&s.points, mid),
            });
        }
        retain(cursor, total, &mut pieces);
        if !runs.is_empty() {
            runs_of.insert(i, runs);
        }
    }
    (runs_of, dropped)
}

/// The graph with the runs cut out of their stretches. The rest of a road ends on the road that stays, which
/// is cut there. The pieces that follow the first are named `<id>/<word><n>`. A run whose `join_start` or
/// `join_end` is set is also joined to the road at that end although it reaches the end of its stretch; the nodes
/// of all joints made that way are returned.
pub(crate) fn cut_runs_named(
    graph: &RoadGraph,
    runs_of: &BTreeMap<usize, Vec<Run>>,
    word: &str,
) -> (RoadGraph, Vec<Joint>) {
    let mut next_node = first_free_node(graph);
    // where the rest of a road meets the road that stays
    let mut leaves: Vec<Leave> = Vec::new();
    let mut leave_at = |hit: Hit, leaves: &mut Vec<Leave>| -> (i64, (f64, f64)) {
        if let Some(l) = leaves
            .iter()
            .find(|l| l.stretch == hit.stretch && (l.along - hit.along).abs() < LEAVE_MERGE_M)
        {
            return (l.node, l.at);
        }
        let Some(kept) = graph.stretches.get(hit.stretch) else {
            return (0, hit.at);
        };
        let length = polyline_length(&kept.points);
        let (node, split) = if hit.along <= EPS_M {
            (kept.start, false)
        } else if hit.along >= length - EPS_M {
            (kept.end, false)
        } else {
            let n = next_node;
            next_node = next_node.saturating_add(1);
            (n, true)
        };
        leaves.push(Leave {
            stretch: hit.stretch,
            along: hit.along,
            node,
            at: hit.at,
            split,
        });
        (node, hit.at)
    };
    let mut marks: BTreeMap<usize, Vec<Mark>> = BTreeMap::new();
    let mut joints: Vec<Joint> = Vec::new();
    for (&i, runs) in runs_of {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        let total = polyline_length(&s.points);
        for run in runs {
            let before =
                (run.from > EPS_M || run.join_start).then(|| leave_at(run.first, &mut leaves));
            let after =
                (run.to < total - EPS_M || run.join_end).then(|| leave_at(run.last, &mut leaves));
            for (joined, at_end, made) in
                [(run.join_start, false, before), (run.join_end, true, after)]
            {
                if let (true, Some((node, at))) = (joined, made) {
                    joints.push(Joint {
                        stretch: i,
                        at_end,
                        node,
                        at,
                    });
                }
            }
            marks.entry(i).or_default().push(Mark::Drop {
                from: run.from,
                to: run.to,
                before,
                after,
            });
        }
    }
    for l in leaves.iter().filter(|l| l.split) {
        marks.entry(l.stretch).or_default().push(Mark::Split {
            along: l.along,
            node: l.node,
        });
    }
    let mut stretches: Vec<Stretch> = Vec::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        let Some(mut list) = marks.remove(&i) else {
            stretches.push(s.clone());
            continue;
        };
        list.sort_by(|x, y| x.start().total_cmp(&y.start()));
        rebuild_stretch(s, &list, word, &mut stretches);
    }
    stretches.sort_by(|x, y| x.id.cmp(&y.id));
    let crossings = crossings(&stretches);
    (
        RoadGraph {
            stretches,
            crossings,
        },
        joints,
    )
}

/// A point in map metres.
type Point = (f64, f64);

/// Pushes the pieces that are left of `s` after the marks (sorted along it) are applied.
fn rebuild_stretch(s: &Stretch, list: &[Mark], word: &str, out: &mut Vec<Stretch>) {
    let total = polyline_length(&s.points);
    let mut cursor = 0.0;
    let mut node = s.start;
    let mut head: Option<Point> = None;
    let mut part = 0_usize;
    let mut emit = |from: f64,
                    to: f64,
                    ends: (i64, i64),
                    joins: (Option<Point>, Option<Point>),
                    part: usize| {
        if to - from <= EPS_M {
            return;
        }
        let mut points = slice_points(&s.points, from, to);
        if let Some(first) = joins.0 {
            points.insert(0, first);
        }
        if let Some(last) = joins.1 {
            points.push(last);
        }
        let id = if part == 0 {
            s.id.clone()
        } else {
            format!("{}/{word}{}", s.id, part - 1)
        };
        out.push(
            Stretch {
                id,
                points,
                start: ends.0,
                end: ends.1,
                ..s.clone()
            }
            .rescaled(total),
        );
    };
    for mark in list {
        match *mark {
            Mark::Split { along, node: n } => {
                emit(cursor, along, (node, n), (head, None), part);
                cursor = along;
                node = n;
                head = None;
            }
            Mark::Drop {
                from,
                to,
                before,
                after,
            } => {
                let (end, tail) = before.map_or((node, None), |(n, at)| (n, Some(at)));
                emit(cursor, from, (node, end), (head, tail), part);
                cursor = to;
                (node, head) = after.map_or((s.end, None), |(n, at)| (n, Some(at)));
            }
        }
        part += 1;
    }
    emit(cursor, total, (node, s.end), (head, None), part);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stretch(points: Vec<(f64, f64)>, paved_m: f64) -> Stretch {
        Stretch {
            service: false,
            id: "1:1-2".to_string(),
            family: Family::Asf3,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            points,
            start: 1,
            end: 2,
            bridge_kind: None,
            bridge_offset: 0.0,
            use_sidepath: false,
            oneway: Oneway::No,
            paved_m,
            unpaved_m: 0.0,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: RoadLook::Own,
            path: false,
            ways: Vec::new(),
        }
    }

    /// A road of `family` through `nodes`, a tunnel if `tunnel` (which keeps it a stretch of its own), for the
    /// fixtures that only need the graph's shape.
    fn way(
        id: i64,
        family: Family,
        nodes: &[i64],
        points: &[(f64, f64)],
        tunnel: bool,
    ) -> crate::features::Feature {
        crate::features::Feature {
            id: format!("osm/way/{id}/0"),
            way_id: id,
            source: crate::features::Source::Osm,
            kind: crate::features::FeatureKind::Road {
                service: false,
                family,
                drivable: true,
                bridge: false,
                tunnel,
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
                look: RoadLook::Own,
            },
            points: points.to_vec(),
            nodes: nodes.to_vec(),
        }
    }

    #[test]
    fn a_stretch_is_found_by_the_pieces_of_the_road_through_it() {
        // three 5 m stretches of one track end to end, and another track that forks off the middle node: a piece of
        // the road is longer than one stretch, so the middle one is in no piece of its own, but it is on the road
        // through the stretches on either side
        // the middle way is a tunnel, which keeps it a stretch of its own (a short tunnel under a bridge is opened
        // later, and is a plain road of the graph when the pieces are looked at)
        let g = build_graph(&[
            way(1, Family::Mud, &[1, 2], &[(0.0, 0.0), (0.0, 5.0)], false),
            way(2, Family::Mud, &[2, 3], &[(0.0, 5.0), (0.0, 10.0)], true),
            way(3, Family::Mud, &[3, 4], &[(0.0, 10.0), (0.0, 15.0)], false),
            way(
                4,
                Family::Asf3,
                &[3, 5],
                &[(0.0, 10.0), (20.0, 10.0)],
                false,
            ),
        ]);
        let roads = Roads::of(&g);
        let middle = "2:2-3";
        // the stretches on either side are pieces of the same road
        assert!(roads.holds("1:1-2", middle), "{:?}", roads.through(middle));
        assert!(roads.holds("2:2-3", middle));
        // another road is not, and neither is the junction pair of the other road with the middle one
        assert!(!roads.holds("4:3-5", middle));
        assert!(!roads.holds("1:1-2", "4:3-5"));
        // a piece of another road split at a bridge's end is no piece of this one
        assert!(!roads.holds("1:1-2/before", middle));
        // the road through a stretch is that stretch first, so that callers can look at its own pieces first
        assert_eq!(
            roads.through(middle).first().map(String::as_str),
            Some(middle)
        );
        // a stretch the graph does not know is its own road
        assert_eq!(roads.through("9:9-9"), vec!["9:9-9".to_string()]);
    }

    #[test]
    fn a_line_that_is_not_finite_leaves_no_nan_in_the_metres() {
        for paved in [0.0, 50.0] {
            let mut s = stretch(vec![(0.0, 0.0), (f64::NAN, 0.0)], paved);
            s.rescale(100.0);
            assert!(
                s.paved_m.abs() < 1e-12 && s.unpaved_m.abs() < 1e-12,
                "{s:?}"
            );
            let mut s = stretch(vec![(0.0, 0.0), (f64::INFINITY, 0.0)], paved);
            s.rescale(100.0);
            assert!(
                s.paved_m.abs() < 1e-12 && s.unpaved_m.abs() < 1e-12,
                "{s:?}"
            );
        }
    }
}
