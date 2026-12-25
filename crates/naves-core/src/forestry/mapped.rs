// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The hunting stands and feeding places of OpenStreetMap (design 5.2).

use std::f64::consts::{PI, TAU};

use naves_formats::osm::OsmData;

use super::models::{FOREST_MODELS, ForestModel, ObjectKind};
use super::space::Space;
use super::{FOREST_PRESET, ForestObject, ForestryInput};
use crate::fill::rng::hash_of;
use crate::objects::ObjectId;
use crate::osmkind::{self, ElementRef, Kind, ring_centroid};
use crate::surround::Projected;
use crate::validate::{Rule, Violation};

/// Two mapped objects of one kind this near are the same object.
const SAME_M: f64 = 5.0;
/// How far from its mapped place an object may be put.
const SEARCH_M: u32 = 25;
/// A feeding shack.
const SHACK_SEARCH_M: u32 = 15;
/// The directions of a ring of the search, and of the view of a stand deep in the forest.
const DIRECTIONS: u32 = 16;
/// A stand this near the forest edge looks out of the forest.
const AT_EDGE_M: f64 = 30.0;
/// Half the distance over which the direction of the edge is taken.
const EDGE_STEP_M: f64 = 8.0;
/// How far the open ground of a view is looked at.
const OPEN_M: f64 = 60.0;
/// The ladder of a shack points to a road or path this near.
const WAY_M: f64 = 100.0;

type Point = (f64, f64);

/// A mapped object that has no free place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeftOut {
    /// The element of OpenStreetMap.
    pub element: ElementRef,
    /// A stand, or a rack for a feeding place.
    pub kind: ObjectKind,
    /// Where it is mapped, in map metres.
    pub at: (f64, f64),
}

impl LeftOut {
    /// The feature of the id its object would have.
    pub(super) fn feature(&self) -> String {
        feature(self.element)
    }

    /// The finding about it.
    #[must_use]
    pub fn violation(&self) -> Violation {
        let what = if self.kind == ObjectKind::Stand {
            "hunting stand"
        } else {
            "feeding place"
        };
        let (element, id) = parts(self.element);
        Violation {
            rule: Rule::ForestObjectLeftOut,
            at: self.at,
            message: format!(
                "The {what} of OpenStreetMap {element} {id} has no free place within {SEARCH_M} m and is left out"
            ),
        }
    }
}

fn parts(element: ElementRef) -> (&'static str, i64) {
    match element {
        ElementRef::Node(id) => ("node", id),
        ElementRef::Way(id) => ("way", id),
        ElementRef::Relation(id) => ("relation", id),
    }
}

/// The feature of the id of a mapped object, as in `node/123`.
fn feature(element: ElementRef) -> String {
    let (name, number) = parts(element);
    format!("{name}/{number}")
}

/// What the tags ask for: a stand or a feeding place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Stand,
    Feeding,
}

fn wanted(data: &OsmData, element: ElementRef) -> Option<Wanted> {
    let tags = match element {
        ElementRef::Node(id) => &data.nodes.get(&id)?.tags,
        ElementRef::Way(id) => &data.ways.get(&id)?.tags,
        ElementRef::Relation(id) => &data.relations.get(&id)?.tags,
    };
    match tags.get("amenity").map(String::as_str) {
        Some("hunting_stand") => Some(Wanted::Stand),
        Some("game_feeding") => Some(Wanted::Feeding),
        _ => None,
    }
}

/// The place of a node, or the centroid of the (largest) area.
fn place_of(projected: &Projected<'_>, element: ElementRef) -> Option<Point> {
    match element {
        ElementRef::Node(id) => {
            let node = projected.data.nodes.get(&id)?;
            projected.frame.to_map(node.lat, node.lon).ok()
        }
        ElementRef::Way(_) | ElementRef::Relation(_) => projected
            .rings(element)
            .iter()
            .filter_map(|(outer, _)| ring_centroid(outer))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(centre, _)| centre),
    }
}

