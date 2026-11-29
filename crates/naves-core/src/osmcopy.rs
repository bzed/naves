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
//! What is an area for rule 4: a closed way or a `type=multipolygon` relation that [`crate::osm::land_from`] looks at
//! (ground class or lot), or one that carries one of the keys in [`AREA_KEYS`]. Closed ways with a `building` tag are
//! not candidates (see [`AREA_KEYS`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use naves_formats::osm::{Member, MemberType, Node, OsmData, Relation, Way};
use osmpbf::{Element, ElementReader};
use sha2::{Digest, Sha256};

use crate::heightmap::MapGeo;
use crate::landcover::GeoWindow;
use crate::osm::{OsmError, guarded, is_land_area};
use crate::osmdata::{relation_members, tag_map};
use crate::project::Project;
use crate::projection::ProjectionError;

/// Tag keys that make a closed way or a multipolygon relation an area for rule 4, beside what `land_from` knows.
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

/// The result of one pass over one file, merged in any order.
trait Part: Default + Send {
    fn merge(&mut self, other: Self);
}

/// One pass over all `paths`: `map` turns an element into a part.
fn pass<P: Part>(
    paths: &[PathBuf],
    passes: &mut usize,
    progress: &dyn Fn(&str),
    name: &str,
    map: impl Fn(Element<'_>) -> P + Sync + Send,
) -> Result<P, OsmError> {
    *passes += 1;
    progress(&format!(
        "Reading the OSM extracts, pass {}: {name}",
        *passes
    ));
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

/// Way ids with their node lists in one flat vector: what rule 4 needs of an area way before it is known to be kept
/// (its tags are read again for the few that are).
#[derive(Default)]
struct Flat {
    /// `(id, start, end)`: the nodes of the way are `nodes[start..end]`.
    entries: Vec<(i64, usize, usize)>,
    nodes: Vec<i64>,
}

impl Flat {
    /// Adds a way if it is closed (at least four nodes, the first is the last).
    fn push_closed(&mut self, id: i64, refs: impl Iterator<Item = i64>) {
        let start = self.nodes.len();
        self.nodes.extend(refs);
        let closed = self
            .nodes
            .get(start..)
            .is_some_and(|n| n.len() >= 4 && n.first() == n.last());
        if closed {
            self.entries.push((id, start, self.nodes.len()));
        } else {
            self.nodes.truncate(start);
        }
    }

    /// Adds a way, closed or not.
    fn push_any(&mut self, id: i64, refs: impl Iterator<Item = i64>) {
        let start = self.nodes.len();
        self.nodes.extend(refs);
        self.entries.push((id, start, self.nodes.len()));
    }

    fn append(&mut self, mut other: Self) {
        if self.nodes.len() < other.nodes.len() {
            std::mem::swap(self, &mut other);
        }
        let offset = self.nodes.len();
        self.nodes.append(&mut other.nodes);
        // an entry whose offsets overflow `usize` cannot exist (the vector would not fit in memory); skipped, not panicked on
        self.entries.extend(
            other.entries.into_iter().filter_map(|(id, s, e)| {
                Some((id, s.checked_add(offset)?, e.checked_add(offset)?))
            }),
        );
    }

    /// One way per id, the one with the least node list: the same whatever the order of the files. Sorted by id.
    fn finish(mut self) -> Self {
        let nodes = &self.nodes;
        let slice = |s: usize, e: usize| nodes.get(s..e).unwrap_or_default();
        self.entries.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| slice(a.1, a.2).cmp(slice(b.1, b.2)))
        });
        self.entries.dedup_by_key(|e| e.0);
        self.entries.shrink_to_fit();
        self
    }

    /// Like [`Self::finish`], but every distinct list of an id stays (sorted by id, then list).
    fn finish_versions(mut self) -> Self {
        let nodes = &self.nodes;
        let slice = |s: usize, e: usize| nodes.get(s..e).unwrap_or_default();
        self.entries.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| slice(a.1, a.2).cmp(slice(b.1, b.2)))
        });
        self.entries
            .dedup_by(|b, a| a.0 == b.0 && slice(a.1, a.2) == slice(b.1, b.2));
        self.entries.shrink_to_fit();
        self
    }

    /// The ids that have more than one entry.
    fn repeated_ids(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self
            .entries
            .windows(2)
            .filter(|w| w.first().map(|e| e.0) == w.get(1).map(|e| e.0))
            .filter_map(|w| w.first().map(|e| e.0))
            .collect();
        ids.dedup();
        ids
    }

    fn index(&self, id: i64) -> Option<usize> {
        self.entries.binary_search_by_key(&id, |e| e.0).ok()
    }

    fn contains(&self, id: i64) -> bool {
        self.index(id).is_some()
    }
}

