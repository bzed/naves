// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The power lines of OpenStreetMap as lines on the map and the sites where their poles have to stand.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use naves_formats::osm::OsmData;

use super::{LineClass, POWER_PRESET};
use crate::heightmap::MapGeo;
use crate::objects::ObjectId;

/// Why a pole has to stand at a site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteKind {
    /// OpenStreetMap has a pole or tower here.
    Mapped,
    /// The line has turned by more than 5 degrees since the last site.
    Bend,
    /// A long span of a small line is divided here.
    Added,
    /// The line ends here.
    End,
    /// Lines meet or branch here.
    Joint,
    /// The line is cut here at the edge of the map. Usually at the cut itself, with an edge id; where less than
    /// 0.5 m of the stretch leaving the map lies inside the cut, it is the node there, with its node id. Go by the
    /// kind, not the id.
    MapEdge,
}

/// A place where a pole has to stand.
#[derive(Debug, Clone, PartialEq)]
pub struct LineSite {
    /// The stable id of the pole.
    pub id: ObjectId,
    /// Map metres east and north.
    pub at: (f64, f64),
    /// Why a pole stands here.
    pub kind: SiteKind,
}

/// A chain of sites between two ends or joints; always at least two sites.
///
/// A line that returns to the node it started at has that node as its first and as its last site. Without a joint
/// there (a ring of its own) both are the same site with the same id: one pole. At a joint they are two sites of the
/// joint, each with its own id.
///
/// The id of a site at a joint is `power/node/<node>/way/<way>/<k>`, one per line end; `k` counts the ends of one
/// way there from 0. Consumers that put one pole at a joint merge by the node part.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerLine {
    /// The class of the line.
    pub class: LineClass,
    /// The smallest id of the OpenStreetMap ways of the line.
    pub way: i64,
    /// The sites in order; none for a line that is not built.
    pub sites: Vec<LineSite>,
    /// The line as OpenStreetMap draws it, bends without a pole included, in the order of the sites. It is cut where
    /// the sites are, at the edge of the map and at nodes that cannot be placed.
    pub course: Vec<CourseSegment>,
    /// The other ways drawn over a piece of the course, as the index of that piece and the way: they share its nodes
    /// (or nodes that count as the same).
    pub doubled: Vec<(usize, i64)>,
}

/// A straight piece of the OpenStreetMap course of a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CourseSegment {
    /// The way it belongs to; a line may join several ways.
    pub way: i64,
    /// Its start, in map metres.
    pub from: (f64, f64),
    /// Its end, in map metres.
    pub to: (f64, f64),
}

/// A line is cut this far inside the edge of the map, in map metres.
const EDGE_INSET_M: f64 = 1.0;
/// Points nearer than this are one, in map metres.
const SAME_POINT_M: f64 = 0.5;
/// A line that has turned by more than this since its last site needs a pole, in degrees.
const BEND_DEG: f64 = 5.0;
/// The longest span of a small line, in map metres: longer ones are divided evenly.
const MINOR_SPAN_MAX_M: f64 = 90.0;
/// A straight mapped pole of a small line goes if both its spans are shorter than this, in map metres.
const CROWDED_M: f64 = 20.0;

type Point = (f64, f64);

/// An OpenStreetMap node on the map.
#[derive(Debug, Clone, Copy)]
struct Placed {
    at: Point,
    /// Tagged `power=pole` or `power=tower`.
    pole: bool,
}

/// The stretch between two consecutive nodes of a way, each way taken in the direction that does not depend on how
/// it was drawn (see [`canonical`]).
#[derive(Debug, Clone, Copy)]
struct Piece {
    nodes: [i64; 2],
    class: LineClass,
    way: i64,
    /// The position of the first node in the way.
    index: usize,
}

/// Where a line cut at the map edge ends: the way, the node that names it, the position in the way and which end of
/// the piece.
type EdgeKey = (i64, i64, usize, usize);

/// A point of the graph of all lines: a node, or a cut at the map edge.
#[derive(Debug, Clone, Copy)]
struct Vertex {
    /// The node, or for a cut the node inside the map (the node on that side if neither is).
    node: i64,
    cut: Option<EdgeKey>,
    at: Point,
    pole: bool,
    /// A line leaves the map right here.
    at_edge: bool,
}

