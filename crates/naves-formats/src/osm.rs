// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The OSM element model: nodes, ways and relations with their tags, keyed by id.

use std::collections::BTreeMap;

/// A node: a point with tags. Coordinates are in degrees (WGS 84).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// The OSM node id.
    pub id: i64,
    /// Latitude in degrees.
    pub lat: f64,
    /// Longitude in degrees.
    pub lon: f64,
    /// The tags, sorted by key.
    pub tags: BTreeMap<String, String>,
}

/// A way: an ordered list of node ids with tags.
#[derive(Debug, Clone, PartialEq)]
pub struct Way {
    /// The OSM way id.
    pub id: i64,
    /// The ids of the nodes, in order.
    pub nodes: Vec<i64>,
    /// The tags, sorted by key.
    pub tags: BTreeMap<String, String>,
}

/// What a relation member refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberType {
    /// A node.
    Node,
    /// A way.
    Way,
    /// Another relation.
    Relation,
}

/// A member of a relation.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// What the member is.
    pub kind: MemberType,
    /// The id of the member, in the id space of its `kind`.
    pub id: i64,
    /// The role (`outer`, `inner`, ... or empty).
    pub role: String,
}

/// A relation: an ordered list of members with tags.
#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    /// The OSM relation id.
    pub id: i64,
    /// The members, in order.
    pub members: Vec<Member>,
    /// The tags, sorted by key.
    pub tags: BTreeMap<String, String>,
}

/// A set of OSM elements, each kind keyed by id (so iteration is in id order).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OsmData {
    /// The nodes by id.
    pub nodes: BTreeMap<i64, Node>,
    /// The ways by id.
    pub ways: BTreeMap<i64, Way>,
    /// The relations by id.
    pub relations: BTreeMap<i64, Relation>,
}

impl OsmData {
    /// Adds the elements of `other` whose ids are not present yet; present elements stay as they are.
    /// Returns how many nodes, ways and relations were added.
    pub fn merge_missing(&mut self, other: OsmData) -> (usize, usize, usize) {
        fn add<T>(into: &mut BTreeMap<i64, T>, from: BTreeMap<i64, T>) -> usize {
            let before = into.len();
            for (id, element) in from {
                into.entry(id).or_insert(element);
            }
            into.len() - before
        }
        (
            add(&mut self.nodes, other.nodes),
            add(&mut self.ways, other.ways),
            add(&mut self.relations, other.relations),
        )
    }
}
