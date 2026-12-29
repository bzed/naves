// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Blocks too narrow for houses (design 6.6, rule 5): where two streets of a village or a town leave less free ground
//! between them than a house needs, the less important one of them goes. Rule 6.1 is the same rule with a wider block,
//! [`STREET_APART_M`], for a map at a scale under 1:1, where a place has a quarter of its ground but half of its street
//! length: [`apart_streets`].
//!
//! A block is an inner face of the graph of the **drivable** stretches — a railway and a road no vehicle drives on do
//! not divide one — that holds the centre of a village or town building. Its width is twice the free ground inside it
//! ([`crate::netclean::face::free_radius`], which takes the half widths off), in map metres and with the widths the
//! roads are built with. A face without such a building is a block too, joined by another but never acting on its own;
//! rule 6.1 lets every block act, as a town block may hold no building at all.
//! Two blocks that lose the street between them are one block — all the faces of both — and only that one is measured
//! anew: the faces of the graph are walked once, and a street that went is never picked again.
//!
//! What is removed is listed in [`RoadChanges::stretches`] with [`RoadRule::NarrowBlock`] or [`RoadRule::StreetApart`],
//! and the sets of street paths that hang on a removed street alone with [`RoadRule::Driveway`] in
//! [`RoadChanges::driveways`] — the report tells both. A path that no rule may cut keeps the street it touches, with the
//! paths that hang on it.

use std::collections::{BTreeMap, BTreeSet};

use rstar::{AABB, RTree};

use super::served::{Lines, Served, StreetClass, fixed_path};
use super::{Extent, RoadChanges, RoadRule, level_crossings};
use crate::buildings::group::GroupKind;
use crate::buildings::read::boxed;
use crate::buildings::sides::SideId;
use crate::catalog::{Family, LineKind};
use crate::features::{Feature, FeatureKind};
use crate::flat::{Point, Rect};
use crate::lot::LotArea;
use crate::netclean::face::{self, HalfWidthSegment, inside};
use crate::roadnet::{EPS_M, RoadGraph, Stretch, polyline_length};

/// A block with less free ground between its streets than this is too narrow for houses, in map metres: a house of 8 m
/// needs a metre or two to one street and two to four to the other.
pub const NARROW_M: f64 = 16.0;

/// A street path begins at the road it belongs to in a node of the way, so their points are the same; this is the
/// slack for a line that the graph has moved since (map metres).
pub(crate) const TOUCH_M: f64 = 0.5;

/// What the rule found and what it did, for the report of a build.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NarrowBlocks {
    /// The inner blocks that hold the centre of a village or town building.
    pub blocks: usize,
    /// How many of them were narrower than [`NARROW_M`] when they were first measured.
    pub narrow: usize,
    /// The streets that go, by class: how many of them and how many map metres.
    pub taken: BTreeMap<StreetClass, (usize, f64)>,
    /// The streets of the blocks that stay narrow, by the reason they may not go, each counted once per street and
    /// block.
    pub kept: BTreeMap<&'static str, usize>,
}

/// One inner face of the graph of the drivable stretches, as the rule reads it.
struct Frame {
    /// Its boundary in walking order, without the closing repeat of the first point.
    polygon: Vec<Point>,
    /// The stretches around it: which one, which side of it faces this face, and half the width of the road there.
    edges: Vec<(usize, bool, f64)>,
}

/// A block: the faces that have grown into one, and whether a village or town building lies in any of them. A face
/// without one is a block too — a block that is joined to it takes its ground — but it never acts on its own.
struct Block {
    faces: Vec<usize>,
    holds: bool,
}

/// The width a stretch is built with: a small street is the 7 m family, also where `small_street` is only a flag on a
/// wider one.
fn built_width(s: &Stretch) -> f64 {
    if s.small_street {
        Family::Asf3.width_m()
    } else {
        s.family.width_m()
    }
}

/// The segments of a stretch, each with `half` the width of its road.
fn segments_of(
    graph: &RoadGraph,
    index: usize,
    half: f64,
) -> impl Iterator<Item = HalfWidthSegment> + '_ {
    let points = graph
        .stretches
        .get(index)
        .map(|s| s.points.as_slice())
        .unwrap_or_default();
    points
        .windows(2)
        .filter_map(move |pair| Some((*pair.first()?, *pair.get(1)?, half)))
}