/// Whether the node references of a way make it closed (at least four, the first is the last).
fn refs_closed(w: &osmpbf::Way<'_>) -> bool {
    let (mut n, mut first, mut last) = (0_usize, None, None);
    for r in w.refs() {
        n = n.saturating_add(1);
        first.get_or_insert(r);
        last = Some(r);
    }
    n >= 4 && first == last
}

/// Whether a way is an area for rule 4 (before the closed test).
fn is_area_way(w: &osmpbf::Way<'_>) -> bool {
    is_land_area(w.tags()) || has_key(w.tags(), &AREA_KEYS) && !has_key(w.tags(), &["building"])
}

/// Pass 1: nodes in the window, area ways, candidate area relations.
#[derive(Default)]
struct Start {
    window_nodes: BTreeSet<i64>,
    area_ways: Flat,
    /// Candidate area relations: id and the ids of their way members.
    area_relations: Flat,
    failure: Failure,
}

impl Part for Start {
    fn merge(&mut self, mut other: Self) {
        self.window_nodes.append(&mut other.window_nodes);
        self.area_ways.append(std::mem::take(&mut other.area_ways));
        self.area_relations
            .append(std::mem::take(&mut other.area_relations));
        self.failure.merge(other.failure);
    }
}

/// Pass 2: ways that use a window node, and the member ways of the candidate area relations.
#[derive(Default)]
struct Ways {
    kept: Vec<Way>,
    /// Ways in `skip` that use a window node: not output, but they make their relations count as kept.
    known: BTreeSet<i64>,
    members: Flat,
}

impl Part for Ways {
    fn merge(&mut self, mut other: Self) {
        self.kept.append(&mut other.kept);
        self.known.append(&mut other.known);
        self.members.append(std::mem::take(&mut other.members));
    }
}

/// Pass 3: relations with a kept member, and the positions of the nodes of candidate areas.
#[derive(Default)]
struct Relations {
    kept: Vec<Relation>,
    positions: Vec<(i64, f64, f64)>,
    failure: Failure,
}

impl Part for Relations {
    fn merge(&mut self, mut other: Self) {
        self.kept.append(&mut other.kept);
        self.positions.append(&mut other.positions);
        self.failure.merge(other.failure);
    }
}

/// The ways and relations of the last pass: whether each is an area, and the element.
#[derive(Default)]
struct Late {
    ways: Vec<(bool, Way)>,
    relations: Vec<Relation>,
    failure: Failure,
}

impl Part for Late {
    fn merge(&mut self, mut other: Self) {
        self.ways.append(&mut other.ways);
        self.relations.append(&mut other.relations);
        self.failure.merge(other.failure);
    }
}

/// Positions of nodes of one chunk of candidate area nodes.
#[derive(Default)]
struct Positions(Vec<(i64, f64, f64)>);

impl Part for Positions {
    fn merge(&mut self, mut other: Self) {
        self.0.append(&mut other.0);
    }
}

/// Whether a relation is an area for rule 4.
fn is_area_relation(r: &osmpbf::Relation<'_>) -> bool {
    is_multipolygon(r.tags()) && (is_land_area(r.tags()) || has_key(r.tags(), &AREA_KEYS))
}

/// A bounding box that grows by points; an empty one touches nothing.
#[derive(Clone, Copy)]
struct BBox {
    south: f64,
    north: f64,
    west: f64,
    east: f64,
}

impl BBox {
    const EMPTY: Self = Self {
        south: f64::INFINITY,
        north: f64::NEG_INFINITY,
        west: f64::INFINITY,
        east: f64::NEG_INFINITY,
    };

    fn add(&mut self, lat: f64, lon: f64) {
        self.south = self.south.min(lat);
        self.north = self.north.max(lat);
        self.west = self.west.min(lon);
        self.east = self.east.max(lon);
    }

    fn union(&mut self, other: Self) {
        self.south = self.south.min(other.south);
        self.north = self.north.max(other.north);
        self.west = self.west.min(other.west);
        self.east = self.east.max(other.east);
    }

    fn touches(self, window: GeoWindow) -> bool {
        self.south <= window.north
            && self.north >= window.south
            && self.west <= window.east
            && self.east >= window.west
    }
}

/// Most node references of the candidate areas whose positions one pass holds.
const CHUNK_NODES: usize = 16_000_000;

