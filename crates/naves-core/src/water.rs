// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water of a map: the switch of the water stage, the areas OpenStreetMap draws as water, and the reading of
//! them from the project's own OpenStreetMap copy.
//!
//! The areas are not [`crate::osm::LandPolygon`]s: those paint a ground class, have no id and no tags, and are in
//! latitude and longitude. A water area is what the flow network, the levels and the beds of the water plan read
//! (spec 2026-11-28, 5.4 and 5.5): it has the id it has in OpenStreetMap, the kind of water it is, and its outline
//! and holes in map metres.
//!
//! The flow network of those waterways is the [`network`] module, and the water levels along it are [`levels`].

pub mod aside;
pub mod beds;
pub mod beside;
pub mod bridges;
pub mod crossings;
pub mod islands;
pub mod levels;
pub mod mouths;
pub mod network;
pub mod openings;
pub mod passages;
pub mod pieces;
pub mod pipes;
pub mod spurs;
pub mod stands;
pub mod upper;
pub mod wet;

use std::collections::{BTreeMap, BTreeSet};

use naves_formats::osm::{MemberType, OsmData};

use crate::features::is_intermittent;
use crate::heightmap::MapGeo;
use crate::lot::ring_contains;
use crate::osm::{RawWay, Rings, assemble};

/// Whether the water stage runs in a build (spec 2026-11-28, 5.1).
///
/// A project turns its own water off with [`crate::project::WaterSettings::build`]. A build with the stage off is byte for
/// byte the build it was before there was one (`with_water_off_the_build_is_unchanged`).
pub const WATER_ENABLED: bool = true;

/// The tallest step a waterfall's `height` tag is believed to name, in metres: a higher one is a broken tag, not a
/// cliff, and the level solve takes the terrain's own step instead (spec 2026-11-28, 5.4).
pub const MAX_STEP_M: f64 = 100.0;

/// How much a chain of waterways must rise from its start to its end, in metres, before the direction OpenStreetMap
/// draws is read as wrong and the water is turned (spec 2026-11-28, 5.4): a terrain model is noisy by a metre or two,
/// and a stretch between two confluences keeps its direction and gets a cut bed instead (review finding C1).
pub const WATERWAY_MIN_RISE_M: f64 = 2.0;

/// How close to the outline of a lake, in metres, the end of a waterway is taken to be in the lake: OpenStreetMap draws
/// the last metre of a stream into a lake only roughly, so a metre of slack on every side counts as the water itself
/// (review finding I2).
pub const LAKE_SHORE_TOLERANCE_M: f64 = 1.0;

/// How long a stretch of a waterway inside a lake must be, in metres, before the lake is a lake the water is cut out of:
/// a way that only clips the shore of a lake runs on through it (review ruling R1).
pub const LAKE_MIN_INSIDE_M: f64 = 2.0;

/// How far the top of a channel's banks stands above the water surface of the reach, in metres (corridor design 4.3,
/// water plan Task 4): the surface of a reach is this far below its bank top, and the bank top is what the corridor
/// plan's bank ties hold roads and tracks to.
///
/// It is defined here once and read by [`levels::Levels::bank_top`], by the carved beds (water plan Task 5) and by the
/// corridor plan's bank ties (Task 19). The water a reach carries is therefore
/// `Channel::depth_m - BANK_FREEBOARD_M` deep: 1.7 m for a river (about 1.1 m as it is laid,
/// [`pieces::RIVER_DRAWN_M`]), 0.45 m for a stream, and a creek
/// has no water surface at all, by its class.
pub const BANK_FREEBOARD_M: f64 = 0.3;

/// The depth of water a car fords, in metres (spec 2026-11-28, 5.6): the bed of a ford is raised to this far below the
/// surface; a class whose water is shallower keeps its own depth.
pub const FORD_DEPTH_M: f64 = 0.5;

/// The depth of water a player swims in, in metres (spec 2026-11-28, 5.4): measured in the game for the water plan
/// (Task 1), ~1.5 m. A lake whose shore cannot reach it is reported ([`crate::validate::Rule::LakeTooShallow`]): the
/// first [`beds::SHORE_SHALLOW_M`] metres of its shore drop 1 m at [`beds::SHORE_RUN`] and the rest falls at
/// [`beds::SHORE_RUN_DEEP`]. It is also the shallowest depth a project may give its lakes.
pub const SWIM_DEPTH_M: f64 = 1.5;

/// The depth of a lake's bed below its level when a project does not say, in metres: the project's
/// `[water] lake_depth_m`, and what [`crate::water::beds::carve`] takes for one no bed can have.
pub const DEFAULT_LAKE_DEPTH_M: f64 = 3.0;

