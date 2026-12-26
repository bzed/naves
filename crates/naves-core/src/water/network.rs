// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The flow network of the water of a map (spec 2026-11-28, 5.4): the reaches a waterway is made of, the lakes they
//! flow into, and the places where water joins.
//!
//! OpenStreetMap's way direction is the direction of the flow. The ways are joined by their node ids: a node two ways
//! share is a junction, and the ways are cut there, so that a reach always ends where the water joins or splits. A way
//! that is drawn against the terrain — the ground at its end stands higher than at its start, so it rises along its
//! whole length — is turned and reported (`waterway_reversed`).
//!
//! A loop that splits and rejoins is no loop: that is a braid, it stays, and its two branches are solved against each
//! other (the lower of their levels wins at the rejoin, plan Task 4). A loop that leads back into itself has no mouth
//! and is cut at the reach that fights the terrain most, which is marked as [`Reach::cut`] and reported
//! (`waterway_loop_cut`); a loop is looked for on the nodes, so one through a side branch is cut like any other.
//!
//! A waterway in a tunnel (`tunnel=*` other than `culvert`) carries no water at the surface and is left out
//! (`waterway_tunnel_omitted`); a culvert runs on under a road at its level and keeps its reach, with the run it lies
//! in as a [`Reach::culverts`] entry.

use std::collections::{BTreeMap, BTreeSet};

use crate::corridor::{Channel, Obstacle, Pt, WaterClass};
use crate::features::{Feature, FeatureKind, RiverAreas, WaterLine, WaterStep};
use crate::heightmap::Heightmap;
use crate::rail::point_along;
use crate::railgraph::nearest_on_segment;
use crate::roadnet::NO_NODE;
use crate::validate::{Rule, Violation};
use crate::water::{
    LAKE_MIN_INSIDE_M, LAKE_SHORE_TOLERANCE_M, WATER_AREA_MARGIN_M, WATERWAY_MIN_RISE_M, WaterArea,
    WaterAreaKind,
};

/// What a reach flows into: another reach, or a lake.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeRef {
    /// A reach, at the share of its length where the water enters it. A reach is cut where water joins it, so this is
    /// its start today; the share is there for a reach that was moved and joined elsewhere.
    Reach(String, f64),
    /// A lake, a pond or a reservoir: the reach ends in its water.
    Lake(String),
}

/// One reach of the network: a waterway piece between two junctions, or a whole waterway.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// The id the corridor step gives the member of this line: `<way>#<n>` for a whole piece of a way, and
    /// `<way>#<n>/<k>` for the `k`-th of the pieces a junction cut it into. A culvert has no member of the corridor step
    /// (it leaves tunnels out); its id is the one it would have there.
    pub id: String,
    /// Its class, and so its cross-section (spec 5.4).
    pub class: WaterClass,
    /// Its line in map metres, from where the water enters to where it leaves.
    pub points: Vec<Pt>,
    /// Its cross-section: the bed of its class, or the width of the area of a river it lies in.
    pub channel: Channel,
    /// The OpenStreetMap nodes at its two ends.
    pub nodes: [i64; 2],
    /// It lies in the area of a river: it does not move, and its width is the area's (spec 5.4).
    pub in_area: bool,
    /// Where its water goes.
    pub downstream: Option<NodeRef>,
    /// The steps on it — a waterfall, a weir, a dam, a lock gate, a ford — as a share of its length (0 to 1) with a
    /// waterfall's height. A share stays on the line when [`FlowNetwork::with_lines`] moves it.
    pub steps: Vec<(f64, WaterStep, Option<f64>)>,
    /// The runs of it that lie in a culvert, as a share of its length.
    pub culverts: Vec<(f64, f64)>,
    /// The water is cut here: it does not run on, because the reach is where a loop of the water that leads back into
    /// itself was cut, or where the drawn direction stands and the level solve cuts the bed instead. A cut is no mouth:
    /// the level solve reads it as the end of a line it follows, and reports it (`waterway_loop_cut`).
    pub cut: bool,
}

impl Reach {
    /// The length of the reach in metres.
    #[must_use]
    pub fn length_m(&self) -> f64 {
        self.points
            .windows(2)
            .map(|pair| match pair {
                &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
                _ => 0.0,
            })
            .sum()
    }

    /// Whether the place `along_m` metres from its start lies in a run of it that OpenStreetMap draws in a culvert, within
    /// half a metre of one: no water is at the surface there.
    #[must_use]
    pub fn in_culvert(&self, along_m: f64) -> bool {
        let length = self.length_m();
        self.culverts
            .iter()
            .any(|&(from, to)| along_m >= from * length - 0.5 && along_m <= to * length + 0.5)
    }

    /// The place at `share` of the reach's length, by the same measure as [`Reach::length_m`].
    #[must_use]
    pub fn at(&self, share: f64) -> Option<Pt> {
        let total = self.length_m();
        if !total.is_finite() || total <= 0.0 || !share.is_finite() {
            return self.points.first().copied();
        }
        let mut met = 0.0;
        let want = share.clamp(0.0, 1.0) * total;
        for pair in self.points.windows(2) {
            let &[a, b] = pair else {
                continue;
            };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if length > 0.0 && met + length >= want {
                let t = ((want - met) / length).clamp(0.0, 1.0);
                return Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
            met += length;
        }
        self.points.last().copied()
    }
}

/// An area of still water that the network knows as a node: a lake, a pond, a reservoir — or an area of a river,
/// which is no node of its own and has no level, but which the corridor step keeps clear of and whose reaches do not
/// move.
#[derive(Debug, Clone, PartialEq)]
pub struct Lake {
    /// The id it has in OpenStreetMap.
    pub id: String,
    /// Its outline in map metres, closed.
    pub outline: Vec<Pt>,
    /// The parts of the ring a level is read from, in outline order: the outline's own edges where they lie on the map,
    /// so that a lake the map edge cuts is measured only where there is ground under it, and no level is read from an
    /// edge along the cut. A lake the map edge crosses twice has two parts; one it does not cut at all has one, its
    /// outline as it is. Empty for the area of a river, which has no level of its own (plan Task 4).
    pub level_from: Vec<Vec<Pt>>,
    /// The islands in it, closed rings: no water of the lake lies there (review ruling R2).
    pub holes: Vec<Vec<Pt>>,
    /// Whether OpenStreetMap draws it intermittent or seasonal: it holds its water part of the year, and gets no water
    /// surface (spec 5.5, review ruling R2).
    pub intermittent: bool,
}

impl Lake {
    /// The area its outline encloses, islands included, in square metres on the map.
    #[must_use]
    pub fn area_m2(&self) -> f64 {
        crate::surface::ring_area(&self.outline)
    }

    /// Whether `p`, in map metres, lies in the water of the lake: inside its outline, or within
    /// [`LAKE_SHORE_TOLERANCE_M`] of it — a waterway drawn to the shore of a lake ends in the lake on every side, and a
    /// corner counts like a side.
    #[must_use]
    pub fn holds(&self, p: Pt) -> bool {
        if !p.0.is_finite() || !p.1.is_finite() {
            return false;
        }
        // the shore of the lake and the shore of an island in it are both the edge of its water
        self.shore_distance(p) <= LAKE_SHORE_TOLERANCE_M || self.in_water(p)
    }

    /// Whether `p` lies in the water of the lake itself: inside its outline and on no island, with no slack at the
    /// shore. A waterway that only clips the shore of a lake needs this strict test, or its whole length would be near
    /// enough to the water to count (review ruling R1).
    #[must_use]
    pub fn in_water(&self, p: Pt) -> bool {
        crate::lot::ring_contains(&self.outline, p)
            && !self
                .holes
                .iter()
                .any(|hole| crate::lot::ring_contains(hole, p))
    }

