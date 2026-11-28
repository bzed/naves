// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project's own copy of OSM data: selecting what an import window needs from the extracts.
//!
//! [`select`] streams `.osm.pbf` extracts (up to a country, never read whole) in a few passes and returns the elements
//! that rules 1 to 5 of section 5.1 of the OSM store design keep for a window: the nodes inside it, the ways that use
//! them with all their nodes, the relations that refer to them (area relations complete), and the areas that enclose
//! the window without having a node inside it. Elements keep all their tags; changeset, user and timestamp are never
//! read. The same id in several files is one element, chosen independent of the order of the files.
//!
//! What is an area for rule 4: a closed way or a `type=multipolygon` relation that [`crate::osm::read_land`] looks at
//! (ground class or lot), or one that carries one of the keys in [`AREA_KEYS`]. Closed ways with a `building` tag are
//! not candidates (see [`AREA_KEYS`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use osmpbf::{Element, ElementReader};

use crate::landcover::GeoWindow;
use crate::osm::{OsmError, guarded, is_land_area};
use crate::osmdata::{relation_members, tag_map};

/// Tag keys that make a closed way or a multipolygon relation an area for rule 4, beside what `read_land` knows.
///
/// A closed way tagged `building` is left out: a country has millions of them, rule 4 would have to keep the node
/// lists and positions of all of them, and a building overlaps a window without a node inside it only at a corner.
/// Multipolygon relations tagged `building` count, there are few.
pub const AREA_KEYS: [&str; 12] = [
    "landuse",
    "natural",
    "water",
    "waterway",
    "leisure",
    "amenity",
    "tourism",
    "building",
    "place",
    "military",
    "aerialway",
    "piste:type",
];

/// How many elements of each kind a [`Selection`] holds, and how often the files were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SelectStats {
    /// Nodes selected.
    pub nodes: usize,
    /// Ways selected.
    pub ways: usize,
    /// Relations selected.
    pub relations: usize,
    /// Full passes over the set of files that the selection made.
    pub passes: usize,
}

/// What [`select`] found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Selection {
    /// The selected elements.
    pub data: OsmData,
    /// Counts.
    pub stats: SelectStats,
}

type Point = (f64, f64);

fn inside(window: GeoWindow, lat: f64, lon: f64) -> bool {
    window.south <= lat && lat <= window.north && window.west <= lon && lon <= window.east
}

fn node_of(element: &Element<'_>) -> Option<(i64, f64, f64)> {
    match element {
        Element::Node(n) => Some((n.id(), n.lat(), n.lon())),
        Element::DenseNode(n) => Some((n.id(), n.lat(), n.lon())),
        _ => None,
    }
}

fn has_key<'a>(mut tags: impl Iterator<Item = (&'a str, &'a str)>, wanted: &[&str]) -> bool {
    tags.any(|(k, _)| wanted.contains(&k))
}

fn is_multipolygon<'a>(mut tags: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
    tags.any(|(k, v)| k == "type" && v == "multipolygon")
}

fn way_of(w: &osmpbf::Way<'_>) -> Way {
    Way {
        id: w.id(),
        nodes: w.refs().collect(),
        tags: tag_map(w.tags()),
    }
}

fn is_closed(way: &Way) -> bool {
    way.nodes.len() >= 4 && way.nodes.first() == way.nodes.last()
}

/// The result of one pass over one file, merged in any order.
trait Part: Default + Send {
    fn merge(&mut self, other: Self);
}