/// How far from a water area the corridor step keeps a road or a railway it moves, in metres: the piece of a road at a
/// node stands that far past the end of its line, and the validator tests the origin of a piece (corridor plan Task 16,
/// part B3a; the stand at (5612, 5046) was 4.2 m past the line).
///
/// It is the margin of the obstacles [`network::FlowNetwork::obstacles`] gives, and of the water areas the build keeps
/// its roads clear of, which read the same areas.
pub const WATER_AREA_MARGIN_M: f64 = 6.0;

/// The room a bridge keeps over water: from the water's surface to the underside of its deck, in metres (spec
/// 2026-11-28, 5.6).
pub const WATER_CLEARANCE_M: f64 = 2.0;

/// The room the height solves keep under the deck of a bridge over water, in metres: less than
/// [`WATER_CLEARANCE_M`], since lifting a bridge to the full room costs the roads beside it their grade. A deck
/// under [`WATER_CLEARANCE_M`] is told either way.
pub const WATER_CLEARANCE_ROW_M: f64 = 0.5;

/// What kind of water an area holds (spec 2026-11-28, 5.4 and 5.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WaterAreaKind {
    /// A lake: still water with a level of its own.
    Lake,
    /// A pond: a lake the map draws smaller.
    Pond,
    /// A reservoir: a lake held back by a dam.
    Reservoir,
    /// The area of a river (`water=river`): a waterway drawn as its own width, and every waterway inside it is a
    /// river (spec 5.4).
    RiverArea,
    /// A wetland: no water surface, wet ground.
    Wetland,
}

impl WaterAreaKind {
    /// The kind of water the tags of an area name, or `None` if the area is no water.
    #[must_use]
    pub fn of(tags: &BTreeMap<String, String>) -> Option<WaterAreaKind> {
        let get = |key: &str| tags.get(key).map(String::as_str);
        match get("water") {
            Some("river") => Some(WaterAreaKind::RiverArea),
            Some("lake") => Some(WaterAreaKind::Lake),
            Some("pond") => Some(WaterAreaKind::Pond),
            Some("reservoir") => Some(WaterAreaKind::Reservoir),
            _ if get("natural") == Some("wetland") => Some(WaterAreaKind::Wetland),
            _ if get("natural") == Some("water") => Some(WaterAreaKind::Lake),
            _ if get("landuse") == Some("reservoir") => Some(WaterAreaKind::Reservoir),
            _ => None,
        }
    }

    /// The kind in words, for a report.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            WaterAreaKind::Lake => "lake",
            WaterAreaKind::Pond => "pond",
            WaterAreaKind::Reservoir => "reservoir",
            WaterAreaKind::RiverArea => "river area",
            WaterAreaKind::Wetland => "wetland",
        }
    }
}

/// An area of water or of wet ground, in map metres.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterArea {
    /// Its identity in OpenStreetMap: `osm/way/<id>`, or `osm/relation/<id>/<part>` for a multipolygon.
    pub id: String,
    /// What kind of water it holds.
    pub kind: WaterAreaKind,
    /// The outer ring in map metres, closed (the first point is repeated at the end).
    pub outline: Vec<(f64, f64)>,
    /// The holes in it, closed rings, in map metres.
    pub holes: Vec<Vec<(f64, f64)>>,
    /// Tagged `intermittent=yes` or `seasonal=yes`: it holds water part of the year. An intermittent lake and a
    /// wetland get no water surface (spec 5.5).
    pub intermittent: bool,
}

impl WaterArea {
    /// Whether `p`, in map metres, lies in the water: inside the outer ring and in none of the holes.
    #[must_use]
    pub fn contains(&self, p: (f64, f64)) -> bool {
        ring_contains(&self.outline, p) && !self.holes.iter().any(|hole| ring_contains(hole, p))
    }
}