impl Vertex {
    /// What orders two vertices, whatever the order in which they were met.
    fn key(&self) -> (i64, Option<EdgeKey>) {
        (self.node, self.cut)
    }
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    /// The vertices, in the direction of the way.
    ends: [usize; 2],
    class: LineClass,
    way: i64,
    index: usize,
    /// The first node of the piece in the way, on the map or not.
    first: i64,
}

#[derive(Debug, Default)]
struct Graph {
    vertices: Vec<Vertex>,
    segments: Vec<Segment>,
    /// The segments at each vertex.
    at: Vec<Vec<usize>>,
}

/// A path through the graph: `segments[i]` runs from `vertices[i]` to `vertices[i + 1]`.
#[derive(Debug)]
struct Chain {
    vertices: Vec<usize>,
    segments: Vec<usize>,
    /// Closed, with no joint or end anywhere on it.
    ring: bool,
}

impl Graph {
    fn vertex(&self, i: usize) -> Option<&Vertex> {
        self.vertices.get(i)
    }

    fn add_vertex(&mut self, vertex: Vertex) -> usize {
        self.vertices.push(vertex);
        self.at.push(Vec::new());
        self.vertices.len() - 1
    }

    fn add_segment(&mut self, segment: Segment) {
        let index = self.segments.len();
        for end in segment.ends {
            if let Some(list) = self.at.get_mut(end) {
                list.push(index);
            }
        }
        self.segments.push(segment);
    }

    fn segments_at(&self, vertex: usize) -> &[usize] {
        self.at.get(vertex).map_or(&[], Vec::as_slice)
    }

    /// Lines of both classes meet here.
    fn mixed(&self, vertex: usize) -> bool {
        let mut classes = self
            .segments_at(vertex)
            .iter()
            .filter_map(|&s| self.segments.get(s).map(|s| s.class));
        let first = classes.next();
        classes.any(|c| Some(c) != first)
    }

    /// Lines meet or branch here.
    fn joint(&self, vertex: usize) -> bool {
        self.segments_at(vertex).len() > 2 || self.mixed(vertex)
    }

    /// A line runs on through this vertex.
    fn through(&self, vertex: usize) -> bool {
        self.segments_at(vertex).len() == 2 && !self.mixed(vertex)
    }

    /// Follows the unvisited segment `first` from `start` until a vertex where the line does not run on, or until
    /// it is back at `start`.
    fn walk(&self, start: usize, first: usize, visited: &mut [bool], ring: bool) -> Chain {
        let mut chain = Chain {
            vertices: vec![start],
            segments: Vec::new(),
            ring,
        };
        let (mut here, mut next) = (start, Some(first));
        while let Some(s) = next {
            let (Some(seen), Some(segment)) = (visited.get_mut(s), self.segments.get(s)) else {
                break;
            };
            *seen = true;
            let [a, b] = segment.ends;
            here = if a == here { b } else { a };
            chain.segments.push(s);
            chain.vertices.push(here);
            next = if here != start && self.through(here) {
                self.segments_at(here)
                    .iter()
                    .copied()
                    .find(|&t| visited.get(t) == Some(&false))
            } else {
                None
            };
        }
        chain
    }

    /// Every segment in exactly one chain.
    fn chains(&self) -> Vec<Chain> {
        let mut visited = vec![false; self.segments.len()];
        let mut chains = Vec::new();
        for v in 0..self.vertices.len() {
            if self.through(v) {
                continue;
            }
            for &s in self.segments_at(v) {
                if visited.get(s) == Some(&false) {
                    chains.push(self.walk(v, s, &mut visited, false));
                }
            }
        }
        // what is left are rings on which the line runs on everywhere
        for (s, segment) in self.segments.iter().enumerate() {
            if visited.get(s) == Some(&false) {
                let [start, _] = segment.ends;
                chains.push(self.walk(start, s, &mut visited, true));
            }
        }
        chains
    }

    fn point(&self, vertex: usize) -> Point {
        self.vertex(vertex).map_or((0.0, 0.0), |v| v.at)
    }