/// One pass over all `paths`: `map` turns an element into a part.
fn pass<P: Part>(
    paths: &[PathBuf],
    passes: &mut usize,
    name: &str,
    map: impl Fn(Element<'_>) -> P + Sync + Send,
) -> Result<P, OsmError> {
    *passes += 1;
    tracing::info!(
        pass = *passes,
        what = name,
        files = paths.len(),
        "reading the extracts"
    );
    let mut total = P::default();
    for path in paths {
        let one = guarded(|| {
            let reader = ElementReader::from_path(path)?;
            Ok(reader.par_map_reduce(&map, P::default, |mut a, b| {
                a.merge(b);
                a
            })?)
        })
        .map_err(|source| OsmError::File {
            path: path.clone(),
            source: Box::new(source),
        })?;
        total.merge(one);
    }
    Ok(total)
}

/// A failure inside a mapping function, kept until the pass ends.
#[derive(Default)]
struct Failure(Option<OsmError>);

impl Failure {
    fn merge(&mut self, other: Self) {
        if self.0.is_none() {
            self.0 = other.0;
        }
    }
    fn check(self) -> Result<(), OsmError> {
        self.0.map_or(Ok(()), Err)
    }
}

fn members_of(relation: &osmpbf::Relation<'_>, failure: &mut Failure) -> Vec<Member> {
    match relation_members(relation) {
        Ok(members) => members,
        Err(e) => {
            failure.0.get_or_insert(e);
            Vec::new()
        }
    }
}

/// Pass 1: nodes in the window, area ways, candidate area relations.
#[derive(Default)]
struct Start {
    window_nodes: BTreeSet<i64>,
    area_ways: Vec<Way>,
    area_relations: Vec<Relation>,
    failure: Failure,
}

impl Part for Start {
    fn merge(&mut self, mut other: Self) {
        self.window_nodes.append(&mut other.window_nodes);
        self.area_ways.append(&mut other.area_ways);
        self.area_relations.append(&mut other.area_relations);
        self.failure.merge(other.failure);
    }
}

/// Pass 2: ways that use a window node, and the member ways of the candidate area relations.
#[derive(Default)]
struct Ways {
    kept: Vec<Way>,
    /// Ways in `skip` that use a window node: not output, but they make their relations count as kept.
    known: BTreeSet<i64>,
    members: Vec<Way>,
}

impl Part for Ways {
    fn merge(&mut self, mut other: Self) {
        self.kept.append(&mut other.kept);
        self.known.append(&mut other.known);
        self.members.append(&mut other.members);
    }
}

/// Pass 3: relations with a kept member, and the positions of the nodes of candidate areas.
#[derive(Default)]
struct Relations {
    kept: Vec<Relation>,
    positions: Vec<(i64, Point)>,
    failure: Failure,
}

impl Part for Relations {
    fn merge(&mut self, mut other: Self) {
        self.kept.append(&mut other.kept);
        self.positions.append(&mut other.positions);
        self.failure.merge(other.failure);
    }
}

#[derive(Default)]
struct WaysOnly(Vec<Way>);

impl Part for WaysOnly {
    fn merge(&mut self, mut other: Self) {
        self.0.append(&mut other.0);
    }
}

#[derive(Default)]
struct Nodes(Vec<Node>);

impl Part for Nodes {
    fn merge(&mut self, mut other: Self) {
        self.0.append(&mut other.0);
    }
}

fn node_order(a: &Node, b: &Node) -> std::cmp::Ordering {
    a.id.cmp(&b.id)
        .then_with(|| a.lat.total_cmp(&b.lat))
        .then_with(|| a.lon.total_cmp(&b.lon))
        .then_with(|| a.tags.cmp(&b.tags))
}

fn way_order(a: &Way, b: &Way) -> std::cmp::Ordering {
    a.id.cmp(&b.id)
        .then_with(|| a.nodes.cmp(&b.nodes))
        .then_with(|| a.tags.cmp(&b.tags))
}

fn member_key(m: &Member) -> (u8, i64, &str) {
    let kind = match m.kind {
        MemberType::Node => 0,
        MemberType::Way => 1,
        MemberType::Relation => 2,
    };
    (kind, m.id, m.role.as_str())
}

fn relation_order(a: &Relation, b: &Relation) -> std::cmp::Ordering {
    a.id.cmp(&b.id)
        .then_with(|| {
            a.members
                .iter()
                .map(member_key)
                .cmp(b.members.iter().map(member_key))
        })
        .then_with(|| a.tags.cmp(&b.tags))
}

/// One element per id, the first in `order`: the same whatever the order of the files.
fn unique<T>(
    mut all: Vec<T>,
    id: impl Fn(&T) -> i64,
    order: impl Fn(&T, &T) -> std::cmp::Ordering,
) -> BTreeMap<i64, T> {
    all.sort_by(order);
    let mut map = BTreeMap::new();
    for element in all {
        map.entry(id(&element)).or_insert(element);
    }
    map
}

fn bbox_touches(window: GeoWindow, points: impl Iterator<Item = Point>) -> bool {
    let (mut south, mut north) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut west, mut east) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut any = false;
    for (lat, lon) in points {
        any = true;
        south = south.min(lat);
        north = north.max(lat);
        west = west.min(lon);
        east = east.max(lon);
    }
    any && south <= window.north
        && north >= window.south
        && west <= window.east
        && east >= window.west
}