/// Grows `boxes` (parallel to `flat.entries`) by the nodes of `flat` that lie in `chunk` (sorted by id).
fn grow_boxes(
    flat: &Flat,
    boxes: &mut [BBox],
    skip_entry: impl Fn(i64) -> bool,
    chunk: &[(i64, f64, f64)],
) {
    for (&(id, s, e), bbox) in flat.entries.iter().zip(boxes.iter_mut()) {
        if skip_entry(id) {
            continue;
        }
        for n in flat.nodes.get(s..e).unwrap_or_default() {
            if let Ok(i) = chunk.binary_search_by_key(n, |p| p.0)
                && let Some(p) = chunk.get(i)
            {
                bbox.add(p.1, p.2);
            }
        }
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

/// Selects, from the `.osm.pbf` files `paths`, every element that rules 1 to 5 of the design keep for `window`,
/// except the ids that are in `skip` (an extend never replaces an element and does not add what the copy has).
///
/// The files are streamed in several passes: window nodes, area ways and area relations; ways that use window
/// nodes; relations with a kept member and the positions of area nodes; more passes for the area nodes when they are
/// many; the tags of the areas that rule 4 keeps and the member ways that are not known yet (skipped when there are
/// none); the nodes of every kept way. Memory holds id sets and the kept elements, the ids and node lists (no tags) of
/// closed area ways and of the member ways of area relations, and the positions of one chunk of their nodes at a time
/// (see [`select_in_chunks`]).
///
/// `progress` gets one line at the start of every pass over the files (see [`SelectStats::passes`]).
///
/// # Errors
///
/// [`OsmError::File`], naming the first file that cannot be read or is damaged.
pub fn select(
    paths: &[PathBuf],
    window: GeoWindow,
    skip: &OsmData,
    progress: &dyn Fn(&str),
) -> Result<Selection, OsmError> {
    select_in_chunks(paths, window, skip, CHUNK_NODES, progress)
}

/// [`select`] with its own size for the chunks of area-node references whose positions are held at once (the
/// result never depends on it; smaller chunks take more passes over the files). At least 1.
///
/// # Errors
///
/// As [`select`].
#[doc(hidden)]
#[expect(clippy::too_many_lines, reason = "the passes read best in sequence")]
pub fn select_in_chunks(
    paths: &[PathBuf],
    window: GeoWindow,
    skip: &OsmData,
    chunk_nodes: usize,
    progress: &dyn Fn(&str),
) -> Result<Selection, OsmError> {
    let mut passes = 0;

    // 1: window nodes, closed area ways (ids and node lists only), area relations (ids and way members only)
    let start: Start = pass(
        paths,
        &mut passes,
        progress,
        "window nodes and areas",
        |element| {
            let mut part = Start::default();
            match &element {
                Element::Way(w) => {
                    if !skip.ways.contains_key(&w.id()) && is_area_way(w) {
                        part.area_ways.push_closed(w.id(), w.refs());
                    }
                }
                Element::Relation(r) => {
                    if !skip.relations.contains_key(&r.id()) && is_area_relation(r) {
                        match relation_members(r) {
                            Ok(members) => part.area_relations.push_any(
                                r.id(),
                                members
                                    .iter()
                                    .filter(|m| m.kind == MemberType::Way)
                                    .map(|m| m.id),
                            ),
                            Err(e) => {
                                part.failure.0.get_or_insert(e);
                            }
                        }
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
        },
    )?;
    start.failure.check()?;
    let window_nodes = start.window_nodes;
    let area_ways = start.area_ways.finish();
    let mut area_relations = start.area_relations.finish_versions();
    // A relation that several files carry in different versions is decided on the version that is output: the least
    // by `relation_order` among the area versions (rare, so a pass of its own for those ids only).
    let repeated = area_relations.repeated_ids();
    if !repeated.is_empty() {
        let found: Late = pass(
            paths,
            &mut passes,
            progress,
            "versions of area relations",
            |element| {
                let mut part = Late::default();
                if let Element::Relation(r) = &element
                    && repeated.binary_search(&r.id()).is_ok()
                    && !skip.relations.contains_key(&r.id())
                    && is_area_relation(r)
                {
                    part.relations.push(Relation {
                        id: r.id(),
                        members: members_of(r, &mut part.failure),
                        tags: tag_map(r.tags()),
                    });
                }
                part
            },
        )?;
        found.failure.check()?;
        let mut resolved = Flat::default();
        for &(id, s, e) in &area_relations.entries {
            if repeated.binary_search(&id).is_err() {
                resolved.push_any(
                    id,
                    area_relations
                        .nodes
                        .get(s..e)
                        .unwrap_or_default()
                        .iter()
                        .copied(),
                );
            }
        }
        for (id, relation) in unique(found.relations, |r| r.id, relation_order) {
            resolved.push_any(
                id,
                relation
                    .members
                    .iter()
                    .filter(|m| m.kind == MemberType::Way)
                    .map(|m| m.id),
            );
        }
        area_relations = resolved.finish();
    }
    let mut candidate_members: Vec<i64> = area_relations.nodes.clone();
    candidate_members.sort_unstable();
    candidate_members.dedup();

    // 2: ways using window nodes; member ways of area relations (ids and node lists only)
    let found: Ways = pass(paths, &mut passes, progress, "ways", |element| {
        let mut part = Ways::default();
        if let Element::Way(w) = &element {
            if w.refs().any(|n| window_nodes.contains(&n)) {
                if skip.ways.contains_key(&w.id()) {
                    part.known.insert(w.id());
                } else {
                    part.kept.push(way_of(w));
                }
            }
            if candidate_members.binary_search(&w.id()).is_ok() {
                part.members.push_any(w.id(), w.refs());
            }
        }
        part
    })?;
    drop(candidate_members);
    let known_ways = found.known;
    let mut kept_ways = unique(found.kept, |w| w.id, way_order);
    let member_ways = found.members.finish();

    // The nodes of candidate areas (ways not kept yet, member ways of area relations) are positioned in chunks of
    // node ids, so that only the bounding boxes of the ways, not the positions, are kept.
    let mut area_boxes = vec![BBox::EMPTY; area_ways.entries.len()];
    let mut member_boxes = vec![BBox::EMPTY; member_ways.entries.len()];
    let area_skip = |id: i64| kept_ways.contains_key(&id);
    let step = (chunk_nodes / 256).clamp(1, 64);
    let bounds: Vec<i64> = {
        let mut sample: Vec<i64> = area_ways
            .entries
            .iter()
            .filter(|e| !area_skip(e.0))
            .flat_map(|&(_, s, e)| {
                area_ways
                    .nodes
                    .get(s..e)
                    .unwrap_or_default()
                    .iter()
                    .copied()
            })
            .chain(member_ways.nodes.iter().copied())
            .step_by(step)
            .collect();
        sample.sort_unstable();
        let total = sample.len().saturating_mul(step);
        let chunks = total.div_ceil(chunk_nodes.max(1)).max(1);
        (1..chunks)
            .filter_map(|i| sample.get(i.saturating_mul(sample.len()) / chunks).copied())
            .collect()
    };
    let chunk_ids =
        |c: usize| -> Vec<i64> {
            let lo = c.checked_sub(1).and_then(|i| bounds.get(i)).copied();
            let hi = bounds.get(c).copied();
            let mut ids: Vec<i64> = Vec::new();
            let mut take =
                |flat: &Flat, skip_id: &dyn Fn(i64) -> bool| {
                    for &(id, s, e) in &flat.entries {
                        if !skip_id(id) {
                            ids.extend(flat.nodes.get(s..e).unwrap_or_default().iter().filter(
                                |&&n| lo.is_none_or(|l| n >= l) && hi.is_none_or(|h| n < h),
                            ));
                        }
                    }
                };
            take(&area_ways, &area_skip);
            take(&member_ways, &|_| false);
            ids.sort_unstable();
            ids.dedup();
            ids
        };
    let sorted_positions = |mut all: Vec<(i64, f64, f64)>| {
        all.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.2.total_cmp(&b.2))
        });
        all.dedup_by_key(|p| p.0);
        all
    };

    // 3: relations with a kept member; positions of the first chunk of candidate area nodes
    let first_ids = chunk_ids(0);
    let found: Relations = pass(
        paths,
        &mut passes,
        progress,
        "relations and area nodes",
        |element| {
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
                        && first_ids.binary_search(&id).is_ok()
                    {
                        part.positions.push((id, lat, lon));
                    }
                }
            }
            part
        },
    )?;
    found.failure.check()?;
    drop(first_ids);
    let mut relations = unique(found.kept, |r| r.id, relation_order);
    let mut chunk = sorted_positions(found.positions);
    let mut c = 0;
    loop {
        grow_boxes(&area_ways, &mut area_boxes, area_skip, &chunk);
        grow_boxes(&member_ways, &mut member_boxes, |_| false, &chunk);
        c += 1;
        if c > bounds.len() {
            break;
        }
        drop(chunk);
        let ids = chunk_ids(c);
        let found: Positions = pass(paths, &mut passes, progress, "area nodes", |element| {
            let mut part = Positions::default();
            if let Some((id, lat, lon)) = node_of(&element)
                && ids.binary_search(&id).is_ok()
            {
                part.0.push((id, lat, lon));
            }
            part
        })?;
        chunk = sorted_positions(found.0);
    }
    drop(chunk);

    // rule 4: areas whose bounding box overlaps the window
    // (ways and relations kept after pass 2: their tags are read in the pass after this)
    let mut late: BTreeSet<i64> = BTreeSet::new();
    for (&(id, ..), bbox) in area_ways.entries.iter().zip(&area_boxes) {
        if !kept_ways.contains_key(&id) && bbox.touches(window) {
            late.insert(id);
        }
    }
    let mut late_relations: BTreeSet<i64> = BTreeSet::new();
    for &(id, s, e) in &area_relations.entries {
        let mut bbox = BBox::EMPTY;
        for way in area_relations.nodes.get(s..e).unwrap_or_default() {
            if let Some(i) = member_ways.index(*way)
                && let Some(b) = member_boxes.get(i)
            {
                bbox.union(*b);
            }
        }
        if bbox.touches(window) && !relations.contains_key(&id) {
            late_relations.insert(id);
        }
    }
    drop((area_boxes, member_boxes));

    // rule 3: every member way of a kept area relation
    let mut member_ids: Vec<i64> = relations
        .values()
        .filter(|r| r.tags.get("type").is_some_and(|t| t == "multipolygon"))
        .flat_map(|r| r.members.iter())
        .filter(|m| m.kind == MemberType::Way)
        .map(|m| m.id)
        .collect();
    for &(id, s, e) in &area_relations.entries {
        if late_relations.contains(&id) {
            member_ids.extend_from_slice(area_relations.nodes.get(s..e).unwrap_or_default());
        }
    }
    let mut need: BTreeSet<i64> = BTreeSet::new();
    for id in member_ids {
        if skip.ways.contains_key(&id) || kept_ways.contains_key(&id) || late.contains(&id) {
            continue;
        }
        if area_ways.contains(id) || member_ways.contains(id) {
            late.insert(id);
        } else {
            need.insert(id);
        }
    }
    if !late.is_empty() || !need.is_empty() || !late_relations.is_empty() {
        let wanted: BTreeSet<i64> = late.union(&need).copied().collect();
        let found: Late = pass(
            paths,
            &mut passes,
            progress,
            "tags of kept areas",
            |element| {
                let mut part = Late::default();
                match &element {
                    Element::Way(w) if wanted.contains(&w.id()) => {
                        let area =
                            !skip.ways.contains_key(&w.id()) && is_area_way(w) && refs_closed(w);
                        part.ways.push((area, way_of(w)));
                    }
                    Element::Relation(r)
                        if late_relations.contains(&r.id())
                            && !skip.relations.contains_key(&r.id())
                            && is_area_relation(r) =>
                    {
                        part.relations.push(Relation {
                            id: r.id(),
                            members: members_of(r, &mut part.failure),
                            tags: tag_map(r.tags()),
                        });
                    }
                    _ => {}
                }
                part
            },
        )?;
        found.failure.check()?;
        for (id, relation) in unique(found.relations, |r| r.id, relation_order) {
            relations.entry(id).or_insert(relation);
        }
        // the version of an area way is the least of those that are areas, else the least of all
        let mut all = found.ways;
        all.sort_by(|a, b| way_order(&a.1, &b.1));
        for (area, way) in all {
            if area || !area_ways.contains(way.id) {
                kept_ways.entry(way.id).or_insert(way);
            }
        }
    }

    // 5: the nodes of every kept way, and the window nodes
    let mut wanted = window_nodes;
    for way in kept_ways.values() {
        wanted.extend(way.nodes.iter().copied());
    }
    let found: Nodes = pass(paths, &mut passes, progress, "nodes", |element| {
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

// ---- the project's copy: files, manifest, loading ----

/// The copy's data, relative to the project folder.
pub const COPY_PBF: &str = "osm/copy.osm.pbf";
/// The copy's manifest, relative to the project folder.
pub const COPY_MANIFEST: &str = "osm/copy.toml";
/// The margin around the map that an import keeps, in real-world metres (converted with `scale.horizontal`).
pub const IMPORT_MARGIN_REAL_M: f64 = 1000.0;
/// The manifest format this code writes and reads.
pub const MANIFEST_FORMAT: u32 = 1;
/// The margin around the map, in map metres, in which the readers (surfaces, ways, places) look for OSM data. A
/// copy must hold data this far out, so [`project_copy`] checks coverage of the map grown by it.
pub const READ_MARGIN_M: f64 = 100.0;
/// Most imports a manifest may list: [`uncovered`] cuts the target along the edges of all of them, which costs the
/// cube of this number, and a real project has a handful.
pub const MAX_IMPORTS: usize = 256;

/// What `osm/copy.toml` says: which imports the copy is made of.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Manifest {
    /// The format version, 1.
    pub format: u32,
    /// The SHA-256 of `osm/copy.osm.pbf` (lower-case hex): the manifest belongs to exactly that data.
    pub pbf_sha256: String,
    /// Every import, in order; their windows together are what the copy covers.
    #[serde(default)]
    pub import: Vec<ImportRecord>,
}

/// One import into the copy.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImportRecord {
    /// The area the import read, in degrees.
    pub window: GeoWindow,
    /// The extracts it read.
    pub sources: Vec<SourceRecord>,
    /// How many elements it added to the copy.
    pub added: Added,
    /// Whether it replaced the copy (`--refresh`).
    pub refresh: bool,
}

/// An extract an import read.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord {
    /// The path as written in `naves.toml` (relative to the project folder).
    pub path: PathBuf,
    /// The extract's replication timestamp (RFC 3339, UTC) from its header, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replication_timestamp: Option<String>,
    /// The file's modification time (RFC 3339, UTC), recorded when the header has no timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    /// The SHA-256 of the file, in lower-case hex.
    pub sha256: String,
}