/// A place, as the search for the lines near it wants it.
pub(crate) fn at_point(p: Point) -> Rect {
    Rect {
        centre: p,
        along: (1.0, 0.0),
        half: (0.0, 0.0),
    }
}

/// Whether a stretch is a small street by its class, one of the five a rule may take.
pub(super) fn small_street(class: Option<StreetClass>) -> bool {
    matches!(
        class,
        Some(
            StreetClass::Service
                | StreetClass::LivingStreet
                | StreetClass::Residential
                | StreetClass::Unclassified
                | StreetClass::Tertiary
        )
    )
}

/// Why a stretch that no rule may change may not go; the names are those of the report.
fn reason_of(s: &Stretch) -> &'static str {
    if s.held {
        "user"
    } else if s.bridge || s.tunnel {
        "bridge"
    } else if s.roundabout {
        "roundabout"
    } else if matches!(s.family, Family::Asf1 | Family::Asf2) {
        "main_road"
    } else {
        "lot"
    }
}

/// Whether taking a stretch out of `node` would leave a bridge or a tunnel there with nothing under it, as
/// [`super::served::service_roads`] asks it.
fn leaves_a_bridge(
    at: &BTreeMap<i64, Vec<usize>>,
    graph: &RoadGraph,
    node: i64,
    but: usize,
    removed: &BTreeSet<usize>,
) -> bool {
    if node < 0 {
        return false;
    }
    let mut others = at
        .get(&node)
        .into_iter()
        .flatten()
        .copied()
        .filter(|&i| i != but && !removed.contains(&i));
    let only = others.next().filter(|_| others.next().is_none());
    only.and_then(|i| graph.stretches.get(i))
        .is_some_and(|s| s.bridge || s.tunnel)
}

/// The rule while it works: the faces, the blocks they have grown to, and the width of each block.
struct Narrow<'a> {
    graph: &'a RoadGraph,
    frames: Vec<Frame>,
    /// The face on each side of a stretch, for a stretch that bounds one.
    side_of: BTreeMap<(usize, bool), usize>,
    /// The class of each stretch ([`Served::class`]).
    class: Vec<Option<StreetClass>>,
    /// Why a stretch may not go, as far as that does not change while the rule works.
    refusal: Vec<Option<&'static str>>,
    parent: Vec<usize>,
    blocks: BTreeMap<usize, Block>,
    /// Twice the free ground of each block, once it is measured.
    widths: BTreeMap<usize, f64>,
}