    /// How far `p` lies from the edge of the lake, in metres: its distance to the nearest edge of its outline or of an
    /// island in it.
    pub(super) fn shore_distance(&self, p: Pt) -> f64 {
        let mut best = f64::INFINITY;
        for ring in std::iter::once(&self.outline).chain(self.holes.iter()) {
            for pair in ring.windows(2) {
                let &[a, b] = pair else {
                    continue;
                };
                let distance = crate::lot::segment_distance(p, a, b);
                if distance.is_finite() && distance < best {
                    best = distance;
                }
            }
        }
        best
    }

    /// Whether it is a lake the level solve reads: a lake, a pond or a reservoir, not the area of a river.
    #[must_use]
    pub fn has_level(&self) -> bool {
        !self.level_from.is_empty()
    }
}

/// A place where water joins or splits: a node that more than one reach arrives at, or more than one leaves.
///
/// A node a reach simply runs on through is no confluence: nothing joins there.
#[derive(Debug, Clone, PartialEq)]
pub struct Confluence {
    /// The OpenStreetMap node.
    pub node: i64,
    /// Where it is in map metres.
    pub at: Pt,
    /// The reaches that touch it, in the order of [`FlowNetwork::reaches`].
    pub reaches: Vec<String>,
}

/// The flow network of the water of a map: its reaches, the water areas that are nodes or obstacles, and the places
/// where water joins.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowNetwork {
    /// The reaches, in the order of their ways and of their pieces along each way.
    pub reaches: Vec<Reach>,
    /// The lakes, the ponds, the reservoirs and the areas of rivers, in the order of the areas.
    pub lakes: Vec<Lake>,
    /// The confluences, by node id.
    pub confluences: Vec<Confluence>,
}

impl FlowNetwork {
    /// The network with the lines the corridor step moved (plan Task 17): the points of every reach named in `lines` are
    /// replaced, and a confluence at a node that `nodes` places elsewhere is moved there. A reach that lies in the area
    /// of a river keeps the line it is drawn on — the area does not move. The ids, the classes, the channels, the steps
    /// and the downstream links stay as they are: a step is a share of its reach's length, so it stays on a moved line.
    /// It drifts along that line by a share of what the length changes by, which the 10 m held either side of a step
    /// cover.
    ///
    /// A reach that the step did not move ends where the node it ends at now lies: a confluence the step moved takes
    /// the ends of its reaches with it, and the rest of those lines stays as it is drawn (review finding M1).
    ///
    /// A line of fewer than two points, or with a point that is not a number, is not believed: the reach keeps its own,
    /// and the line is logged with what is wrong with it rather than dropped in silence (review finding M5).
    #[must_use]
    pub fn with_lines(
        mut self,
        lines: &BTreeMap<String, Vec<Pt>>,
        nodes: &BTreeMap<i64, Pt>,
    ) -> FlowNetwork {
        // a line the corridor step gives comes first, and a reach the step moved keeps the line it was given
        let mut given: BTreeSet<usize> = BTreeSet::new();
        for (index, reach) in self.reaches.iter_mut().enumerate() {
            if reach.in_area {
                continue;
            }
            let Some(line) = lines.get(&reach.id) else {
                continue;
            };
            if line.len() < 2 || line.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
                tracing::warn!(
                    "the line the corridor step gives {} is no line ({} points): the reach keeps its own",
                    reach.id,
                    line.len()
                );
                continue;
            }
            reach.points.clone_from(line);
            given.insert(index);
        }
        for confluence in &mut self.confluences {
            match nodes.get(&confluence.node) {
                Some(&(x, y)) if x.is_finite() && y.is_finite() => confluence.at = (x, y),
                _ => {}
            }
        }
        // the ends of a reach that was not moved follow the node they end at, where the step moved it there
        for (index, reach) in self.reaches.iter_mut().enumerate() {
            if reach.in_area || given.contains(&index) {
                continue;
            }
            for end in [0usize, 1] {
                let Some(node) = reach.nodes.get(end).copied().filter(|node| joins(*node)) else {
                    continue;
                };
                let Some(&(x, y)) = nodes.get(&node) else {
                    continue;
                };
                if !x.is_finite() || !y.is_finite() || reach.points.len() < 2 {
                    continue;
                }
                let slot = if end == 0 {
                    reach.points.first_mut()
                } else {
                    reach.points.last_mut()
                };
                if let Some(point) = slot {
                    *point = (x, y);
                }
            }
        }
        self
    }

    /// The water areas the corridor step keeps its roads and railways clear of (spec 4.3): the lakes, the ponds, the
    /// reservoirs and the areas of rivers, with the ids `water-area-<i>` the build reports them under and the margin of
    /// [`WATER_AREA_MARGIN_M`].
    ///
    /// They are the areas the network was read for, so an area that lies off the map of that reading is left out: the
    /// numbers of a network read for a part of a map can differ from those of the build, which reads the whole map
    /// (review finding M4).
    #[must_use]
    pub fn obstacles(&self) -> Vec<Obstacle> {
        self.lakes
            .iter()
            .enumerate()
            .filter(|(_, lake)| {
                !lake.outline.is_empty()
                    && lake
                        .outline
                        .iter()
                        .all(|(x, y)| x.is_finite() && y.is_finite())
            })
            .map(|(i, lake)| Obstacle {
                id: format!("water-area-{i}"),
                outline: lake.outline.clone(),
                margin_m: WATER_AREA_MARGIN_M,
            })
            .collect()
    }
}

/// A reach the corridor step moved: where it was drawn and where it was built.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedReach {
    /// The id of the reach ([`Reach::id`]).
    pub id: String,
    /// The OpenStreetMap way it is a piece of.
    pub way: i64,
    /// The line it was drawn on.
    pub from: Vec<Pt>,
    /// The line it was built on, in the same direction.
    pub to: Vec<Pt>,
    /// The width of its channel at the top of the banks, in metres ([`Channel::top_m`]).
    pub top_m: f64,
}

/// The reaches of `drawn` whose lines `built` ([`FlowNetwork::with_lines`] of it) changed, in the order of `drawn`.
#[must_use]
pub fn moved_reaches(drawn: &FlowNetwork, built: &FlowNetwork) -> Vec<MovedReach> {
    let after: BTreeMap<&str, &Reach> = built
        .reaches
        .iter()
        .map(|reach| (reach.id.as_str(), reach))
        .collect();
    drawn
        .reaches
        .iter()
        .filter_map(|reach| {
            let now = after.get(reach.id.as_str())?;
            let way = way_of(&reach.id).parse().ok()?;
            (now.points != reach.points).then(|| MovedReach {
                id: reach.id.clone(),
                way,
                from: reach.points.clone(),
                to: now.points.clone(),
                top_m: now.channel.top_m(),
            })
        })
        .collect()
}

/// How far a point of a reach may lie from the line it is a piece of and still be found on it, in metres.
const ON_LINE_M: f64 = 0.01;