pub(super) fn model_of(kind: ObjectKind, pick: u64) -> Option<&'static ForestModel> {
    let mut models = FOREST_MODELS.iter().filter(|m| m.kind == kind);
    let count = u64::try_from(models.clone().count()).ok()?.max(1);
    models.nth(usize::try_from(pick % count).ok()?)
}

/// Any direction, from the hash.
fn any_yaw(hash: u64) -> f64 {
    let step = u32::try_from(hash % 36_000).unwrap_or(0);
    f64::from(step) / 36_000.0 * TAU
}

/// The bearing of direction `k` of [`DIRECTIONS`], clockwise from north.
fn bearing(k: u32) -> f64 {
    f64::from(k) / f64::from(DIRECTIONS) * TAU
}

pub(super) fn step(from: Point, bearing: f64, metres: f64) -> Point {
    (
        from.0 + metres * bearing.sin(),
        from.1 + metres * bearing.cos(),
    )
}

/// The mapped place, then rings of 1 m steps outwards.
fn search(from: Point, reach_m: u32) -> impl Iterator<Item = Point> {
    std::iter::once(from).chain(
        (1..=reach_m)
            .flat_map(move |r| (0..DIRECTIONS).map(move |k| step(from, bearing(k), f64::from(r)))),
    )
}

/// How many places of the quarter in front, up to [`OPEN_M`], are open ground.
fn open_count(space: &Space<'_>, at: Point, to: f64) -> usize {
    (-3..=3)
        .flat_map(|side| (1..=12).map(move |d| (f64::from(side), f64::from(d))))
        .filter(|&(side, d)| {
            let angle = to + side * (PI / 12.0);
            space.is_open(step(at, angle, d * (OPEN_M / 12.0)))
        })
        .count()
}

/// The bearing of the view of a stand at `at`: out of the forest at its edge, else the most open way, of equal ones
/// the one that falls away most, then by the seed.
pub(super) fn view_bearing(
    input: &ForestryInput<'_>,
    space: &Space<'_>,
    feature: &str,
    at: Point,
) -> f64 {
    let edge = |dx: f64, dy: f64| input.forest.signed_edge_m((at.0 + dx, at.1 + dy));
    if edge(0.0, 0.0).abs() <= AT_EDGE_M {
        let east = edge(EDGE_STEP_M, 0.0) - edge(-EDGE_STEP_M, 0.0);
        let north = edge(0.0, EDGE_STEP_M) - edge(0.0, -EDGE_STEP_M);
        if east.hypot(north) > 1e-9 {
            return (-east).atan2(-north);
        }
    }
    let height = |p: Point| input.heightmap.sample_game(p.0, p.1);
    let seed = input.project.vegetation.seed;
    let here = height(at);
    (0..DIRECTIONS)
        .map(|k| {
            let to = bearing(k);
            // whole centimetres, so that rounding noise does not decide between equal drops
            let drop = ((here - height(step(at, to, OPEN_M))) * 100.0).round();
            let tie = hash_of(seed, &["forest-view", feature], (0, 0), k);
            (open_count(space, at, to), drop, tie, to)
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)))
        .map_or(0.0, |best| best.3)
}

/// The turn of `model` that points its ladder to `to`, a bearing.
pub(super) fn ladder_to(model: &ForestModel, to: f64) -> f64 {
    let (x, z) = model.ladder.unwrap_or((0.0, 1.0));
    (to - x.atan2(z)).rem_euclid(TAU)
}

/// The first free place of `model` within `reach_m` of `from`, turned as `yaw` wants at the place.
fn find(
    space: &Space<'_>,
    id: &ObjectId,
    model: &'static ForestModel,
    from: Point,
    reach_m: u32,
    yaw: impl Fn(Point) -> f64,
) -> Option<ForestObject> {
    search(from, reach_m).find_map(|at| {
        let yaw = yaw(at);
        space.fits(model, at, yaw, true).map(|seat| ForestObject {
            id: id.clone(),
            model,
            at,
            yaw,
            seat,
        })
    })
}