impl Narrow<'_> {
    /// The block a face has grown to.
    fn find(&mut self, at: usize) -> usize {
        let mut here = at;
        loop {
            let up = self.parent.get(here).copied().unwrap_or(here);
            if up == here {
                return here;
            }
            let over = self.parent.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.parent.get_mut(here) {
                *slot = over;
            }
            here = over;
        }
    }

    fn faces_of(&self, root: usize) -> Vec<usize> {
        self.blocks
            .get(&root)
            .map(|block| block.faces.clone())
            .unwrap_or_default()
    }

    /// The stretches around a block, each with the side of it that faces the block and half the width of the road,
    /// ascending by the stretch. A stretch with the block on both sides is no boundary of it and is left out.
    fn around(&mut self, root: usize) -> Vec<(usize, bool, f64)> {
        let faces = self.faces_of(root);
        let mut around: BTreeMap<usize, (bool, f64)> = BTreeMap::new();
        for f in faces {
            let Some(frame) = self.frames.get(f) else {
                continue;
            };
            let edges = frame.edges.clone();
            for (stretch, left, half) in edges {
                let other = self.side_of.get(&(stretch, !left)).copied();
                if other.is_some_and(|g| self.find(g) == root) {
                    continue;
                }
                around.entry(stretch).or_insert((left, half));
            }
        }
        around
            .into_iter()
            .map(|(stretch, (left, half))| (stretch, left, half))
            .collect()
    }

    /// Twice the free ground inside a block, in map metres: [`NARROW_M`] is measured against this.
    fn width(&mut self, root: usize) -> f64 {
        if let Some(&width) = self.widths.get(&root) {
            return width;
        }
        let graph = self.graph;
        let segments: Vec<HalfWidthSegment> = self
            .around(root)
            .into_iter()
            .flat_map(|(stretch, _, half)| segments_of(graph, stretch, half))
            .collect();
        let faces = self.faces_of(root);
        let polygons: Vec<&[Point]> = faces
            .iter()
            .filter_map(|f| self.frames.get(*f))
            .map(|frame| frame.polygon.as_slice())
            .collect();
        let width = 2.0 * face::free_radius_of(&polygons, &segments);
        self.widths.insert(root, width);
        width
    }

    /// The lowest stretch id around a block, which tells two blocks of one width apart.
    fn lowest(&mut self, root: usize) -> String {
        let around = self.around(root);
        around
            .iter()
            .filter_map(|&(stretch, _, _)| self.graph.stretches.get(stretch))
            .map(|s| s.id.clone())
            .min()
            .unwrap_or_default()
    }

    /// Every stretch around a block with the reason it may not go, `None` for one that may.
    fn why_not(
        &mut self,
        root: usize,
        removed: &BTreeSet<usize>,
        at: &BTreeMap<i64, Vec<usize>>,
    ) -> Vec<(usize, Option<&'static str>)> {
        let graph = self.graph;
        let around = self.around(root);
        around
            .into_iter()
            .map(|(stretch, left, _)| {
                if let Some(reason) = self.refusal.get(stretch).copied().flatten() {
                    return (stretch, Some(reason));
                }
                if !self.side_of.contains_key(&(stretch, !left)) {
                    return (stretch, Some("outside"));
                }
                if !small_street(self.class.get(stretch).copied().flatten()) {
                    return (stretch, Some("class"));
                }
                let bridged = graph.stretches.get(stretch).is_some_and(|s| {
                    [s.start, s.end]
                        .into_iter()
                        .any(|node| leaves_a_bridge(at, graph, node, stretch, removed))
                });
                if bridged {
                    return (stretch, Some("bridge_head"));
                }
                (stretch, None)
            })
            .collect()
    }

    /// The street of a block that goes, and the block it joins: the least important of those that may go, in the
    /// order of the design — service, living street, residential, unclassified, tertiary, then the shorter, then the
    /// higher id.
    fn takeable(
        &mut self,
        root: usize,
        removed: &BTreeSet<usize>,
        at: &BTreeMap<i64, Vec<usize>>,
    ) -> Option<(usize, usize)> {
        let why = self.why_not(root, removed, at);
        let open: BTreeSet<usize> = why
            .iter()
            .filter(|(_, reason)| reason.is_none())
            .map(|&(stretch, _)| stretch)
            .collect();
        let around = self.around(root);
        let mut best: Option<(StreetClass, f64, String, usize, usize)> = None;
        for (stretch, left, _) in around {
            if !open.contains(&stretch) || removed.contains(&stretch) {
                continue;
            }
            let Some(&face) = self.side_of.get(&(stretch, !left)) else {
                continue;
            };
            // the block on the other side: a street with this block on both sides is no boundary of it
            let other = self.find(face);
            if other == root {
                continue;
            }
            let Some(s) = self.graph.stretches.get(stretch) else {
                continue;
            };
            let Some(class) = self.class.get(stretch).copied().flatten() else {
                continue;
            };
            let length = polyline_length(&s.points);
            let better = best.as_ref().is_none_or(|(own, len, id, ..)| {
                class < *own
                    || (class == *own && length < len - EPS_M)
                    || (class == *own && (length - len).abs() <= EPS_M && s.id > *id)
            });
            if better {
                best = Some((class, length, s.id.clone(), stretch, other));
            }
        }
        best.map(|(_, _, _, stretch, other)| (stretch, other))
    }
}