/// Selects, from the `.osm.pbf` files `paths`, every element that rules 1 to 5 of the design keep for `window`,
/// except the ids that are in `skip` (an extend never replaces an element and does not add what the copy has).
///
/// The files are streamed in up to five passes: window nodes, area ways and area relations; ways that use window
/// nodes; relations with a kept member and the positions of area nodes; member ways of area relations that are not
/// known yet (skipped when there are none); the nodes of every kept way. Memory holds id sets and the kept elements,
/// plus positions for the nodes of closed area ways.
///
/// # Errors
///
/// [`OsmError::File`], naming the first file that cannot be read or is damaged.
#[expect(clippy::too_many_lines, reason = "the passes read best in sequence")]
pub fn select(paths: &[PathBuf], window: GeoWindow, skip: &OsmData) -> Result<Selection, OsmError> {
    let mut passes = 0;

    // 1: window nodes, closed area ways, area relations
    let start: Start = pass(paths, &mut passes, "window nodes and areas", |element| {
        let mut part = Start::default();
        match &element {
            Element::Way(w) => {
                if !skip.ways.contains_key(&w.id())
                    && (is_land_area(w.tags())
                        || has_key(w.tags(), &AREA_KEYS) && !has_key(w.tags(), &["building"]))
                {
                    let way = way_of(w);
                    if is_closed(&way) {
                        part.area_ways.push(way);
                    }
                }
            }
            Element::Relation(r) => {
                if !skip.relations.contains_key(&r.id())
                    && is_multipolygon(r.tags())
                    && (is_land_area(r.tags()) || has_key(r.tags(), &AREA_KEYS))
                {
                    part.area_relations.push(Relation {
                        id: r.id(),
                        members: members_of(r, &mut part.failure),
                        tags: tag_map(r.tags()),
                    });
                }
            }
            other => {
                if let Some((id, lat, lon)) = node_of(other)
                    && inside(window, lat, lon)
                {
                    part.window_nodes.insert(id);
                }
            }
        }
        part
    })?;
    start.failure.check()?;
    let window_nodes = start.window_nodes;
    let area_ways = unique(start.area_ways, |w| w.id, way_order);
    let area_relations = unique(start.area_relations, |r| r.id, relation_order);
    let candidate_members: BTreeSet<i64> = area_relations
        .values()
        .flat_map(|r| r.members.iter())
        .filter(|m| m.kind == MemberType::Way)
        .map(|m| m.id)
        .collect();

    // 2: ways using window nodes; member ways of area relations
    let found: Ways = pass(paths, &mut passes, "ways", |element| {
        let mut part = Ways::default();
        if let Element::Way(w) = &element {
            if w.refs().any(|n| window_nodes.contains(&n)) {
                if skip.ways.contains_key(&w.id()) {
                    part.known.insert(w.id());
                } else {
                    part.kept.push(way_of(w));
                }
            }
            if candidate_members.contains(&w.id()) {
                part.members.push(way_of(w));
            }
        }
        part
    })?;
    let known_ways = found.known;
    let mut kept_ways = unique(found.kept, |w| w.id, way_order);
    let member_ways = unique(found.members, |w| w.id, way_order);

    // 3: relations with a kept member; positions of the nodes of candidate areas
    let mut candidate_nodes: BTreeSet<i64> = BTreeSet::new();
    for way in area_ways.values().chain(member_ways.values()) {
        candidate_nodes.extend(way.nodes.iter().copied());
    }
    let found: Relations = pass(paths, &mut passes, "relations and area nodes", |element| {
        let mut part = Relations::default();
        match &element {
            Element::Relation(r) => {
                if !skip.relations.contains_key(&r.id()) {
                    let members = members_of(r, &mut part.failure);
                    let has_kept = members.iter().any(|m| match m.kind {
                        MemberType::Node => window_nodes.contains(&m.id),
                        MemberType::Way => {
                            kept_ways.contains_key(&m.id) || known_ways.contains(&m.id)
                        }
                        MemberType::Relation => false,
                    });
                    if has_kept {
                        part.kept.push(Relation {
                            id: r.id(),
                            members,
                            tags: tag_map(r.tags()),
                        });
                    }
                }
            }
            other => {
                if let Some((id, lat, lon)) = node_of(other)
                    && candidate_nodes.contains(&id)
                {
                    part.positions.push((id, (lat, lon)));
                }
            }
        }
        part
    })?;
    found.failure.check()?;
    let mut relations = unique(found.kept, |r| r.id, relation_order);
    let positions: BTreeMap<i64, Point> = {
        let mut all = found.positions;
        all.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.0.total_cmp(&b.1.0))
                .then_with(|| a.1.1.total_cmp(&b.1.1))
        });
        let mut map = BTreeMap::new();
        for (id, p) in all {
            map.entry(id).or_insert(p);
        }
        map
    };
    drop(candidate_nodes);

    // rule 4: areas whose bounding box overlaps the window
    let points_of = |way: &Way| {
        way.nodes
            .iter()
            .filter_map(|n| positions.get(n).copied())
            .collect::<Vec<_>>()
    };
    for (id, way) in &area_ways {
        if !kept_ways.contains_key(id) && bbox_touches(window, points_of(way).into_iter()) {
            kept_ways.insert(*id, way.clone());
        }
    }
    for (id, relation) in &area_relations {
        let points = relation
            .members
            .iter()
            .filter(|m| m.kind == MemberType::Way)
            .filter_map(|m| member_ways.get(&m.id))
            .flat_map(&points_of);
        if bbox_touches(window, points) {
            relations.entry(*id).or_insert_with(|| relation.clone());
        }
    }

    // rule 3: every member way of a kept area relation
    let mut need: BTreeSet<i64> = BTreeSet::new();
    for relation in relations
        .values()
        .filter(|r| r.tags.get("type").is_some_and(|t| t == "multipolygon"))
    {
        for m in relation
            .members
            .iter()
            .filter(|m| m.kind == MemberType::Way)
        {
            if skip.ways.contains_key(&m.id) || kept_ways.contains_key(&m.id) {
                continue;
            }
            match area_ways.get(&m.id).or_else(|| member_ways.get(&m.id)) {
                Some(way) => {
                    kept_ways.insert(m.id, way.clone());
                }
                None => {
                    need.insert(m.id);
                }
            }
        }
    }
    if !need.is_empty() {
        let found: WaysOnly = pass(paths, &mut passes, "member ways", |element| {
            let mut part = WaysOnly::default();
            if let Element::Way(w) = &element
                && need.contains(&w.id())
            {
                part.0.push(way_of(w));
            }
            part
        })?;
        for (id, way) in unique(found.0, |w| w.id, way_order) {
            kept_ways.entry(id).or_insert(way);
        }
    }

    // 5: the nodes of every kept way, and the window nodes
    let mut wanted = window_nodes;
    for way in kept_ways.values() {
        wanted.extend(way.nodes.iter().copied());
    }
    let found: Nodes = pass(paths, &mut passes, "nodes", |element| {
        let mut part = Nodes::default();
        if let Some((id, lat, lon)) = node_of(&element)
            && wanted.contains(&id)
            && !skip.nodes.contains_key(&id)
        {
            let tags = match &element {
                Element::Node(n) => tag_map(n.tags()),
                Element::DenseNode(n) => tag_map(n.tags()),
                _ => BTreeMap::new(),
            };
            part.0.push(Node { id, lat, lon, tags });
        }
        part
    })?;
    let nodes = unique(found.0, |n| n.id, node_order);

    let data = OsmData {
        nodes,
        ways: kept_ways,
        relations,
    };
    let stats = SelectStats {
        nodes: data.nodes.len(),
        ways: data.ways.len(),
        relations: data.relations.len(),
        passes,
    };
    tracing::info!(?stats, "selection done");
    Ok(Selection { data, stats })
}