/// `line` with every stretch of it that one of `moves` was drawn on replaced by where that reach was built, or `None`
/// if none of them lies on it. A reach is found by its two ends and its length, and may run against the line.
#[must_use]
pub fn line_as_built(line: &[Pt], moves: &[&MovedReach]) -> Option<Vec<Pt>> {
    let along = distances(line);
    let total = along.last().copied()?;
    // where each move lies: from and to along the line, and its new points in the direction of the line
    let mut spans: Vec<(f64, f64, Vec<Pt>)> = moves
        .iter()
        .filter_map(|moved| {
            let (from, to, against) = place_on(line, total, &moved.from)?;
            let mut points = moved.to.clone();
            if against {
                points.reverse();
            }
            Some((from, to, points))
        })
        .collect();
    if spans.is_empty() {
        return None;
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Pt> = Vec::with_capacity(line.len());
    let mut push = |p: Pt| {
        if out
            .last()
            .is_none_or(|q| (p.0 - q.0).hypot(p.1 - q.1) > 1e-9)
        {
            out.push(p);
        }
    };
    // how far along the drawn line has been written
    let mut done = f64::NEG_INFINITY;
    for (from, to, points) in spans {
        if from < done - ON_LINE_M {
            continue;
        }
        for (&p, &s) in line.iter().zip(&along) {
            if s > done + ON_LINE_M && s < from - ON_LINE_M {
                push(p);
            }
        }
        points.into_iter().for_each(&mut push);
        done = to;
    }
    for (&p, &s) in line.iter().zip(&along) {
        if s > done + ON_LINE_M {
            push(p);
        }
    }
    Some(out)
}

/// Where `piece` lies on `line` (`total` metres long): from and to along the line, and whether it runs against it.
fn place_on(line: &[Pt], total: f64, piece: &[Pt]) -> Option<(f64, f64, bool)> {
    let own = distances(piece);
    let length = own.last().copied()?;
    let (&first, &last) = (piece.first()?, piece.last()?);
    let mut starts: Vec<f64> = Vec::new();
    let along = distances(line);
    for (pair, &s) in line.windows(2).zip(&along) {
        let &[a, b] = pair else {
            continue;
        };
        for end in [first, last] {
            let (foot, t) = nearest_on_segment(a, b, end);
            if (foot.0 - end.0).hypot(foot.1 - end.1) <= ON_LINE_M {
                starts.push(s + t * (b.0 - a.0).hypot(b.1 - a.1));
            }
        }
    }
    starts.sort_by(f64::total_cmp);
    // the ends alone do not tell a ring's two halves apart: places between them are compared too
    let fits = |from: f64, against: bool| {
        [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().all(|share| {
            let on_piece = if against { 1.0 - share } else { share } * length;
            let at = point_along(piece, on_piece);
            let there = point_along(line, from + share * length);
            (at.0 - there.0).hypot(at.1 - there.1) <= ON_LINE_M
        })
    };
    starts
        .into_iter()
        .filter(|&from| from + length <= total + ON_LINE_M)
        .find_map(|from| {
            [false, true]
                .into_iter()
                .find(|&against| fits(from, against))
                .map(|against| (from, from + length, against))
        })
}

/// The reaches of `moved` whose way has a line in `drawn`, but none that they lie on. A way without a line (a ditch or
/// a drain, which the build does not read for bridges) is not one.
fn unplaced<'a>(drawn: &[WaterLine], moved: &'a [MovedReach]) -> Vec<&'a MovedReach> {
    moved
        .iter()
        .filter(|reach| {
            let mut lines = drawn.iter().filter(|line| line.way == reach.way).peekable();
            lines.peek().is_some()
                && lines.all(|line| {
                    let total = distances(&line.points).last().copied().unwrap_or(0.0);
                    place_on(&line.points, total, &reach.from).is_none()
                })
        })
        .collect()
}

/// The water lines under bridges and dips where the build put the water: every line of `drawn` with the stretches a
/// reach of `moved` was drawn on moved with that reach. Kinds and widths stay. A line no reach moved, and the parts of
/// a line that are no reach (in a lake), stay as drawn.
#[must_use]
pub fn lines_as_built(drawn: &[WaterLine], moved: &[MovedReach]) -> Vec<WaterLine> {
    for reach in unplaced(drawn, moved) {
        tracing::warn!(
            reach = reach.id,
            way = reach.way,
            "a water reach was moved and is not found on its way's line: bridges and dips keep the drawn line there"
        );
    }
    let mut by_way: BTreeMap<i64, Vec<&MovedReach>> = BTreeMap::new();
    for reach in moved {
        by_way.entry(reach.way).or_default().push(reach);
    }
    drawn
        .iter()
        .map(|line| {
            let points = by_way
                .get(&line.way)
                .and_then(|moves| line_as_built(&line.points, moves));
            WaterLine {
                points: points.unwrap_or_else(|| line.points.clone()),
                ..line.clone()
            }
        })
        .collect()
}

/// The flow network of `features` — its waterways and water points — over the map of `base`, with the water areas
/// `areas`.
///
/// The waterways are joined by their node ids and cut where water joins, turned where they are drawn against the
/// terrain, and joined to the lakes their ends lie in. What the network could not take is reported: a way in a tunnel,
/// and every reach that was turned.
///
/// A reach that ends in a lake flows into it, and one that starts in a lake is the water that leaves it: a level solve
/// reads the lake's level at that end ([`Lake::holds`], [`Lake::has_level`]), since a lake has no node id to be found by.
///
/// No input makes it panic: a way of one point, a line of no length, a node a way shares with itself and a way drawn
/// twice are all handled, and the output is the same for the same input whatever order the features come in.
#[must_use]
pub fn flow_network(
    features: &[Feature],
    areas: &[WaterArea],
    base: &Heightmap,
) -> (FlowNetwork, Vec<Violation>) {
    let rivers = Rivers::of(areas);
    let lakes = lakes_of(areas, base);
    let lake_nodes = LakeNodes::of(&lakes);
    let mut violations = Vec::new();
    let (mut reaches, runs) = reaches_of(features, &rivers, &lake_nodes, &mut violations);
    turn_chains(&mut reaches, &runs, &lake_nodes, base, &mut violations);
    let links = break_loops(&mut reaches, &lake_nodes, base, &mut violations);
    // the ids are read before the links are written into the reaches: a link names its target by its index
    let ids: Vec<String> = reaches.iter().map(|reach| reach.id.clone()).collect();
    for (index, link) in links.iter().enumerate() {
        let target = match link {
            Some(Link::Reach(j)) => ids.get(*j).map(|id| NodeRef::Reach(id.clone(), 0.0)),
            Some(Link::Lake(k)) => lake_nodes.id(*k).map(|id| NodeRef::Lake(id.to_owned())),
            None => None,
        };
        if let Some(reach) = reaches.get_mut(index) {
            reach.downstream = target;
        }
    }
    let confluences = confluences_of(&reaches);
    (
        FlowNetwork {
            reaches,
            lakes,
            confluences,
        },
        violations,
    )
}

/// What a reach flows into, as the graph holds it: the index of the reach, or the index of the lake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// The reach at this index of [`FlowNetwork::reaches`].
    Reach(usize),
    /// The lake at this index of [`FlowNetwork::lakes`].
    Lake(usize),
}

/// The areas of rivers of a map, read once: every reach asks them for its class and its width.
struct Rivers<'a> {
    /// The areas as the features read them, boxed: the share of a reach that lies in them, and the water's width there.
    areas: RiverAreas<'a>,
}

impl<'a> Rivers<'a> {
    /// The areas of `areas` that are the area of a river.
    fn of(areas: &'a [WaterArea]) -> Rivers<'a> {
        Rivers {
            areas: RiverAreas::of(areas),
        }
    }

    /// Whether the reach of `points` lies in the area of a river, and the width of the water there.
    ///
    /// A reach lies in the river by the share of its length that is inside the areas, as the class of a waterway does
    /// (spec 5.4, [`RiverAreas::mostly_inside`]): the place in its middle says nothing about a reach that runs through a
    /// gap between two areas of the same river. The width is the median of the cross-sections along the reach, measured
    /// over the union of the areas ([`RiverAreas::width_along`]).
    fn measure(&self, points: &[Pt]) -> (bool, Option<f64>) {
        if !self.areas.mostly_inside(points) {
            return (false, None);
        }
        (true, self.areas.width_along(points))
    }
}

/// A lake with the box of its outline, so that a reach end far from it costs one comparison.
struct LakeBox {
    /// The index of the lake.
    lake: usize,
    /// The lower corner of the box of its outline.
    lo: Pt,
    /// The upper corner of it.
    hi: Pt,
}

impl LakeBox {
    /// Whether the box of the segment from `a` to `b` meets the box of the lake.
    fn meets(&self, a: Pt, b: Pt) -> bool {
        a.0.min(b.0) <= self.hi.0
            && a.0.max(b.0) >= self.lo.0
            && a.1.min(b.1) <= self.hi.1
            && a.1.max(b.1) >= self.lo.1
    }
}

/// The lakes a reach may end in, with the box of each outline: a lake, a pond or a reservoir, never the area of a river.
pub(crate) struct LakeNodes<'a> {
    /// The lakes themselves, for the ring test.
    lakes: &'a [Lake],
    /// The boxes, in the order of [`FlowNetwork::lakes`].
    boxes: Vec<LakeBox>,
}