/// The faces of the drivable roads, and the face on each side of every stretch that bounds one.
fn frames_of(graph: &RoadGraph) -> (Vec<Frame>, BTreeMap<(usize, bool), usize>) {
    let mut original: Vec<usize> = Vec::new();
    let mut only: Vec<Stretch> = Vec::new();
    for (index, s) in graph.stretches.iter().enumerate() {
        // a railway and a road no vehicle drives on do not divide a block
        if s.family.line_kind() == LineKind::Road && s.drivable {
            original.push(index);
            only.push(s.clone());
        }
    }
    let divided = RoadGraph {
        stretches: only,
        crossings: Vec::new(),
    };
    let mut frames: Vec<Frame> = Vec::new();
    let mut side_of: BTreeMap<(usize, bool), usize> = BTreeMap::new();
    for (f, walked) in face::faces(&divided).iter().enumerate() {
        let mut edges: Vec<(usize, bool, f64)> = Vec::new();
        for &(line, forward) in &walked.boundary {
            let Some(&index) = original.get(line) else {
                continue;
            };
            let Some(s) = graph.stretches.get(index) else {
                continue;
            };
            // the face is on the left of the walking direction
            side_of.insert((index, forward), f);
            edges.push((index, forward, built_width(s) / 2.0));
        }
        frames.push(Frame {
            polygon: walked.polygon(&divided),
            edges,
        });
    }
    (frames, side_of)
}

/// One block for each inner face, marked when the centre of a village or town building lies in it, chosen or not. With
/// `every`, every face is a block that acts on its own, as rule 6.1 lets it: a town block may hold no building at all.
fn blocks_holding(frames: &[Frame], served: &Served, every: bool) -> BTreeMap<usize, Block> {
    let mut kind_of: BTreeMap<usize, GroupKind> = BTreeMap::new();
    for group in served.groups {
        for &site in &group.members {
            kind_of.insert(site, group.kind);
        }
    }
    let boxes: Vec<_> = frames
        .iter()
        .enumerate()
        .map(|(f, frame)| boxed(&frame.polygon, f))
        .collect();
    let tree = RTree::bulk_load(boxes);
    let mut holds = vec![false; frames.len()];
    for (i, site) in served.sites.iter().enumerate() {
        if !matches!(kind_of.get(&i), Some(GroupKind::Village | GroupKind::Town)) {
            continue;
        }
        let centre = site.rect.centre;
        if !(centre.0.is_finite() && centre.1.is_finite()) {
            continue;
        }
        let point = AABB::from_corners([centre.0, centre.1], [centre.0, centre.1]);
        for hit in tree.locate_in_envelope_intersecting(point) {
            if frames
                .get(hit.data)
                .is_some_and(|frame| inside(&frame.polygon, centre))
                && let Some(slot) = holds.get_mut(hit.data)
            {
                *slot = true;
            }
        }
    }
    (0..frames.len())
        .map(|f| {
            (
                f,
                Block {
                    faces: vec![f],
                    holds: every || holds.get(f).copied().unwrap_or(false),
                },
            )
        })
        .collect()
}

/// Why each stretch may not go, as far as that does not change while the rule works: what no rule may change, what
/// another rule has changed already, the streets a landmark keeps ([`Landmark::side`]) and those a path that no rule may
/// cut touches, and — for rule 6.1 — the streets that are no street of a village or a town.
/// A colour is no change of the network and does not count.
fn refusals(
    graph: &RoadGraph,
    kept_by_path: &BTreeSet<usize>,
    kept_by_landmark: &BTreeSet<usize>,
    of_a_place: &dyn Fn(&Stretch) -> bool,
    out: &RoadChanges,
    crossings: &BTreeMap<usize, Vec<(f64, f64)>>,
    untouched: &dyn Fn(&Stretch) -> bool,
) -> Vec<Option<&'static str>> {
    let changed: BTreeSet<&str> = out
        .stretches
        .iter()
        .filter(|(_, c)| c.extent.is_some() || c.gravel.is_some())
        .map(|(id, _)| id.as_str())
        .collect();
    graph
        .stretches
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if untouched(s) {
                Some(reason_of(s))
            } else if kept_by_landmark.contains(&i) {
                Some("landmark")
            } else if !of_a_place(s) {
                Some("place")
            } else if changed.contains(s.id.as_str()) {
                Some("changed")
            } else if kept_by_path.contains(&i) {
                Some("path")
            } else if crossings.contains_key(&i) {
                Some("crossing")
            } else {
                None
            }
        })
        .collect()
}