    /// The direction of the line from one vertex to another.
    fn direction(&self, from: usize, to: usize) -> Point {
        let (a, b) = (self.point(from), self.point(to));
        (b.0 - a.0, b.1 - a.1)
    }

    /// Gives a chain the start and direction that do not depend on how its ways were drawn. A ring starts at its
    /// smallest node that is a pole or where it turns by more than [`BEND_DEG`], or else at its smallest node.
    fn orient(&self, chain: &mut Chain) {
        let key = |v: &usize| self.vertex(*v).map(Vertex::key);
        if chain.ring {
            // the last vertex repeats the first
            chain.vertices.pop();
            let count = chain.vertices.len();
            let anchor = (0..count)
                .filter_map(|i| {
                    let get = |k: usize| chain.vertices.get(k % count.max(1)).copied();
                    let (before, here, after) = (get(i + count - 1)?, get(i)?, get(i + 1)?);
                    let vertex = self.vertex(here)?;
                    let turns = turned(self.direction(before, here), self.direction(here, after));
                    let plain = !(vertex.pole || turns);
                    Some(((plain, vertex.key()), i))
                })
                .min()
                .map_or(0, |(_, i)| i);
            chain.vertices.rotate_left(anchor);
            chain.segments.rotate_left(anchor);
            if let Some(&first) = chain.vertices.first() {
                chain.vertices.push(first);
            }
        }
        let forward = chain.vertices.iter().map(key);
        let backward = chain.vertices.iter().rev().map(key);
        if backward.lt(forward) {
            chain.vertices.reverse();
            chain.segments.reverse();
        }
    }
}

/// The class of a way, if it is a power line.
fn class_of(tags: &BTreeMap<String, String>) -> Option<LineClass> {
    match tags.get("power").map(String::as_str) {
        Some("minor_line") => Some(LineClass::Minor),
        Some("line") => Some(LineClass::High),
        _ => None,
    }
}

/// The nodes of a way in the direction that does not depend on how it was drawn: the smaller of the list and the
/// list reversed.
fn canonical(nodes: &[i64]) -> Vec<i64> {
    let mut nodes = nodes.to_vec();
    if nodes.iter().rev().lt(nodes.iter()) {
        nodes.reverse();
    }
    nodes
}

/// Whether the direction `to` is more than [`BEND_DEG`] off the direction `from`.
fn turned(from: Point, to: Point) -> bool {
    (from.0 * to.1 - from.1 * to.0)
        .atan2(from.0 * to.0 + from.1 * to.1)
        .abs()
        .to_degrees()
        > BEND_DEG
}

fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The nodes of the power ways that have a place on the map's projection, and the pieces between them.
fn read(data: &OsmData, frame: &MapGeo) -> (BTreeMap<i64, Placed>, Vec<Piece>) {
    let mut placed: BTreeMap<i64, Placed> = BTreeMap::new();
    let mut pieces = Vec::new();
    for (&way, osm) in &data.ways {
        let Some(class) = class_of(&osm.tags) else {
            continue;
        };
        let nodes = canonical(&osm.nodes);
        for id in &nodes {
            let Some(node) = data.nodes.get(id) else {
                continue;
            };
            let Ok(at) = frame.to_map(node.lat, node.lon) else {
                continue;
            };
            if at.0.is_finite() && at.1.is_finite() {
                let pole = matches!(
                    node.tags.get("power").map(String::as_str),
                    Some("pole" | "tower")
                );
                placed.insert(*id, Placed { at, pole });
            }
        }
        for (index, pair) in nodes.windows(2).enumerate() {
            if let [a, b] = *pair
                && placed.contains_key(&a)
                && placed.contains_key(&b)
            {
                pieces.push(Piece {
                    nodes: [a, b],
                    class,
                    way,
                    index,
                });
            }
        }
    }
    (placed, pieces)
}

/// The node that stands for `id`, after the merges so far.
fn stands_for(same: &mut BTreeMap<i64, i64>, id: i64) -> i64 {
    let mut root = id;
    while let Some(&next) = same.get(&root) {
        root = next;
    }
    let mut here = id;
    while here != root {
        here = same.insert(here, root).unwrap_or(root);
    }
    root
}