impl<'a> LakeNodes<'a> {
    /// The boxes of the lakes of `lakes` that have a level, grown by the shore tolerance, so that an end that is not
    /// quite on the outline still gets to the ring test.
    pub(crate) fn of(lakes: &'a [Lake]) -> LakeNodes<'a> {
        let mut boxes = Vec::new();
        for (index, lake) in lakes.iter().enumerate() {
            if !lake.has_level() {
                continue;
            }
            let (lo, hi) = bounds(&lake.outline);
            boxes.push(LakeBox {
                lake: index,
                lo: (lo.0 - LAKE_SHORE_TOLERANCE_M, lo.1 - LAKE_SHORE_TOLERANCE_M),
                hi: (hi.0 + LAKE_SHORE_TOLERANCE_M, hi.1 + LAKE_SHORE_TOLERANCE_M),
            });
        }
        LakeNodes { lakes, boxes }
    }

    /// The index of the lake that holds `p`, the box first.
    pub(crate) fn hold(&self, p: Pt) -> Option<usize> {
        self.boxes
            .iter()
            .find(|boxed| {
                in_box(boxed.lo, boxed.hi, p)
                    && self.lakes.get(boxed.lake).is_some_and(|lake| lake.holds(p))
            })
            .map(|boxed| boxed.lake)
    }

    /// The index of the lake whose water `p` lies in, the box first: the strict test, no slack at the shore.
    fn wets(&self, p: Pt) -> Option<usize> {
        self.boxes
            .iter()
            .find(|boxed| {
                in_box(boxed.lo, boxed.hi, p)
                    && self
                        .lakes
                        .get(boxed.lake)
                        .is_some_and(|lake| lake.in_water(p))
            })
            .map(|boxed| boxed.lake)
    }

    /// The id of the lake at `index`.
    fn id(&self, index: usize) -> Option<&str> {
        self.lakes.get(index).map(|lake| lake.id.as_str())
    }

    /// The stretches of the segment from `a` to `b` that lie in the water of a lake, as parameters `(t0, t1)` in order.
    ///
    /// The crossings of the outlines and of the islands are the only places the water can begin or end, and the middle
    /// of a stretch between two of them decides which it is: two lakes that meet are one stretch of water, and an
    /// island in a lake is no water.
    fn inside_spans(&self, a: Pt, b: Pt) -> Vec<(f64, f64)> {
        let mut cuts: Vec<f64> = vec![0.0, 1.0];
        for boxed in self.boxes.iter().filter(|boxed| boxed.meets(a, b)) {
            let Some(lake) = self.lakes.get(boxed.lake) else {
                continue;
            };
            for ring in std::iter::once(&lake.outline).chain(lake.holes.iter()) {
                for pair in ring.windows(2) {
                    let &[c, d] = pair else {
                        continue;
                    };
                    if let Some(t) = crate::features::crossing(a, b, c, d) {
                        cuts.push(t);
                    }
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|one, other| (*one - *other).abs() < 1e-9);
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for window in cuts.windows(2) {
            let &[from, to] = window else {
                continue;
            };
            if to <= from {
                continue;
            }
            let at = crate::features::lerp(a, b, f64::midpoint(from, to));
            if self.wets(at).is_none() {
                continue;
            }
            match spans.last_mut() {
                // the same water goes on: the crossing was the seam of two lakes or the corner of a ring
                Some(last) if from <= last.1 + 1e-9 => last.1 = last.1.max(to),
                _ => spans.push((from, to)),
            }
        }
        spans
    }
}

/// The lower and the upper corner of the box of `ring`; an empty ring gives boxes of no size at the origin.
fn bounds(ring: &[Pt]) -> (Pt, Pt) {
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &(x, y) in ring {
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    (lo, hi)
}

/// Whether `p` lies in the box from `lo` to `hi`.
fn in_box(lo: Pt, hi: Pt, p: Pt) -> bool {
    p.0 >= lo.0 && p.0 <= hi.0 && p.1 >= lo.1 && p.1 <= hi.1
}

/// The middle of the line `points` and the unit direction of the line there, if it has a length.
fn middle_of(points: &[Pt]) -> Option<(Pt, Pt)> {
    let total: f64 = points
        .windows(2)
        .map(|pair| match pair {
            &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum();
    if !total.is_finite() || total <= 0.0 {
        return points.first().map(|&p| (p, (1.0, 0.0)));
    }
    let want = total / 2.0;
    let mut met = 0.0;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length > 0.0 && met + length >= want {
            let t = ((want - met) / length).clamp(0.0, 1.0);
            let at = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            return Some((at, ((b.0 - a.0) / length, (b.1 - a.1) / length)));
        }
        met += length;
    }
    points.last().map(|&p| (p, (1.0, 0.0)))
}

/// The lakes, the ponds, the reservoirs and the areas of rivers of `areas`, in the order of the areas.
fn lakes_of(areas: &[WaterArea], base: &Heightmap) -> Vec<Lake> {
    let side = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
    areas
        .iter()
        .filter_map(|area| {
            let outline = area.outline.clone();
            match area.kind {
                WaterAreaKind::Wetland => None,
                WaterAreaKind::RiverArea => Some(Lake {
                    id: area.id.clone(),
                    outline,
                    level_from: Vec::new(),
                    holes: area.holes.clone(),
                    intermittent: area.intermittent,
                }),
                WaterAreaKind::Lake | WaterAreaKind::Pond | WaterAreaKind::Reservoir => {
                    Some(Lake {
                        id: area.id.clone(),
                        outline,
                        level_from: runs_on_map(&area.outline, side),
                        holes: area.holes.clone(),
                        intermittent: area.intermittent,
                    })
                }
            }
        })
        .collect()
}

/// The parts of the ring `ring` that lie on the map, the square from 0 to `side`: the outline's own edges where they
/// are on the map, in outline order.
///
/// A ring that lies on the map as it is, as most do, is handed back as one part unchanged. A ring the edge of the map
/// cuts gives one open part per stretch that lies on the map, with no edge along the cut, and only on the outline's own
/// points and edges — whichever vertex of the ring comes first, and however often it leaves the map.
fn runs_on_map(ring: &[Pt], side: f64) -> Vec<Vec<Pt>> {
    if !side.is_finite() || side <= 0.0 || ring.len() < 2 {
        return Vec::new();
    }
    let same = |a: Pt, b: Pt| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    let closed = ring
        .first()
        .zip(ring.last())
        .is_some_and(|(&a, &b)| same(a, b));
    if ring
        .iter()
        .all(|&(x, y)| x >= 0.0 && x <= side && y >= 0.0 && y <= side)
    {
        return vec![ring.to_vec()];
    }
    let mut parts: Vec<Vec<Pt>> = Vec::new();
    let mut open: Vec<Pt> = Vec::new();
    for pair in ring.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let Some((t0, t1)) = crate::features::clip_segment(a, b, 0.0, side) else {
            continue;
        };
        let (p, q) = (
            crate::features::lerp(a, b, t0),
            crate::features::lerp(a, b, t1),
        );
        // the part goes on only where this edge starts at the point the last one ended on
        if !open.last().is_some_and(|last| same(*last, p)) {
            if open.len() > 1 {
                parts.push(std::mem::take(&mut open));
            } else {
                open.clear();
            }
            open.push(p);
        }
        if !same(p, q) {
            open.push(q);
        }
    }
    if open.len() > 1 {
        // the ring closes: a run that only ends where the ring starts goes on into the first part
        let joins = closed
            && parts
                .first()
                .and_then(|first| first.first())
                .zip(open.last())
                .is_some_and(|(&head, &seam)| same(head, seam));
        if let (true, Some(first)) = (joins, parts.first_mut()) {
            // the seam point is in both, and it belongs in the part once
            if !first.is_empty() {
                first.remove(0);
            }
            open.append(first);
            *first = open;
        } else {
            parts.push(open);
        }
    }
    parts
}

/// The reaches of the waterways of `features`: the ways in id order, each cut where a node it shares with another way
/// (or with itself) makes a junction.
fn reaches_of(
    features: &[Feature],
    rivers: &Rivers<'_>,
    lake_nodes: &LakeNodes<'_>,
    violations: &mut Vec<Violation>,
) -> (Vec<Reach>, Vec<LineRun>) {
    let mut lines: Vec<&Feature> = features
        .iter()
        .filter(|feature| matches!(feature.kind, FeatureKind::Waterway { .. }))
        .collect();
    lines.sort_by(|a, b| {
        (a.way_id, part_of(&a.id))
            .cmp(&(b.way_id, part_of(&b.id)))
            .then_with(|| a.id.cmp(&b.id))
    });
    let counts = node_counts(&at_the_surface(&lines));
    let steps = point_steps(features);
    let mut reaches = Vec::new();
    let mut runs: Vec<LineRun> = Vec::new();
    for line in lines {
        let FeatureKind::Waterway {
            class,
            width_m,
            culvert,
            tunnel,
            ..
        } = line.kind
        else {
            continue;
        };
        let (points, nodes) = (line.points.as_slice(), line.nodes.as_slice());
        if points.len() < 2 || points.len() != nodes.len() {
            continue;
        }
        if tunnel && !culvert {
            if let Some(at) = middle_of(points).map(|(at, _)| at) {
                violations.push(violation(
                    Rule::WaterwayTunnelOmitted,
                    at,
                    format!(
                        "Waterway {} runs in a tunnel: no water of it is at the surface",
                        line.id
                    ),
                ));
            }
            continue;
        }
        // the water inside a lake is the lake's: the line gives the parts outside the lakes, each cut where it meets
        // another waterway
        let parts = outside_parts(points, nodes, lake_nodes);
        let cut_up: Vec<Vec<(usize, usize)>> = parts
            .iter()
            .map(|(_, part_nodes)| ranges_of(part_nodes, &counts))
            .collect();
        let pieces: usize = cut_up.iter().map(Vec::len).sum();
        let mut k = 0;
        for ((part_points, part_nodes), ranges) in parts.iter().zip(&cut_up) {
            let first_reach = reaches.len();
            for &(first, last) in ranges {
                let (Some(line_points), Some(line_nodes)) =
                    (part_points.get(first..=last), part_nodes.get(first..=last))
                else {
                    continue;
                };
                let (Some(&from), Some(&to)) = (line_nodes.first(), line_nodes.last()) else {
                    continue;
                };
                let (in_area, area_width) = rivers.measure(line_points);
                if in_area && area_width.is_none() {
                    tracing::warn!(
                        "the area of a river that holds {} is no width the map builds: the bed of its class stays",
                        line.id
                    );
                }
                let class = if in_area { WaterClass::River } else { class };
                reaches.push(Reach {
                    id: reach_id(line.way_id, part_of(&line.id), k, pieces),
                    class,
                    points: line_points.to_vec(),
                    channel: Channel::of(class, area_width.or(width_m)),
                    nodes: [from, to],
                    in_area,
                    downstream: None,
                    steps: steps_on(line_nodes, line_points, &steps),
                    culverts: if culvert {
                        vec![(0.0, 1.0)]
                    } else {
                        Vec::new()
                    },
                    cut: false,
                });
                k = k.saturating_add(1);
            }
            // the pieces of one part of a line are its run: they lie along the way without a break
            if reaches.len() > first_reach {
                runs.push(LineRun {
                    first: first_reach,
                    last: reaches.len().saturating_sub(1),
                    way: line.way_id,
                });
            }
        }
    }
    (reaches, runs)
}

/// The parts of the line `points` that lie outside the lakes that have a level, cut at their shores.
///
/// The water inside a lake is the lake's, so a way drawn through one gives the part before it and the part after it, and
/// nothing in between (review ruling R1). A stretch inside a lake shorter than [`LAKE_MIN_INSIDE_M`] is no lake to
/// cross and the line runs on through it, an island is no water and the line runs over it, and a line that never
/// leaves a lake gives no part at all.
///
/// The ends of a part that are not points of the way are shallow ends of no OpenStreetMap node, and the ends that are
/// keep the node they have.
fn outside_parts(
    points: &[Pt],
    nodes: &[i64],
    lake_nodes: &LakeNodes<'_>,
) -> Vec<(Vec<Pt>, Vec<i64>)> {
    let along = distances(points);
    let total = along.last().copied().unwrap_or(0.0);
    if !total.is_finite() || total <= 0.0 {
        return Vec::new();
    }
    let mut wet: Vec<(f64, f64)> = Vec::new();
    for (index, pair) in points.windows(2).enumerate() {
        let &[a, b] = pair else {
            continue;
        };
        let (Some(&from), Some(&to)) = (along.get(index), along.get(index.saturating_add(1)))
        else {
            continue;
        };
        for (t0, t1) in lake_nodes.inside_spans(a, b) {
            wet.push((from + (to - from) * t0, from + (to - from) * t1));
        }
    }
    // a lake the line crosses twice in a row is one lake, and a stretch too short to cross is no lake at all
    let mut lakes: Vec<(f64, f64)> = Vec::new();
    for (from, to) in wet {
        match lakes.last_mut() {
            Some(last) if from <= last.1 + 1e-9 => last.1 = last.1.max(to),
            _ => lakes.push((from, to)),
        }
    }
    lakes.retain(|(from, to)| to - from > LAKE_MIN_INSIDE_M);
    let mut parts = Vec::new();
    let mut at = 0.0;
    for (from, to) in lakes.into_iter().chain(std::iter::once((total, total))) {
        let until = from.min(total);
        if until > at + 1e-9
            && let Some(part) = slice_of(points, nodes, &along, at, until)
        {
            parts.push(part);
        }
        at = at.max(to);
    }
    parts
}

/// How far each point of `points` lies from the first, in metres.
fn distances(points: &[Pt]) -> Vec<f64> {
    let mut along: Vec<f64> = Vec::with_capacity(points.len());
    let mut met = 0.0;
    for (index, pair) in points.windows(2).enumerate() {
        if index == 0 {
            along.push(0.0);
        }
        let &[a, b] = pair else {
            continue;
        };
        met += (b.0 - a.0).hypot(b.1 - a.1);
        along.push(met);
    }
    if along.len() < points.len() {
        along.push(met);
    }
    along.truncate(points.len());
    along
}

/// The part of the line `points` from `from` to `to` metres along it, with the nodes of its ends: the nodes of the
/// points it begins and ends at, and [`NO_NODE`] where it begins or ends between two points.
fn slice_of(
    points: &[Pt],
    nodes: &[i64],
    along: &[f64],
    from: f64,
    to: f64,
) -> Option<(Vec<Pt>, Vec<i64>)> {
    if !to.is_finite() || !from.is_finite() || to <= from {
        return None;
    }
    let mut part_points: Vec<Pt> = Vec::new();
    let mut part_nodes: Vec<i64> = Vec::new();
    for index in 0..points.len().saturating_sub(1) {
        let (Some(&a), Some(&b)) = (points.get(index), points.get(index.saturating_add(1))) else {
            continue;
        };
        let (Some(&start), Some(&end)) = (along.get(index), along.get(index.saturating_add(1)))
        else {
            continue;
        };
        if end <= from || start >= to {
            continue;
        }
        let span = end - start;
        let at = |metres: f64| {
            let t = if span > 0.0 {
                ((metres - start) / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            crate::features::lerp(a, b, t)
        };
        if part_points.is_empty() {
            if from <= start {
                part_points.push(a);
                part_nodes.push(nodes.get(index).copied().unwrap_or(NO_NODE));
            } else {
                part_points.push(at(from));
                part_nodes.push(NO_NODE);
            }
        }
        if to >= end {
            part_points.push(b);
            part_nodes.push(
                nodes
                    .get(index.saturating_add(1))
                    .copied()
                    .unwrap_or(NO_NODE),
            );
        } else {
            part_points.push(at(to));
            part_nodes.push(NO_NODE);
            break;
        }
    }
    (part_points.len() >= 2).then_some((part_points, part_nodes))
}

/// The id of the `k`-th of `pieces` pieces of the `part`-th line of way `way`: the corridor step's member id for the
/// line, with the piece after it where a junction cut the line into several.
fn reach_id(way: i64, part: usize, k: usize, pieces: usize) -> String {
    if pieces <= 1 {
        format!("{way}#{part}")
    } else {
        format!("{way}#{part}/{k}")
    }
}

/// The part of a way a feature is: the number after the last `/` of its id, which [`crate::features::water_features`]
/// gives as `osm/way/<id>/<part>`.
fn part_of(id: &str) -> usize {
    id.rsplit('/')
        .next()
        .and_then(|part| part.parse().ok())
        .unwrap_or(0)
}

/// The way a reach id belongs to: the part before the `#`.
fn way_of(id: &str) -> &str {
    id.split_once('#').map_or(id, |(way, _)| way)
}

/// The lines of `lines` that carry water at the surface: a way in a tunnel is left out, so its nodes join nothing and
/// they are no junction for the water that stays (review finding M3).
fn at_the_surface<'a>(lines: &[&'a Feature]) -> Vec<&'a Feature> {
    lines
        .iter()
        .copied()
        .filter(|line| {
            !matches!(
                line.kind,
                FeatureKind::Waterway {
                    tunnel: true,
                    culvert: false,
                    ..
                }
            )
        })
        .collect()
}

/// How often each node id appears in the lines of `lines`: a node of two or more is a junction.
fn node_counts(lines: &[&Feature]) -> BTreeMap<i64, u32> {
    let mut counts: BTreeMap<i64, u32> = BTreeMap::new();
    for line in lines {
        for &node in line.nodes.iter().filter(|node| joins(**node)) {
            counts
                .entry(node)
                .and_modify(|count| *count = count.saturating_add(1))
                .or_insert(1);
        }
    }
    counts
}

/// Whether a way joins another at `node`: a shore of a lake is no node of OpenStreetMap, and two ways that end at a
/// shore meet in the lake, not in each other.
fn joins(node: i64) -> bool {
    node != NO_NODE
}

/// The index ranges of the pieces of the line with `nodes`: its own two ends and every junction node cut it.
fn ranges_of(nodes: &[i64], counts: &BTreeMap<i64, u32>) -> Vec<(usize, usize)> {
    let cuts = cuts_of(nodes, counts);
    cuts.windows(2)
        .filter_map(|cut| match cut {
            &[first, last] => Some((first, last)),
            _ => None,
        })
        .collect()
}

/// The indices of `nodes` a line is cut at: its own two ends and every junction node, in order.
fn cuts_of(nodes: &[i64], counts: &BTreeMap<i64, u32>) -> Vec<usize> {
    let last = nodes.len().saturating_sub(1);
    let mut cuts: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| counts.get(node).copied().unwrap_or(0) >= 2)
        .map(|(index, _)| index)
        .collect();
    cuts.push(0);
    cuts.push(last);
    cuts.sort_unstable();
    cuts.dedup();
    cuts
}

/// The steps at the nodes of `features`, by node id.
fn point_steps(features: &[Feature]) -> BTreeMap<i64, (WaterStep, Option<f64>)> {
    features
        .iter()
        .filter_map(|feature| match feature.kind {
            FeatureKind::WaterPoint { kind, height_m } => {
                feature.nodes.first().map(|&node| (node, (kind, height_m)))
            }
            _ => None,
        })
        .collect()
}

/// The steps on the piece of a line with `nodes` and `points`, as a share of its length.
///
/// A piece of no length keeps its steps at its start: a share of a length that is not there is 0.
fn steps_on(
    nodes: &[i64],
    points: &[Pt],
    all: &BTreeMap<i64, (WaterStep, Option<f64>)>,
) -> Vec<(f64, WaterStep, Option<f64>)> {
    let mut along: Vec<f64> = Vec::with_capacity(points.len());
    let mut met = 0.0;
    along.push(0.0);
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        met += (b.0 - a.0).hypot(b.1 - a.1);
        along.push(met);
    }
    let total = met;
    let mut steps = Vec::new();
    for (index, &node) in nodes.iter().enumerate() {
        let Some(&(kind, height)) = all.get(&node) else {
            continue;
        };
        let share = match along.get(index).copied() {
            Some(metres) if total > 0.0 && metres.is_finite() => (metres / total).clamp(0.0, 1.0),
            _ => 0.0,
        };
        steps.push((share, kind, height));
    }
    steps
}

/// How much the terrain rises from the start of `reach` to its end, in metres: a negative number where the water runs
/// downhill, which is where it should run.
///
/// The rise along the line less the fall along it is the same number as the height at its end less the height at its
/// start, so one comparison of the two ends is the whole rule of `waterway_reversed`.
fn rise(reach: &Reach, base: &Heightmap) -> f64 {
    match (reach.points.first(), reach.points.last()) {
        (Some(&from), Some(&to)) => {
            f64::from(base.sample(to.0, to.1).height)
                - f64::from(base.sample(from.0, from.1).height)
        }
        _ => 0.0,
    }
}

/// Turns `reach` around: its line, its two ends, and the shares of its steps and culverts.
fn turn(reach: &mut Reach) {
    reach.points.reverse();
    reach.nodes.swap(0, 1);
    for step in &mut reach.steps {
        step.0 = 1.0 - step.0;
    }
    reach.steps.sort_by(|a, b| a.0.total_cmp(&b.0));
    for run in &mut reach.culverts {
        *run = (1.0 - run.1, 1.0 - run.0);
    }
}

/// A run of reaches along one way without a break: the pieces a junction cut, in the order of the way.
///
/// A way that a lake cuts apart has several runs; a way nothing cuts has one.
#[derive(Debug, Clone, Copy)]
struct LineRun {
    /// The first reach of the run, as the index of [`FlowNetwork::reaches`].
    first: usize,
    /// The last one.
    last: usize,
    /// The OpenStreetMap way both belong to.
    way: i64,
}

impl LineRun {
    /// The node the run starts at, if it starts at a node at all.
    fn start_node(&self, reaches: &[Reach]) -> Option<i64> {
        reaches.get(self.first)?.nodes.first().copied()
    }