/// The street paths of the project, put into sets: paths that meet in a node hang on one another, and a set is held
/// when one of its paths is one that no rule may cut ([`fixed_path`]).
struct PathSets {
    /// The index into the features of every street path.
    paths: Vec<usize>,
    /// The paths of each set.
    sets: Vec<Vec<usize>>,
    /// Whether a path of the set is one that no rule may cut.
    held: Vec<bool>,
}

impl PathSets {
    fn new(features: &[Feature], served: &Served, lots: &[LotArea]) -> PathSets {
        let mut paths: Vec<usize> = Vec::new();
        let mut widths: Vec<f64> = Vec::new();
        for (i, f) in features.iter().enumerate() {
            if let FeatureKind::Path {
                street: true,
                width_m,
                ..
            } = f.kind
            {
                paths.push(i);
                widths.push(width_m);
            }
        }
        // the sets: two paths that meet in a node hang on one another
        let mut root: Vec<usize> = (0..paths.len()).collect();
        let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (n, &i) in paths.iter().enumerate() {
            for node in features.get(i).map(|f| &f.nodes).into_iter().flatten() {
                at.entry(*node).or_default().push(n);
            }
        }
        for same in at.values() {
            let mut of = same.iter().copied();
            if let Some(first) = of.next() {
                for other in of {
                    let (a, b) = (find_of(&mut root, first), find_of(&mut root, other));
                    if a != b {
                        let (low, high) = (a.min(b), a.max(b));
                        if let Some(slot) = root.get_mut(high) {
                            *slot = low;
                        }
                    }
                }
            }
        }
        let mut sets: Vec<Vec<usize>> = Vec::new();
        let mut which: BTreeMap<usize, usize> = BTreeMap::new();
        for n in 0..paths.len() {
            let of = find_of(&mut root, n);
            let next = sets.len();
            let set = *which.entry(of).or_insert(next);
            if set == next {
                sets.push(Vec::new());
            }
            if let Some(list) = sets.get_mut(set) {
                list.push(n);
            }
        }
        let held: Vec<bool> = sets
            .iter()
            .map(|set| {
                set.iter().any(|&n| {
                    let (Some(&i), Some(&width)) = (paths.get(n), widths.get(n)) else {
                        return false;
                    };
                    features
                        .get(i)
                        .is_some_and(|f| fixed_path(f, width, served, lots))
                })
            })
            .collect();
        PathSets { paths, sets, held }
    }

    /// The stretches each set touches: the roads its paths begin at, pass or end at.
    fn touched(&self, features: &[Feature], lines: &Lines) -> Vec<BTreeSet<usize>> {
        self.sets
            .iter()
            .map(|set| {
                let mut found: BTreeSet<usize> = BTreeSet::new();
                for &n in set {
                    let points = self
                        .paths
                        .get(n)
                        .and_then(|&i| features.get(i))
                        .map(|f| f.points.as_slice())
                        .unwrap_or_default();
                    for p in points {
                        found.extend(lines.near(&at_point(*p), TOUCH_M).into_keys());
                    }
                }
                found
            })
            .collect()
    }
}

/// The set a path is in, by the union of its parents.
fn find_of(root: &mut [usize], mut at: usize) -> usize {
    loop {
        let up = root.get(at).copied().unwrap_or(at);
        if up == at {
            return at;
        }
        at = up;
    }
}

/// Rule 5 of design 6.6 for every village and town on the map: the street that goes where two blocks leave less than
/// [`NARROW_M`] of free ground between them, the least important one first and the narrowest block first.
///
/// `landmarks` are the sides of the landmarks and of the buildings the user wants, as [`crate::buildings::feet`] gives
/// them: a street with one of them on it never goes. `exempt` tells the stretches no rule may change
/// ([`super::exempt`]). A stretch that another rule has already changed stays too.
///
/// A stretch goes only when it separates two inner blocks and is no dead end, so the number of connected parts of the
/// network never grows, and no node of a level crossing or of a bridge or tunnel head is left without its road. The
/// two blocks it separated are one afterwards, and are measured anew.
///
/// A driveway that begins at a street that goes and touches no other road that stays goes with it. A path that no rule
/// may cut — the aisle of a car park, which has no class, or one the user holds — keeps the street it begins at.
#[must_use]
pub fn narrow_blocks(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    lots: &[LotArea],
    landmarks: &[SideId],
    exempt: &dyn Fn(&Stretch) -> bool,
    out: &mut RoadChanges,
) -> NarrowBlocks {
    let keeps: BTreeSet<usize> = landmarks
        .iter()
        .filter_map(|side| graph.stretches.iter().position(|s| s.id == side.stretch))
        .collect();
    take_closer(
        graph,
        features,
        served,
        lots,
        &keeps,
        exempt,
        NARROW_M,
        false,
        &|_| true,
        RoadRule::NarrowBlock,
        out,
    )
}