/// How many elements an import added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Added {
    /// Nodes.
    pub nodes: usize,
    /// Ways.
    pub ways: usize,
    /// Relations.
    pub relations: usize,
}

/// Why the project's copy could not be used.
#[derive(Debug, thiserror::Error)]
pub enum CopyError {
    /// The two files do not belong together or the manifest cannot be understood.
    #[error("{}: {reason}", path.display())]
    Damaged {
        /// The file concerned.
        path: PathBuf,
        /// What is wrong.
        reason: String,
    },
    /// The data file cannot be read.
    #[error(transparent)]
    Osm(#[from] OsmError),
    /// The map's area cannot be projected.
    #[error(transparent)]
    Projection(#[from] ProjectionError),
    /// `[sources] osm` lists extracts but the project has no copy yet.
    #[error(
        "the project has no copy of the OpenStreetMap data yet; run `naves osm import` once (builds read only the project's own copy, not the extracts)"
    )]
    Missing,
    /// The copy does not cover the map's area.
    #[error(
        "the map's area left the imported OpenStreetMap area (not covered: latitude {:.5} to {:.5}, longitude {:.5} to {:.5}); run `naves osm import` to add it",
        missing.south, missing.north, missing.west, missing.east
    )]
    NotCovering {
        /// The bounding box of the part of the map that no import covers, in degrees.
        missing: GeoWindow,
    },
    /// A file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file concerned.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
}