/// The ways whose pieces were dropped for lying on the piece of another, by the way and position of the piece kept.
type Doubled = BTreeMap<(i64, usize), Vec<i64>>;

/// Makes one node of nodes joined by a piece shorter than [`SAME_POINT_M`], until no piece is that short, and keeps
/// one of the pieces of a class between the same two nodes.
///
/// The node that stays is a pole before any other, then a node where lines meet, then the smaller id; it keeps its
/// place, and only its own distance to a neighbour decides whether that one joins it. So a long row of close nodes
/// is thinned out, not drawn together into one. Each node is taken once, in that order, and takes its neighbours;
/// the neighbours it gets from them are checked against it too.
fn merge(placed: &BTreeMap<i64, Placed>, pieces: &mut Vec<Piece>) -> Doubled {
    let mut near: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    let mut classes: BTreeSet<(i64, LineClass)> = BTreeSet::new();
    for piece in pieces.iter() {
        let [a, b] = piece.nodes;
        classes.extend([(a, piece.class), (b, piece.class)]);
        if a != b {
            near.entry(a).or_default().insert(b);
            near.entry(b).or_default().insert(a);
        }
    }
    let rank: BTreeMap<i64, (bool, bool, i64)> = near
        .iter()
        .map(|(&id, others)| {
            let pole = placed.get(&id).is_some_and(|p| p.pole);
            let mixed = classes
                .range((id, LineClass::Minor)..=(id, LineClass::High))
                .count()
                > 1;
            (id, (!pole, !(others.len() > 2 || mixed), id))
        })
        .collect();
    let mut order: Vec<(bool, bool, i64)> = rank.values().copied().collect();
    order.sort_unstable();
    let mut same: BTreeMap<i64, i64> = BTreeMap::new();
    for (_, _, id) in order {
        if same.contains_key(&id) {
            continue;
        }
        let mut here = id;
        let mut check: Vec<i64> = near.get(&id).into_iter().flatten().copied().collect();
        while let Some(other) = check.pop() {
            let other = stands_for(&mut same, other);
            let (Some(p), Some(q)) = (placed.get(&here), placed.get(&other)) else {
                continue;
            };
            if other == here || distance(p.at, q.at) >= SAME_POINT_M {
                continue;
            }
            let (stays, goes) = if rank.get(&here) < rank.get(&other) {
                (here, other)
            } else {
                (other, here)
            };
            same.insert(goes, stays);
            let moved = near.remove(&goes).unwrap_or_default();
            check.extend(moved.iter().copied());
            near.entry(stays).or_default().extend(moved);
            here = stays;
        }
    }
    let mut seen: BTreeMap<(i64, i64, LineClass), (i64, usize)> = BTreeMap::new();
    let mut doubled = Doubled::new();
    pieces.retain_mut(|piece| {
        piece.nodes = piece.nodes.map(|id| stands_for(&mut same, id));
        let [a, b] = piece.nodes;
        if a == b {
            return false;
        }
        match seen.entry((a.min(b), a.max(b), piece.class)) {
            Entry::Vacant(free) => {
                free.insert((piece.way, piece.index));
                true
            }
            Entry::Occupied(kept) => {
                doubled.entry(*kept.get()).or_default().push(piece.way);
                false
            }
        }
    });
    doubled
}

/// The shares of the way from `p` to `q` between which it lies in the square from `low` to `high` (Liang and Barsky).
pub(crate) fn clip(p: Point, q: Point, low: f64, high: f64) -> Option<(f64, f64)> {
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for (step, room) in [
        (-dx, p.0 - low),
        (dx, high - p.0),
        (-dy, p.1 - low),
        (dy, high - p.1),
    ] {
        if step < 0.0 {
            from = from.max(room / step);
        } else if step > 0.0 {
            to = to.min(room / step);
        } else if room < 0.0 {
            return None;
        }
    }
    (from <= to).then_some((from, to))
}