    /// The node it ends at.
    fn end_node(&self, reaches: &[Reach]) -> Option<i64> {
        reaches.get(self.last)?.nodes.get(1).copied()
    }

    /// The place it starts at.
    fn start_point(&self, reaches: &[Reach]) -> Option<Pt> {
        reaches.get(self.first)?.points.first().copied()
    }

    /// The place it ends at.
    fn end_point(&self, reaches: &[Reach]) -> Option<Pt> {
        reaches.get(self.last)?.points.last().copied()
    }

    /// The line of the run, from where the water enters to where it leaves.
    fn points(&self, reaches: &[Reach]) -> Vec<Pt> {
        let mut line: Vec<Pt> = Vec::new();
        for reach in reaches.get(self.first..=self.last).unwrap_or_default() {
            for &point in &reach.points {
                line.push(point);
            }
        }
        line
    }
}

/// Turns every **chain** of `reaches` that is drawn against the terrain, and reports it once per way.
///
/// A chain is what the ways make together: the runs of whole ways joined where exactly one run ends and exactly one
/// starts. The direction OpenStreetMap draws is kept unless the chain, as a whole, rises more than
/// [`WATERWAY_MIN_RISE_M`] from its start to its end **and** the water does not both run into it at its start and out of
/// it at its end as it is drawn — a stretch between two confluences receives flow and passes it on, so it keeps its
/// direction however the terrain fights it, and the level solve cuts the bed there instead (review finding C1).
///
/// Turning turns every way of the chain and every piece of those ways, and the finding is made once per way, where that
/// way lies.
fn turn_chains(
    reaches: &mut [Reach],
    runs: &[LineRun],
    lake_nodes: &LakeNodes<'_>,
    base: &Heightmap,
    violations: &mut Vec<Violation>,
) {
    let mut starts: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    let mut ends: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, run) in runs.iter().enumerate() {
        if let Some(node) = run.start_node(reaches).filter(|node| joins(*node)) {
            starts.entry(node).or_default().push(index);
        }
        if let Some(node) = run.end_node(reaches).filter(|node| joins(*node)) {
            ends.entry(node).or_default().push(index);
        }
    }
    // the run a run runs on into: the one run that starts where this one alone ends
    let successor: Vec<Option<usize>> = runs
        .iter()
        .enumerate()
        .map(|(index, run)| {
            let node = run.end_node(reaches)?;
            if ends.get(&node).map_or(0, Vec::len) != 1
                || starts.get(&node).map_or(0, Vec::len) != 1
            {
                return None;
            }
            let next = starts.get(&node)?.first().copied()?;
            (next != index).then_some(next)
        })
        .collect();
    let mut preceded = vec![false; runs.len()];
    for next in successor.iter().flatten() {
        if let Some(slot) = preceded.get_mut(*next) {
            *slot = true;
        }
    }
    let mut seen = vec![false; runs.len()];
    for start in 0..runs.len() {
        if preceded.get(start).copied().unwrap_or(true) {
            continue;
        }
        let chain = walk_chain(start, &successor, &mut seen);
        judge_chain(
            reaches, runs, &chain, &starts, &ends, lake_nodes, base, violations,
        );
    }
    // a ring of runs has no first run: take what is left
    for start in 0..runs.len() {
        if seen.get(start).copied().unwrap_or(true) {
            continue;
        }
        let chain = walk_chain(start, &successor, &mut seen);
        judge_chain(
            reaches, runs, &chain, &starts, &ends, lake_nodes, base, violations,
        );
    }
}