/// Parses the text of `copy.toml`.
///
/// # Errors
///
/// [`CopyError::Damaged`] (naming `path`) for text that is not a manifest of format 1 or that lists more than
/// [`MAX_IMPORTS`] imports.
pub fn parse_manifest(text: &str, path: &Path) -> Result<Manifest, CopyError> {
    let damaged = |reason: String| CopyError::Damaged {
        path: path.to_path_buf(),
        reason,
    };
    let manifest: Manifest = toml::from_str(text).map_err(|e| damaged(e.to_string()))?;
    if manifest.format != MANIFEST_FORMAT {
        return Err(damaged(format!(
            "format {} is not understood (this version reads format {MANIFEST_FORMAT})",
            manifest.format
        )));
    }
    if manifest.import.len() > MAX_IMPORTS {
        return Err(damaged(format!(
            "it lists {} imports; more than {MAX_IMPORTS} are not understood (run `naves osm import --refresh` to make a new copy)",
            manifest.import.len()
        )));
    }
    Ok(manifest)
}

fn hex_of(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in digest {
        // writing to a String cannot fail
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The SHA-256 of `bytes` in lower-case hex.
#[must_use]
pub fn sha256_hex_of(bytes: &[u8]) -> String {
    hex_of(&Sha256::digest(bytes))
}

/// The SHA-256 of a file in lower-case hex, read in blocks (an extract can be a gigabyte).
///
/// # Errors
///
/// The error of opening or reading the file.
pub fn sha256_hex_of_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(buffer.get(..n).unwrap_or_default());
    }
    Ok(hex_of(&hasher.finalize()))
}