/// The pass that rule 5 and rule 6.1 share: every block whose width is below `width_m` loses the least important small
/// street it may lose, the narrowest block first, until no such block has one; the two blocks it separated are one
/// afterwards and are measured anew.
///
/// `kept_by_landmark` are the stretches a landmark keeps ([`Landmark::side`]); `every_block` lets a face without a
/// village or town building act on its own, as rule 6.1 does; `of_a_place` tells the streets a rule may take at all
/// (all of them for rule 5); `rule` is the name the changes carry.
#[expect(
    clippy::too_many_arguments,
    reason = "one parameter for each word of the design's rules 5 and 6.1"
)]
pub(super) fn take_closer(
    graph: &RoadGraph,
    features: &[Feature],
    served: &Served,
    lots: &[LotArea],
    kept_by_landmark: &BTreeSet<usize>,
    exempt: &dyn Fn(&Stretch) -> bool,
    width_m: f64,
    every_block: bool,
    of_a_place: &dyn Fn(&Stretch) -> bool,
    rule: RoadRule,
    out: &mut RoadChanges,
) -> NarrowBlocks {
    let mut count = NarrowBlocks::default();
    let (frames, side_of) = frames_of(graph);
    if frames.is_empty() {
        return count;
    }
    // the roads, to find the paths that begin at one
    let lines = road_lines(graph);
    // a path that no rule may cut keeps the street it touches, with the paths that hang on it
    let paths = PathSets::new(features, served, lots);
    let touched = paths.touched(features, &lines);
    let kept_by_path: BTreeSet<usize> = touched
        .iter()
        .enumerate()
        .filter(|(set, _)| paths.held.get(*set).copied().unwrap_or(false))
        .flat_map(|(_, found)| found.iter().copied())
        .collect();
    let crossings = level_crossings(graph);
    let refusal = refusals(
        graph,
        &kept_by_path,
        kept_by_landmark,
        of_a_place,
        out,
        &crossings,
        exempt,
    );
    let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        if s.family.line_kind() != LineKind::Road {
            continue;
        }
        at.entry(s.start).or_default().push(i);
        at.entry(s.end).or_default().push(i);
    }
    let class: Vec<Option<StreetClass>> = graph.stretches.iter().map(|s| served.class(s)).collect();
    let blocks = blocks_holding(&frames, served, every_block);
    let faces = frames.len();
    let mut narrow = Narrow {
        graph,
        frames,
        side_of,
        class,
        refusal,
        parent: (0..faces).collect(),
        blocks,
        widths: BTreeMap::new(),
    };
    // how many blocks there are, and how many of them are too narrow, before anything goes; a face without a
    // village or town building is no block of its own here, unless the rule lets every face act
    let roots: Vec<usize> = narrow
        .blocks
        .iter()
        .filter(|(_, block)| block.holds)
        .map(|(&root, _)| root)
        .collect();
    count.blocks = roots.len();
    for root in roots {
        if narrow.width(root) < width_m {
            count.narrow += 1;
        }
    }
    let removed = take_away(&mut narrow, &mut count, &at, width_m, rule, out);
    // what the blocks that stay narrow keep, and why
    let roots: Vec<usize> = narrow.blocks.keys().copied().collect();
    for root in roots {
        if !narrow.blocks.get(&root).is_some_and(|block| block.holds)
            || narrow.width(root) >= width_m
        {
            continue;
        }
        let why = narrow.why_not(root, &removed, &at);
        for reason in why.into_iter().filter_map(|(_, reason)| reason) {
            *count.kept.entry(reason).or_default() += 1;
        }
    }
    drop_paths_hanging_on(&removed, features, served, lots, &lines, out);
    count
}