/// The water areas of `data` that lie on the map of `frame`: the ways first and the multipolygon relations after
/// them, each in id order.
///
/// A ring that cannot be closed (an extract cut it), that misses a node, or that cannot be projected is left out, as
/// is an area none of whose points lies on the map. The rings are the ones [`crate::osm::land_from`] assembles, from
/// the ways of the copy.
///
/// A way that is the **outer** member of a water relation **of its own class that gave an area** is no area of its own:
/// the relation carries it, with its holes. The class is open water against wetland: a way
/// tagged only `natural=water` that outlines a `water=river` relation is the river, not a lake on top of it. Anything
/// else keeps its own area — an `natural=water` pond in the inner role of a wetland's multipolygon, and the outer way of
/// a relation that gave no area at all. A way that is the outer ring of several relations that gave an area is carried
/// by every one of them, so it gives no area of its own either.
#[must_use]
pub fn water_areas(data: &OsmData, frame: &MapGeo) -> Vec<WaterArea> {
    // the nodes of the ways that are an area and of the members of an area relation, and those ways themselves
    let members: BTreeMap<i64, &[i64]> = data
        .relations
        .values()
        .filter(|relation| WaterAreaKind::of(&relation.tags).is_some())
        .flat_map(|relation| {
            relation
                .members
                .iter()
                .filter(|member| member.kind == MemberType::Way)
        })
        .filter_map(|member| {
            data.ways
                .get(&member.id)
                .map(|way| (way.id, way.nodes.as_slice()))
        })
        .collect();
    let nodes: BTreeMap<i64, (f64, f64)> = data
        .ways
        .values()
        .filter(|way| WaterAreaKind::of(&way.tags).is_some() || members.contains_key(&way.id))
        .flat_map(|way| way.nodes.iter())
        .filter_map(|id| data.nodes.get(id).map(|n| (*id, (n.lat, n.lon))))
        .collect();
    let side = frame.map_size_m();
    let project = |ring: &[(f64, f64)]| -> Option<Vec<(f64, f64)>> {
        let points: Vec<(f64, f64)> = ring
            .iter()
            .map(|&(lat, lon)| frame.to_map(lat, lon))
            .collect::<Result<_, _>>()
            .ok()?;
        let finite = points.iter().all(|(x, y)| x.is_finite() && y.is_finite());
        finite.then_some(points)
    };
    let on_the_map = |ring: &[(f64, f64)]| {
        ring.iter()
            .any(|&(x, y)| x >= 0.0 && y >= 0.0 && x <= side && y <= side)
    };
    // the multipolygon relations first, in id order, so that a way knows whether a relation of its own kind took it
    // over; their areas come after the ways', as they always have
    let mut from_relations = Vec::new();
    // the outer ways an assembled relation carries, each with the class of water it holds: a way that is the outer ring
    // of two relations is carried by both, and every one of them counts
    let mut carried: BTreeSet<(i64, bool)> = BTreeSet::new();
    for relation in data.relations.values() {
        let Some(kind) = WaterAreaKind::of(&relation.tags) else {
            continue;
        };
        let raw: Vec<RawWay> = relation
            .members
            .iter()
            .filter(|member| member.kind == MemberType::Way)
            .filter_map(|member| {
                let nodes = members.get(&member.id)?;
                Some(RawWay {
                    nodes: nodes.to_vec(),
                    inner: member.role == "inner",
                })
            })
            .collect();
        let before = from_relations.len();
        push_areas(
            &mut from_relations,
            &format!("osm/relation/{}", relation.id),
            kind,
            &relation.tags,
            assemble(&raw, &nodes),
            &project,
            &on_the_map,
        );
        // only a relation that did give an area has taken its outer ways over
        if from_relations.len() > before {
            for member in &relation.members {
                if member.kind == MemberType::Way && member.role != "inner" {
                    carried.insert((member.id, holds_open_water(kind)));
                }
            }
        }
    }
    let mut areas = Vec::new();
    // a way that is an area itself, in id order
    for way in data.ways.values() {
        let Some(kind) = WaterAreaKind::of(&way.tags) else {
            continue;
        };
        // an old-style multipolygon tags its outer way as well as the relation: the relation carries the holes, and the
        // way must not become a second area on top of it without them
        if carried.contains(&(way.id, holds_open_water(kind))) {
            continue;
        }
        let raw = [RawWay {
            nodes: way.nodes.clone(),
            inner: false,
        }];
        push_areas(
            &mut areas,
            &format!("osm/way/{}", way.id),
            kind,
            &way.tags,
            assemble(&raw, &nodes),
            &project,
            &on_the_map,
        );
    }
    areas.extend(from_relations);
    areas
}

/// Whether an area of this kind holds open water, as opposed to a wetland: the **class** of a water area, which is what
/// a relation and the outer ways it is made of must agree on. A lake, a pond, a reservoir and the area of a river are
/// open water; a wetland is wet ground, not a water surface (ruling D7, spec 5.4).
#[must_use]
fn holds_open_water(kind: WaterAreaKind) -> bool {
    kind != WaterAreaKind::Wetland
}

/// Adds the polygons of `rings` to `areas`: each as an area of its own, if it lies on the map.
fn push_areas(
    areas: &mut Vec<WaterArea>,
    id: &str,
    kind: WaterAreaKind,
    tags: &BTreeMap<String, String>,
    rings: Rings,
    project: &impl Fn(&[(f64, f64)]) -> Option<Vec<(f64, f64)>>,
    on_the_map: &impl Fn(&[(f64, f64)]) -> bool,
) {
    for (part, (outer, holes)) in rings.polygons.into_iter().enumerate() {
        let Some(outline) = project(&outer).filter(|ring| ring.len() >= 4) else {
            continue;
        };
        if !on_the_map(&outline) {
            continue;
        }
        let holes: Vec<Vec<(f64, f64)>> = holes
            .iter()
            .filter_map(|hole| project(hole))
            .filter(|hole| hole.len() >= 4)
            .collect();
        areas.push(WaterArea {
            // a way has one ring; a relation that is cut into several parts has one area per part
            id: if part == 0 {
                id.to_string()
            } else {
                format!("{id}/{part}")
            },
            kind,
            outline,
            holes,
            intermittent: is_intermittent(tags),
        });
    }
}