/// The graph of the pieces on the map.
fn graph(placed: &BTreeMap<i64, Placed>, pieces: &[Piece], map_size_m: f64) -> Graph {
    let (low, high) = (EDGE_INSET_M, map_size_m - EDGE_INSET_M);
    let inside = |p: Point| (low..=high).contains(&p.0) && (low..=high).contains(&p.1);
    let mut graph = Graph::default();
    let mut of_node: BTreeMap<i64, usize> = BTreeMap::new();
    let mut at_edge = BTreeSet::new();
    for piece in pieces {
        let [a, b] = piece.nodes;
        let (Some(&pa), Some(&pb)) = (placed.get(&a), placed.get(&b)) else {
            continue;
        };
        let Some((from, to)) = clip(pa.at, pb.at, low, high) else {
            continue;
        };
        let lerp = |t: f64| {
            (
                (pa.at.0 + t * (pb.at.0 - pa.at.0)).clamp(low, high),
                (pa.at.1 + t * (pb.at.1 - pa.at.1)).clamp(low, high),
            )
        };
        let (a_in, b_in) = (inside(pa.at), inside(pb.at));
        let start = if a_in { pa.at } else { lerp(from) };
        let end = if b_in { pb.at } else { lerp(to) };
        let length = distance(start, end);
        if !length.is_finite() {
            continue;
        }
        if !(a_in && b_in) && length < SAME_POINT_M {
            // too little of it is on the map; a node inside is where the line leaves
            at_edge.extend(a_in.then_some(a));
            at_edge.extend(b_in.then_some(b));
            continue;
        }
        let mut vertex = |side: usize, id: i64, node: Placed, is_in: bool, cut_at: Point| {
            if is_in {
                return *of_node.entry(id).or_insert_with(|| {
                    graph.add_vertex(Vertex {
                        node: id,
                        cut: None,
                        at: node.at,
                        pole: node.pole,
                        at_edge: false,
                    })
                });
            }
            let other_inside = if side == 0 { (b_in, b) } else { (a_in, a) };
            let name = if other_inside.0 { other_inside.1 } else { id };
            graph.add_vertex(Vertex {
                node: name,
                cut: Some((piece.way, name, piece.index, side)),
                at: cut_at,
                pole: false,
                at_edge: true,
            })
        };
        let ends = [vertex(0, a, pa, a_in, start), vertex(1, b, pb, b_in, end)];
        graph.add_segment(Segment {
            ends,
            class: piece.class,
            way: piece.way,
            index: piece.index,
            first: a,
        });
    }
    for id in at_edge {
        if let Some(vertex) = of_node.get(&id).and_then(|&v| graph.vertices.get_mut(v)) {
            vertex.at_edge = true;
        }
    }
    graph
}

/// A site before its id has its number.
#[derive(Debug)]
struct Draft {
    /// The part of the id between the preset and the number.
    feature: String,
    /// Orders the sites that share a `feature`: way, position in it, then end or count.
    order: (i64, usize, usize),
    /// The number of the first of them.
    first: u32,
    at: Point,
    kind: SiteKind,
}

/// A site chosen on a chain: its position in the chain's vertices.
#[derive(Debug, Clone, Copy)]
struct Chosen {
    i: usize,
    kind: SiteKind,
}