/// The text of `copy.toml` for `manifest`.
///
/// # Errors
///
/// [`CopyError::Damaged`] if a number in the manifest cannot be written as TOML (a non-finite window edge).
pub fn render_manifest(manifest: &Manifest) -> Result<String, CopyError> {
    toml::to_string(manifest).map_err(|e| CopyError::Damaged {
        path: PathBuf::from(COPY_MANIFEST),
        reason: e.to_string(),
    })
}

/// Loads the project's copy: `None` when neither file exists.
///
/// # Errors
///
/// [`CopyError::Damaged`] when only one of the two files exists or the manifest is not valid,
/// [`CopyError::Osm`] for a damaged PBF, [`CopyError::Io`] when a file cannot be read.
pub fn load_copy(project_dir: &Path) -> Result<Option<(Arc<OsmData>, Manifest)>, CopyError> {
    let pbf = project_dir.join(COPY_PBF);
    let manifest_path = project_dir.join(COPY_MANIFEST);
    let (has_pbf, has_manifest) = (pbf.is_file(), manifest_path.is_file());
    match (has_pbf, has_manifest) {
        (false, false) => Ok(None),
        (true, false) => Err(CopyError::Damaged {
            path: pbf,
            reason: format!("there is no {COPY_MANIFEST}; run `naves osm import --refresh`"),
        }),
        (false, true) => Err(CopyError::Damaged {
            path: manifest_path,
            reason: format!("there is no {COPY_PBF}; run `naves osm import --refresh`"),
        }),
        (true, true) => {
            let text = std::fs::read_to_string(&manifest_path).map_err(|source| CopyError::Io {
                path: manifest_path.clone(),
                source,
            })?;
            let manifest = parse_manifest(&text, &manifest_path)?;
            let bytes = std::fs::read(&pbf).map_err(|source| CopyError::Io {
                path: pbf.clone(),
                source,
            })?;
            if sha256_hex_of(&bytes) != manifest.pbf_sha256 {
                return Err(CopyError::Damaged {
                    path: pbf,
                    reason: format!(
                        "it is not the data {COPY_MANIFEST} describes (an interrupted import or a changed file); run `naves osm import --refresh`"
                    ),
                });
            }
            let (data, _header) =
                crate::osmdata::read_copy_from_bytes(&bytes).map_err(|e| OsmError::File {
                    path: pbf.clone(),
                    source: Box::new(e),
                })?;
            Ok(Some((Arc::new(data), manifest)))
        }
    }
}