/// The chain of runs that `start` begins: the runs following each other, each one visited once.
fn walk_chain(start: usize, successor: &[Option<usize>], seen: &mut [bool]) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut at = Some(start);
    while let Some(index) = at {
        if seen.get(index).copied().unwrap_or(true) {
            break;
        }
        if let Some(slot) = seen.get_mut(index) {
            *slot = true;
        }
        chain.push(index);
        at = successor.get(index).copied().flatten();
    }
    chain
}

/// Turns `chain` if it is drawn against the terrain, and reports each of its ways.
#[expect(
    clippy::too_many_arguments,
    reason = "the runs, the reaches, the two node tables, the lakes and the terrain the chain is judged on"
)]
fn judge_chain(
    reaches: &mut [Reach],
    runs: &[LineRun],
    chain: &[usize],
    starts: &BTreeMap<i64, Vec<usize>>,
    ends: &BTreeMap<i64, Vec<usize>>,
    lake_nodes: &LakeNodes<'_>,
    base: &Heightmap,
    violations: &mut Vec<Violation>,
) {
    let (Some(first), Some(last)) = (
        chain.first().and_then(|index| runs.get(*index)),
        chain.last().and_then(|index| runs.get(*index)),
    ) else {
        return;
    };
    let (Some(from), Some(to)) = (first.start_point(reaches), last.end_point(reaches)) else {
        return;
    };
    let rise =
        f64::from(base.sample(to.0, to.1).height) - f64::from(base.sample(from.0, from.1).height);
    if !rise.is_finite() || rise <= WATERWAY_MIN_RISE_M {
        return;
    }
    // the water runs into the chain where it starts, and on out of it where it ends
    let receives = first
        .start_node(reaches)
        .filter(|node| joins(*node))
        .is_some_and(|node| ends.get(&node).map_or(0, Vec::len) > 0)
        || lake_nodes.hold(from).is_some();
    let passes = last
        .end_node(reaches)
        .filter(|node| joins(*node))
        .is_some_and(|node| starts.get(&node).map_or(0, Vec::len) > 0)
        || lake_nodes.hold(to).is_some();
    if receives && passes {
        return;
    }
    // each way of the chain is reported once, where it lies, before the line is turned
    let mut ways: Vec<(i64, Vec<Pt>)> = Vec::new();
    for &index in chain {
        let Some(run) = runs.get(index) else {
            continue;
        };
        let line = run.points(reaches);
        match ways.iter_mut().find(|(way, _)| *way == run.way) {
            Some((_, points)) => points.extend(line),
            None => ways.push((run.way, line)),
        }
    }
    for (way, line) in ways {
        if let Some(at) = middle_of(&line).map(|(at, _)| at) {
            violations.push(violation(
                Rule::WaterwayReversed,
                at,
                format!(
                    "Waterway osm/way/{way} rises {rise:.1} m along its line, against the flow OpenStreetMap draws: it is turned"
                ),
            ));
        }
    }
    for &index in chain {
        let Some(run) = runs.get(index) else {
            continue;
        };
        for reach in reaches.get_mut(run.first..=run.last).unwrap_or_default() {
            turn(reach);
        }
    }
}