/// The vertices of a chain that need a pole, both ends among them.
fn choose(graph: &Graph, chain: &Chain, class: LineClass) -> Vec<Chosen> {
    let last = chain.vertices.len().saturating_sub(1);
    let vertex = |i: usize| chain.vertices.get(i).copied();
    let end = |i: usize| {
        let v = vertex(i)?;
        let here = graph.vertex(v)?;
        let kind = if chain.ring {
            if here.pole {
                SiteKind::Mapped
            } else {
                SiteKind::Bend
            }
        } else if graph.joint(v) {
            SiteKind::Joint
        } else if here.at_edge {
            SiteKind::MapEdge
        } else {
            SiteKind::End
        };
        Some(Chosen { i, kind })
    };
    let at = |i: usize| vertex(i).map_or((0.0, 0.0), |v| graph.point(v));
    let pole = |i: usize| {
        vertex(i)
            .and_then(|v| graph.vertex(v))
            .is_some_and(|v| v.pole)
    };
    // the direction in which the line leaves the vertex at `i`
    let leaves = |i: usize| match (vertex(i), vertex(i + 1)) {
        (Some(v), Some(w)) => graph.direction(v, w),
        _ => (0.0, 0.0),
    };
    // the mapped pole that ends a small line in place of the cut at the map edge beside it: the nearest to the cut
    let ends_at = |end: usize, inward: &mut dyn Iterator<Item = usize>| {
        let cut = vertex(end)
            .and_then(|v| graph.vertex(v))
            .is_some_and(|v| v.cut.is_some());
        (class == LineClass::Minor && !chain.ring && cut)
            .then(|| {
                inward
                    .take_while(|&i| distance(at(end), at(i)) < CROWDED_M)
                    .find(|&i| pole(i))
            })
            .flatten()
    };
    let (low, high) = (
        ends_at(0, &mut (1..last)),
        ends_at(last, &mut (1..last).rev()),
    );
    let moved = |i: usize| {
        Some(Chosen {
            i,
            kind: SiteKind::MapEdge,
        })
    };
    let start = low.unwrap_or(0);
    let stop = high.unwrap_or(last);
    let mut chosen: Vec<Chosen> = low.map_or_else(|| end(0), moved).into_iter().collect();
    // the direction in which the line left the last site
    let mut reference = leaves(start);
    let mut before = at(start);
    for i in start + 1..stop {
        let bend = turned(reference, leaves(i));
        let kind = match (pole(i), bend) {
            (true, _) => SiteKind::Mapped,
            (false, true) => SiteKind::Bend,
            (false, false) => continue,
        };
        if class == LineClass::Minor && kind == SiteKind::Mapped && !bend {
            // without this pole, the next site is the next one seen from the last
            let next = (i + 1..stop)
                .find(|&j| pole(j) || turned(reference, leaves(j)))
                .unwrap_or(stop);
            let crowded = distance(before, at(i)) < CROWDED_M
                && distance(at(i), at(next)) < CROWDED_M
                && distance(before, at(next)) >= SAME_POINT_M;
            if crowded {
                continue;
            }
        }
        chosen.push(Chosen { i, kind });
        reference = leaves(i);
        before = at(i);
    }
    // one pole beside both cuts is one site only
    if stop > start || chain.ring {
        chosen.extend(high.map_or_else(|| end(last), moved));
    }
    if class == LineClass::Minor && !chain.ring {
        drop_cuts_beside_a_site(graph, chain, &mut chosen);
        // a line has two sites: with one it is not built
        if chosen.len() < 2 {
            chosen.clear();
        }
    }
    chosen
}

/// Drops a cut at the map edge that is closer than [`CROWDED_M`] to the site beside it, so that no two poles stand
/// side by side at the edge: that site ends the line. A mapped pole has already taken the place of its cut in
/// [`choose`]; what is left here is the pole that is built at a bend, or the other end of a short line.
fn drop_cuts_beside_a_site(graph: &Graph, chain: &Chain, chosen: &mut Vec<Chosen>) {
    for at_start in [true, false] {
        let len = chosen.len();
        if len < 2 {
            return;
        }
        let (end, inner) = if at_start { (0, 1) } else { (len - 1, len - 2) };
        let (Some(&end_site), Some(&inner_site)) = (chosen.get(end), chosen.get(inner)) else {
            return;
        };
        let vertex = |c: Chosen| chain.vertices.get(c.i).and_then(|&v| graph.vertex(v));
        let (Some(cut), Some(other)) = (vertex(end_site), vertex(inner_site)) else {
            return;
        };
        if cut.cut.is_some() && distance(cut.at, other.at) < CROWDED_M {
            if let Some(site) = chosen.get_mut(inner) {
                site.kind = SiteKind::MapEdge;
            }
            chosen.remove(end);
        }
    }
}

/// The draft of a chosen vertex.
fn draft(graph: &Graph, chain: &Chain, site: Chosen) -> Option<Draft> {
    let v = chain.vertices.get(site.i).copied()?;
    let vertex = graph.vertex(v)?;
    // the segment of the chain that ends here; at the start of the chain, the one that begins here
    let segment = chain
        .segments
        .get(site.i.saturating_sub(1))
        .and_then(|&s| graph.segments.get(s))?;
    let end = usize::from(segment.ends.first() != Some(&v));
    let feature = match (vertex.cut, site.kind) {
        (Some((way, node, _, _)), _) => format!("way/{way}/edge/{node}"),
        (None, SiteKind::Joint) => format!("node/{}/way/{}", vertex.node, segment.way),
        (None, _) => format!("node/{}", vertex.node),
    };
    Some(Draft {
        feature,
        order: (segment.way, segment.index, end),
        first: 0,
        at: vertex.at,
        kind: site.kind,
    })
}