fn place(
    input: &ForestryInput<'_>,
    space: &Space<'_>,
    wanted: Wanted,
    id: &ObjectId,
    from: Point,
) -> Option<ForestObject> {
    let seed = input.project.vegetation.seed;
    let hash = |name: &str| hash_of(seed, &[name, &id.feature], (0, 0), 0);
    match wanted {
        Wanted::Stand => {
            let model = model_of(ObjectKind::Stand, hash("forest-stand"))?;
            // the ladder points away from the view
            find(space, id, model, from, SEARCH_M, |at| {
                ladder_to(model, view_bearing(input, space, &id.feature, at) + PI)
            })
        }
        Wanted::Feeding => {
            let yaw = any_yaw(hash("forest-yaw"));
            let shack = model_of(ObjectKind::Shack, 0)?;
            let rack = model_of(ObjectKind::Rack, 0)?;
            find(space, id, shack, from, SHACK_SEARCH_M, |at| {
                space.nearest_way(at, WAY_M).map_or(yaw, |way| {
                    ladder_to(shack, (way.0 - at.0).atan2(way.1 - at.1))
                })
            })
            .or_else(|| find(space, id, rack, from, SEARCH_M, |_| yaw))
        }
    }
}

/// Places the mapped hunting stands and feeding places, nodes first, then ways, then relations, each by id, and
/// takes their places in `space`. What has no free place is returned as left out; what is mapped off the map is
/// not looked at.
pub fn mapped(
    input: &ForestryInput<'_>,
    space: &mut Space<'_>,
) -> (Vec<ForestObject>, Vec<LeftOut>) {
    let placed = mapped_moved(input, space);
    (placed.0, placed.1)
}

/// As [`mapped`], and the kinds of the objects that do not stand at their mapped place.
pub(super) fn mapped_moved(
    input: &ForestryInput<'_>,
    space: &mut Space<'_>,
) -> (Vec<ForestObject>, Vec<LeftOut>, Vec<ObjectKind>) {
    let (mut objects, mut left, mut moved) = (Vec::new(), Vec::new(), Vec::new());
    let Some(data) = input.osm else {
        return (objects, left, moved);
    };
    let projected = Projected {
        data,
        frame: input.frame,
    };
    let size = input.project.map_size_m();
    let mut seen: Vec<(Wanted, Point)> = Vec::new();
    for element in osmkind::index(data)
        .remove(&Kind::PointObject)
        .unwrap_or_default()
    {
        let Some(wanted) = wanted(data, element) else {
            continue;
        };
        let Some(from) = place_of(&projected, element) else {
            continue;
        };
        let on_map = (0.0..=size).contains(&from.0) && (0.0..=size).contains(&from.1);
        let same = |&(w, at): &(Wanted, Point)| {
            w == wanted && (at.0 - from.0).hypot(at.1 - from.1) <= SAME_M
        };
        if !on_map || seen.iter().any(same) {
            continue;
        }
        seen.push((wanted, from));
        let id = ObjectId {
            preset: FOREST_PRESET.to_owned(),
            feature: feature(element),
            slot: 0,
        };
        match place(input, space, wanted, &id, from) {
            Some(object) => {
                space.take(&object);
                // the search starts at the mapped place itself
                if (object.at.0 - from.0).hypot(object.at.1 - from.1) > 1e-6 {
                    moved.push(object.model.kind);
                }
                objects.push(object);
            }
            None => left.push(LeftOut {
                element,
                kind: if wanted == Wanted::Stand {
                    ObjectKind::Stand
                } else {
                    ObjectKind::Rack
                },
                at: from,
            }),
        }
    }
    (objects, left, moved)
}