/// What each reach flows into, as the graph: the reach that continues it at its end node, the lake its end lies in, or
/// nothing where the water leaves the map.
///
/// The reach that continues the same way comes first, then the one with the lowest id: where a node splits the water,
/// the others stand in the confluence there.
fn links_of(
    reaches: &[Reach],
    lake_nodes: &LakeNodes<'_>,
    broken: &BTreeSet<usize>,
) -> Vec<Option<Link>> {
    let mut starts: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, reach) in reaches.iter().enumerate() {
        if broken.contains(&index) {
            continue;
        }
        if let Some(node) = reach.nodes.first().copied().filter(|node| joins(*node)) {
            starts.entry(node).or_default().push(index);
        }
    }
    reaches
        .iter()
        .enumerate()
        .map(|(index, reach)| {
            if broken.contains(&index) {
                return None;
            }
            // a reach that ends in a lake flows into it, also where OpenStreetMap draws the water on through it
            if let Some(&end) = reach.points.last()
                && let Some(lake) = lake_nodes.hold(end)
            {
                return Some(Link::Lake(lake));
            }
            let node = reach.nodes.get(1).copied().filter(|node| joins(*node))?;
            let next = starts
                .get(&node)?
                .iter()
                .copied()
                .filter(|&other| other != index)
                .min_by(|&a, &b| match (reaches.get(a), reaches.get(b)) {
                    (Some(a), Some(b)) => continue_order(a, b, reach),
                    _ => std::cmp::Ordering::Equal,
                })?;
            Some(Link::Reach(next))
        })
        .collect()
}

/// The order a reach's continuation is picked in: the reach that carries the same way first, then the lowest id.
fn continue_order(a: &Reach, b: &Reach, from: &Reach) -> std::cmp::Ordering {
    let way = way_of(&from.id);
    let (a_same, b_same) = (way_of(&a.id) == way, way_of(&b.id) == way);
    b_same.cmp(&a_same).then_with(|| a.id.cmp(&b.id))
}