/// How long a reader waits before it looks again at a copy that reads as damaged: an import that is just writing
/// the two files (data first, manifest last) is finished within this.
pub const SETTLE_WAIT: std::time::Duration = std::time::Duration::from_millis(400);

/// Runs `load`; when it fails with [`CopyError::Damaged`], waits `wait` once and runs it again. Whatever the second
/// run says is the answer.
///
/// # Errors
///
/// What the second run of `load` says, or the first error that is not [`CopyError::Damaged`].
pub fn retry_damaged<T>(
    wait: std::time::Duration,
    mut load: impl FnMut() -> Result<T, CopyError>,
) -> Result<T, CopyError> {
    match load() {
        Err(CopyError::Damaged { .. }) => {
            std::thread::sleep(wait);
            load()
        }
        other => other,
    }
}

/// [`load_copy`] for readers: a copy that reads as damaged is read once more after [`SETTLE_WAIT`], because an
/// import that runs at the same moment (the editor's, or the command line's) replaces the two files one after the
/// other.
///
/// # Errors
///
/// As [`load_copy`].
pub fn load_copy_settled(
    project_dir: &Path,
) -> Result<Option<(Arc<OsmData>, Manifest)>, CopyError> {
    retry_damaged(SETTLE_WAIT, || load_copy(project_dir))
}

/// Whether the union of the manifest's import windows contains `window`.
///
/// The windows are axis-aligned boxes; the test is exact: the target is cut along the edges of all boxes and
/// every piece must lie in one of them.
#[must_use]
pub fn covers(manifest: &Manifest, window: GeoWindow) -> bool {
    uncovered(manifest, window).is_none()
}