/// The sets of street paths that hang on a street that went and on no road that stays go with it (design 6.6, rule 6):
/// the driveway of a house that the other street serves, and a driveway hanging on a driveway. A set that a path no
/// rule may cut holds stays, and so does one that joins another road.
pub(crate) fn drop_paths_hanging_on(
    removed: &BTreeSet<usize>,
    features: &[Feature],
    served: &Served,
    lots: &[LotArea],
    roads: &Lines,
    out: &mut RoadChanges,
) {
    if removed.is_empty() {
        return;
    }
    let paths = PathSets::new(features, served, lots);
    let touched = paths.touched(features, roads);
    for (set, found) in touched.iter().enumerate() {
        if paths.held.get(set).copied().unwrap_or(false) {
            continue;
        }
        let gone = found.iter().any(|i| removed.contains(i));
        let staying = found.iter().any(|i| !removed.contains(i));
        if !gone || staying {
            continue;
        }
        for f in paths.sets.get(set).into_iter().flatten() {
            if let Some(feature) = paths.paths.get(*f).and_then(|&i| features.get(i)) {
                out.driveways.insert(feature.id.clone(), Extent::Remove);
            }
        }
    }
}

/// The lines of every road of the graph at its map place, to find the paths that begin at one.
pub(crate) fn road_lines(graph: &RoadGraph) -> Lines {
    let roads = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(_, s)| s.family.line_kind() == LineKind::Road);
    Lines::new(
        roads.map(|(i, s)| (i, &s.points[..], (0.0, polyline_length(&s.points)))),
        1.0,
    )
}

/// Takes the streets away, the narrowest block first, each time joining the two blocks and measuring the joined one
/// anew, until no block narrower than `width_m` has a street it may lose. Answers the stretches that went.
fn take_away(
    narrow: &mut Narrow<'_>,
    count: &mut NarrowBlocks,
    at: &BTreeMap<i64, Vec<usize>>,
    width_m: f64,
    rule: RoadRule,
    out: &mut RoadChanges,
) -> BTreeSet<usize> {
    let mut removed: BTreeSet<usize> = BTreeSet::new();
    loop {
        // the narrowest block that still has a street it may lose, ties told by the lowest stretch id around it
        let roots: Vec<usize> = narrow.blocks.keys().copied().collect();
        let mut pick: Option<(f64, String, usize, usize, usize)> = None;
        for root in roots {
            if !narrow.blocks.get(&root).is_some_and(|block| block.holds) {
                continue;
            }
            let width = narrow.width(root);
            if width >= width_m {
                continue;
            }
            let Some((stretch, other)) = narrow.takeable(root, &removed, at) else {
                continue;
            };
            let lowest = narrow.lowest(root);
            let better = pick.as_ref().is_none_or(|(own, id, ..)| {
                width < own - EPS_M || ((width - own).abs() <= EPS_M && lowest < *id)
            });
            if better {
                pick = Some((width, lowest, root, stretch, other));
            }
        }
        let Some((_, _, root, stretch, other)) = pick else {
            break;
        };
        if removed.contains(&stretch) || root == other {
            break;
        }
        let Some(s) = narrow.graph.stretches.get(stretch) else {
            break;
        };
        if let Some(class) = narrow.class.get(stretch).copied().flatten() {
            let taken = count.taken.entry(class).or_default();
            taken.0 += 1;
            taken.1 += polyline_length(&s.points);
        }
        let change = super::StretchChange {
            extent: Some((rule, Extent::Remove)),
            ..super::StretchChange::default()
        };
        out.stretches.insert(s.id.clone(), change);
        removed.insert(stretch);
        // the two blocks are one, and it is measured anew
        if let Some(block) = narrow.blocks.remove(&other)
            && let Some(join) = narrow.blocks.get_mut(&root)
        {
            join.faces.extend(block.faces);
            join.holds = join.holds || block.holds;
        }
        if let Some(slot) = narrow.parent.get_mut(other) {
            *slot = root;
        }
        narrow.widths.remove(&root);
        narrow.widths.remove(&other);
    }
    removed
}