/// The sites that divide a span of a small line longer than [`MINOR_SPAN_MAX_M`], in the order of the chain. They
/// are named after the node before them: where the span comes onto the map, the node off the map that its way comes
/// from; else the node at one end of the span, the end at a node rather than at the map edge, else the one whose way,
/// and place in the way, comes first.
fn added(graph: &Graph, chain: &Chain, from: Chosen, to: Chosen) -> Vec<Draft> {
    let segment_at = |i: usize| chain.segments.get(i).and_then(|&s| graph.segments.get(s));
    let vertex_at = |i: usize| {
        let v = chain.vertices.get(i).copied()?;
        graph.vertex(v).map(|vertex| (v, vertex))
    };
    let (Some((va, a)), Some((_, b))) = (vertex_at(from.i), vertex_at(to.i)) else {
        return Vec::new();
    };
    let length = distance(a.at, b.at);
    let parts = (length / MINOR_SPAN_MAX_M).ceil();
    if !(parts >= 2.0 && parts.is_finite()) {
        return Vec::new();
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number from 2 on; a span lies on the map, so it is far below u32::MAX"
    )]
    let parts = parts as u32;
    let (Some(first), Some(last)) = (segment_at(from.i), segment_at(to.i.saturating_sub(1))) else {
        return Vec::new();
    };
    // a cut at the first node of its piece: the way comes onto the map there
    let enters = |v: &Vertex| v.cut.is_some_and(|(_, _, _, side)| side == 0);
    let from_start = match (a.cut.is_some(), b.cut.is_some()) {
        _ if enters(a) => true,
        _ if enters(b) => false,
        (true, false) => false,
        (false, true) => true,
        _ => {
            let (ka, kb) = ((first.way, first.index), (last.way, last.index));
            ka < kb || (ka == kb && first.ends.first() == Some(&va))
        }
    };
    let (anchor, segment) = if from_start { (a, first) } else { (b, last) };
    let node = if enters(anchor) {
        segment.first
    } else {
        anchor.node
    };
    (1..parts)
        .map(|j| {
            let t = f64::from(j) / f64::from(parts);
            let count = if from_start { j } else { parts - j };
            Draft {
                feature: format!("way/{}/after/{node}", segment.way),
                order: (
                    segment.way,
                    segment.index,
                    usize::try_from(count).unwrap_or(usize::MAX),
                ),
                first: 1,
                at: (
                    a.at.0 + t * (b.at.0 - a.at.0),
                    a.at.1 + t * (b.at.1 - a.at.1),
                ),
                kind: SiteKind::Added,
            }
        })
        .collect()
}

/// A line before its sites have their ids.
#[derive(Debug)]
struct Unnamed {
    class: LineClass,
    way: i64,
    sites: Vec<Draft>,
    /// The last site is the first one again.
    ring: bool,
    course: Vec<CourseSegment>,
    doubled: Vec<(usize, i64)>,
}

fn unnamed(graph: &Graph, mut chain: Chain, doubled: &Doubled) -> Option<Unnamed> {
    graph.orient(&mut chain);
    let segments = || chain.segments.iter().filter_map(|&s| graph.segments.get(s));
    let class = segments().next()?.class;
    let way = segments().map(|s| s.way).min()?;
    let chosen = choose(graph, &chain, class);
    let mut sites = Vec::new();
    for pair in chosen.windows(2) {
        let [from, to] = *pair else { continue };
        sites.extend(draft(graph, &chain, from));
        if class == LineClass::Minor {
            sites.extend(added(graph, &chain, from, to));
        }
    }
    // the closing site of a ring is a copy of the first, made when that has its id
    if !chain.ring {
        sites.extend(chosen.last().and_then(|&c| draft(graph, &chain, c)));
    }
    let course = chain
        .vertices
        .windows(2)
        .zip(segments())
        .filter_map(|(ends, segment)| match *ends {
            [a, b] => Some(CourseSegment {
                way: segment.way,
                from: graph.point(a),
                to: graph.point(b),
            }),
            _ => None,
        })
        .collect();
    let doubled = segments()
        .enumerate()
        .flat_map(|(k, s)| {
            let ways = doubled.get(&(s.way, s.index)).into_iter().flatten();
            ways.map(move |&way| (k, way))
        })
        .collect();
    Some(Unnamed {
        class,
        way,
        sites,
        ring: chain.ring,
        course,
        doubled,
    })
}