/// The bounding box of the pieces of `window` that no import window of the manifest contains; `None` when the
/// imports cover it (see [`covers`]).
#[must_use]
pub fn uncovered(manifest: &Manifest, window: GeoWindow) -> Option<GeoWindow> {
    let boxes: Vec<GeoWindow> = manifest.import.iter().map(|i| i.window).collect();
    uncovered_by(&boxes, window)
}

/// [`uncovered`] for plain boxes: the bounding box of the pieces of `window` that none of `boxes` contains.
#[must_use]
pub fn uncovered_by(boxes: &[GeoWindow], window: GeoWindow) -> Option<GeoWindow> {
    let cuts = |lo: f64, hi: f64, edges: Vec<f64>| -> Vec<f64> {
        let mut v: Vec<f64> = edges.into_iter().filter(|e| lo < *e && *e < hi).collect();
        v.push(lo);
        v.push(hi);
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    let lats = cuts(
        window.south,
        window.north,
        boxes.iter().flat_map(|b| [b.south, b.north]).collect(),
    );
    let lons = cuts(
        window.west,
        window.east,
        boxes.iter().flat_map(|b| [b.west, b.east]).collect(),
    );
    // a degenerate target (a single line or point) has one "piece": its own position
    let pieces = |v: &[f64]| -> Vec<(f64, f64)> {
        match v {
            [only] => vec![(*only, *only)],
            _ => v
                .windows(2)
                .filter_map(|w| match w {
                    [a, b] => Some((*a, *b)),
                    _ => None,
                })
                .collect(),
        }
    };
    let mut missing: Option<GeoWindow> = None;
    for &(s, n) in &pieces(&lats) {
        for &(w, e) in &pieces(&lons) {
            let (lat, lon) = (f64::midpoint(s, n), f64::midpoint(w, e));
            if boxes.iter().any(|b| inside(*b, lat, lon)) {
                continue;
            }
            missing = Some(match missing {
                None => GeoWindow {
                    south: s,
                    north: n,
                    west: w,
                    east: e,
                },
                Some(m) => GeoWindow {
                    south: m.south.min(s),
                    north: m.north.max(n),
                    west: m.west.min(w),
                    east: m.east.max(e),
                },
            });
        }
    }
    missing
}

/// The window an import of `project` reads: the map's area plus a margin on every side.
///
/// The margin is [`IMPORT_MARGIN_REAL_M`] real metres converted with `scale.horizontal` to map metres, but at
/// least 200 map metres: the readers look 100 map metres around the map, which at a small scale would be more than
/// the real kilometre.
///
/// # Errors
///
/// [`ProjectionError`] when the map's corners cannot be projected.
pub fn import_window_of(project: &Project) -> Result<GeoWindow, ProjectionError> {
    let margin = (IMPORT_MARGIN_REAL_M * project.scale.horizontal).max(MIN_IMPORT_MARGIN_MAP_M);
    MapGeo::new(project)?.window(margin)
}

/// The least margin of an import window, in map metres.
const MIN_IMPORT_MARGIN_MAP_M: f64 = 200.0;

/// The OSM data a build of `project` reads, with the manifest of the copy it comes from.
///
/// `None` when `[sources] osm` lists no extract. Otherwise the copy of `project_dir` ([`load_copy`]), which must
/// cover the area the readers look at: the map and [`READ_MARGIN_M`] around it.
///
/// # Errors
///
/// [`CopyError::Missing`] when extracts are listed but there is no copy, [`CopyError::NotCovering`] when the map and
/// its read margin are not inside the imported windows, and the errors of [`load_copy`].
pub fn project_copy(
    project_dir: &Path,
    project: &Project,
) -> Result<Option<(Arc<OsmData>, Manifest)>, CopyError> {
    if project.sources.osm.is_empty() {
        return Ok(None);
    }
    let (data, manifest) = load_copy_settled(project_dir)?.ok_or(CopyError::Missing)?;
    // the readers look [`READ_MARGIN_M`] around the map: data has to be there, or an edge strip would stay empty
    let area = MapGeo::new(project)?.window(READ_MARGIN_M)?;
    if let Some(missing) = uncovered(&manifest, area) {
        return Err(CopyError::NotCovering { missing });
    }
    Ok(Some((data, manifest)))
}

/// The OSM data a build of `project` reads: the project's copy ([`project_copy`] without the manifest).
///
/// # Errors
///
/// As [`project_copy`].
pub fn project_data(
    project_dir: &Path,
    project: &Project,
) -> Result<Option<Arc<OsmData>>, CopyError> {
    Ok(project_copy(project_dir, project)?.map(|(data, _)| data))
}