/// Cuts the directed loops of `reaches` and hands back what each reach flows into.
///
/// A loop of waterways has no mouth, so its water would have no direction the level solve could follow: every loop is
/// cut at the reach that fights the terrain most — the one whose end stands highest above its start, and where two of a
/// loop rise alike the one whose id comes first — and that reach is reported (`waterway_loop_cut`) and marked as cut.
/// The rest of the loop runs on towards it. A braid that splits and rejoins is no loop and stays as it is: only water
/// that leads back into itself is one.
///
/// A loop is looked for on the nodes, not on the one continuation the flow is followed along: water that arrives at a
/// node may leave it by any reach that starts there, so a loop through a side branch is a loop like any other (review
/// finding I5). Each pass over the graph is linear in the reaches and their joins; a map without a loop costs one pass,
/// and every cut takes one reach out of the graph, so the passes of a map with loops are bounded by its reaches.
fn break_loops(
    reaches: &mut [Reach],
    lake_nodes: &LakeNodes<'_>,
    base: &Heightmap,
    violations: &mut Vec<Violation>,
) -> Vec<Option<Link>> {
    let mut broken: BTreeSet<usize> = BTreeSet::new();
    loop {
        let edges = carries_on(reaches, lake_nodes, &broken);
        let Some(cycle) = find_loop(&edges) else {
            break;
        };
        let worst = cycle
            .iter()
            .copied()
            .max_by(|&a, &b| match (reaches.get(a), reaches.get(b)) {
                (Some(a), Some(b)) => rise(a, base)
                    .total_cmp(&rise(b, base))
                    .then_with(|| b.id.cmp(&a.id)),
                _ => std::cmp::Ordering::Equal,
            });
        let Some(worst) = worst else {
            break;
        };
        let (id, at) = match reaches.get_mut(worst) {
            Some(reach) => {
                reach.cut = true;
                (reach.id.clone(), middle_of(&reach.points).map(|(at, _)| at))
            }
            None => break,
        };
        if let Some(at) = at {
            violations.push(violation(
                Rule::WaterwayLoopCut,
                at,
                format!(
                    "The water of {id} leads back into itself: the loop is cut at that reach, and the water below it is solved without it"
                ),
            ));
        }
        broken.insert(worst);
    }
    links_of(reaches, lake_nodes, &broken)
}

/// The reaches the water of each reach carries on into: every reach that starts at the node this one ends at, and no
/// reach at all where it ends in a lake, where it was cut, or where nothing starts.
fn carries_on(
    reaches: &[Reach],
    lake_nodes: &LakeNodes<'_>,
    broken: &BTreeSet<usize>,
) -> Vec<Vec<usize>> {
    let mut starts: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, reach) in reaches.iter().enumerate() {
        if broken.contains(&index) {
            continue;
        }
        if let Some(node) = reach.nodes.first().copied().filter(|node| joins(*node)) {
            starts.entry(node).or_default().push(index);
        }
    }
    reaches
        .iter()
        .enumerate()
        .map(|(index, reach)| {
            if broken.contains(&index) {
                return Vec::new();
            }
            // a reach that ends in a lake ends where the lake takes its water: it is no edge of a loop
            if reach
                .points
                .last()
                .is_some_and(|&end| lake_nodes.hold(end).is_some())
            {
                return Vec::new();
            }
            let Some(node) = reach.nodes.get(1).copied().filter(|node| joins(*node)) else {
                return Vec::new();
            };
            starts
                .get(&node)
                .map(|out| out.as_slice().to_vec())
                .unwrap_or_default()
        })
        .collect()
}

/// The reaches of a directed loop of the graph `edges`, if there is one.
///
/// The walk keeps the reaches it is on and how far along the edges of each it has come; a reach it meets again while it
/// is still on the walk closes a loop, and the reaches from that place on are the loop. A reach the walk leaves is done
/// for: no loop leads through it any more.
fn find_loop(edges: &[Vec<usize>]) -> Option<Vec<usize>> {
    let mut place: Vec<Option<usize>> = vec![None; edges.len()];
    let mut done = vec![false; edges.len()];
    for root in 0..edges.len() {
        if done.get(root).copied().unwrap_or(true) {
            continue;
        }
        let mut path: Vec<usize> = Vec::new();
        let mut cursor: Vec<usize> = Vec::new();
        if let Some(slot) = place.get_mut(root) {
            *slot = Some(0);
        }
        path.push(root);
        cursor.push(0);
        while let Some(&here) = path.last() {
            let along = cursor.last().copied().unwrap_or(0);
            let next = edges.get(here).and_then(|out| out.get(along)).copied();
            if let Some(there) = next {
                if let Some(slot) = cursor.last_mut() {
                    *slot = along.saturating_add(1);
                }
                if let Some(at) = place.get(there).copied().flatten() {
                    return path.get(at..).map(<[usize]>::to_vec);
                }
                if done.get(there).copied().unwrap_or(true) {
                    continue;
                }
                if let Some(slot) = place.get_mut(there) {
                    *slot = Some(path.len());
                }
                path.push(there);
                cursor.push(0);
            } else {
                if let Some(left) = path.pop() {
                    if let Some(slot) = place.get_mut(left) {
                        *slot = None;
                    }
                    if let Some(slot) = done.get_mut(left) {
                        *slot = true;
                    }
                }
                cursor.pop();
            }
        }
    }
    None
}

/// The confluences of `reaches`: every node more than one reach arrives at, or more than one leaves, by node id.
fn confluences_of(reaches: &[Reach]) -> Vec<Confluence> {
    let mut into: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    let mut out: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, reach) in reaches.iter().enumerate() {
        if let Some(node) = reach.nodes.first().copied().filter(|node| joins(*node)) {
            out.entry(node).or_default().push(index);
        }
        if let Some(node) = reach.nodes.get(1).copied().filter(|node| joins(*node)) {
            into.entry(node).or_default().push(index);
        }
    }
    let mut nodes: BTreeSet<i64> = BTreeSet::new();
    nodes.extend(into.keys().copied());
    nodes.extend(out.keys().copied());
    let mut confluences = Vec::new();
    for node in nodes {
        let arriving = into.get(&node).map_or(0, Vec::len);
        let leaving = out.get(&node).map_or(0, Vec::len);
        if arriving < 2 && leaving < 2 {
            continue;
        }
        let mut touching: Vec<usize> = into.get(&node).cloned().unwrap_or_default();
        touching.extend(out.get(&node).cloned().unwrap_or_default());
        touching.sort_unstable();
        touching.dedup();
        let Some(at) = place_of(node, &touching, reaches) else {
            continue;
        };
        confluences.push(Confluence {
            node,
            at,
            reaches: touching
                .iter()
                .filter_map(|&index| reaches.get(index).map(|reach| reach.id.clone()))
                .collect(),
        });
    }
    confluences
}

/// Where the node `node` is in the network: the end of the first reach of `touching` that has it.
fn place_of(node: i64, touching: &[usize], reaches: &[Reach]) -> Option<Pt> {
    for &index in touching {
        let Some(reach) = reaches.get(index) else {
            continue;
        };
        if reach.nodes.first() == Some(&node)
            && let Some(&at) = reach.points.first()
        {
            return Some(at);
        }
        if reach.nodes.get(1) == Some(&node)
            && let Some(&at) = reach.points.last()
        {
            return Some(at);
        }
    }
    None
}

/// A finding about the water.
fn violation(rule: Rule, at: Pt, message: String) -> Violation {
    Violation { rule, at, message }
}

#[cfg(test)]
mod unplaced_tests {
    use super::{MovedReach, unplaced};
    use crate::features::{WaterKind, WaterLine};

    #[test]
    fn a_moved_reach_that_is_on_none_of_its_way_s_lines_is_unplaced() {
        let line = |way, y| WaterLine {
            way,
            points: vec![(0.0, y), (100.0, y)],
            kind: WaterKind::Stream,
            width_m: None,
            intermittent: false,
        };
        let reach = |way: i64, y: f64| MovedReach {
            id: format!("{way}#{y}"),
            way,
            from: vec![(10.0, y), (40.0, y)],
            to: vec![(10.0, y + 1.0), (40.0, y + 1.0)],
            top_m: 4.0,
        };
        // two clipped parts of way 1; way 2 has no line at all
        let drawn = [line(1, 0.0), line(1, 50.0)];
        let moved = [reach(1, 0.0), reach(1, 50.0), reach(1, 7.0), reach(2, 7.0)];
        let ids: Vec<&str> = unplaced(&drawn, &moved)
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(ids, ["1#7"]);
    }
}