/// A draft to be numbered: its feature, its order, then the line, the place in the line and the first number.
type Numbered<'a> = (&'a str, (i64, usize, usize), usize, usize, u32);

/// Numbers the sites that would share an id, in the order of their place in the ways.
fn name(lines: Vec<Unnamed>) -> Vec<PowerLine> {
    let mut numbers: Vec<Vec<u32>> = lines.iter().map(|l| vec![0; l.sites.len()]).collect();
    let mut all: Vec<Numbered<'_>> = lines
        .iter()
        .enumerate()
        .flat_map(|(l, line)| {
            line.sites
                .iter()
                .enumerate()
                .map(move |(s, d)| (d.feature.as_str(), d.order, l, s, d.first))
        })
        .collect();
    all.sort_unstable();
    let mut previous: Option<(&str, u32)> = None;
    for (feature, _, line, site, first) in all {
        let number = match previous {
            Some((f, n)) if f == feature => n.saturating_add(1),
            _ => first,
        };
        previous = Some((feature, number));
        if let Some(slot) = numbers.get_mut(line).and_then(|l| l.get_mut(site)) {
            *slot = number;
        }
    }
    lines
        .into_iter()
        .zip(numbers)
        .map(|(line, numbers)| {
            let mut sites: Vec<LineSite> = line
                .sites
                .into_iter()
                .zip(numbers)
                .map(|(d, slot)| LineSite {
                    id: ObjectId {
                        preset: POWER_PRESET.to_string(),
                        feature: d.feature,
                        slot,
                    },
                    at: d.at,
                    kind: d.kind,
                })
                .collect();
            if line.ring {
                sites.extend(sites.first().cloned());
            }
            PowerLine {
                class: line.class,
                way: line.way,
                sites,
                course: line.course,
                doubled: line.doubled,
            }
        })
        .collect()
}

/// The lines of the `power=line` and `power=minor_line` ways of `data` on the map (design 5.3, 5.8).
///
/// Nodes joined by a stretch under 0.5 m are one, a pole or joint among them staying. Ways of one class that meet at a
/// node nothing else uses are one line. A node where three or more line ends or both classes meet cuts the lines
/// there, a way that crosses another or itself included. A site is every node tagged `power=pole` or `tower`, every
/// end and joint, and every node where the line has turned by more than 5 degrees since the last site, so a gradual
/// curve gets sites too, and a line that comes back to its start has one on the way. Small lines get sites on spans
/// over 90 m and lose poles closer than 20 m on both sides where the line has not turned that far. The lines are cut
/// 1 m inside the map edge and at nodes that cannot be placed. A small line gets no pole at a cut that has another
/// site within 20 m: it ends at the last mapped pole before the cut, and where no mapped pole is that near, at the
/// pole of a bend (or at its other end). A line left with one site has none and is not built: it keeps its course,
/// and is no arm of a joint.
///
/// The result is sorted by class, way and first site and does not depend on the direction in which a way was drawn.
#[must_use]
pub fn power_lines(data: &OsmData, frame: &MapGeo) -> Vec<PowerLine> {
    let (placed, mut pieces) = read(data, frame);
    let doubled = merge(&placed, &mut pieces);
    let graph = graph(&placed, &pieces, frame.map_size_m());
    let lines = graph
        .chains()
        .into_iter()
        .filter_map(|chain| unnamed(&graph, chain, &doubled))
        .collect();
    let mut lines = name(lines);
    lines.sort_by(|a, b| {
        (a.class, a.way).cmp(&(b.class, b.way)).then_with(|| {
            a.sites
                .iter()
                .map(|s| &s.id)
                .cmp(b.sites.iter().map(|s| &s.id))
        })
    });
    lines
}
