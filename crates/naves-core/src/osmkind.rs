// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The OSM feature table: which feature kinds an OSM element is, from its tags and its shape (spec 5.4).
//!
//! Generators read the tags of the elements a kind lists; this module decides only the kinds. An element
//! that no row matches has no kind and stays in the copy all the same.

use std::collections::BTreeMap;

use naves_formats::osm::OsmData;

use crate::features::{self, FeatureKind};
use crate::osm;

/// What an element is, as far as its shape goes: a node, a way (open or closed), or a relation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A node.
    Node,
    /// A way that is not closed.
    Way,
    /// A way with at least four nodes whose first and last node are the same: an area.
    ClosedWay,
    /// A relation of `type=multipolygon`.
    AreaRelation,
    /// Any other relation.
    OtherRelation,
}

/// A kind of feature (spec 5.4). The declaration order is the order of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A road (`highway=*`, as [`crate::features::classify`] decides).
    Road,
    /// A footpath (`highway=*`, as [`crate::features::classify`] decides).
    Path,
    /// A car park or camp site (as [`crate::osm::lot_tags_of`] decides).
    Lot,
    /// A railway line.
    Railway,
    /// A railway point: switch, crossing, signal, station and the like.
    RailPoint,
    /// A railway platform.
    Platform,
    /// A river, stream, canal or ditch line.
    Waterway,
    /// A waterfall, weir, dam, lock gate or ford.
    WaterPoint,
    /// A lake, pond, reservoir or wetland area.
    WaterArea,
    /// Bare ground: rock, sand, meadow, grassland, park and the like.
    Ground,
    /// A ski piste.
    Piste,
    /// Forest, wood or scrub.
    Woodland,
    /// A hedge or a row of trees.
    TreeLine,
    /// A single tree.
    Tree,
    /// A building.
    Building,
    /// A built-up or special-use area (residential, industrial, military, a `place` area).
    Settlement,
    /// A named place: city, town, village, hamlet and the like.
    Place,
    /// A fence, wall, gate or stile.
    Barrier,
    /// A power line, tower, pole or substation.
    Power,
    /// A cable car, chair lift or gondola line, pylon or station.
    Aerialway,
    /// A single object: bench, bin, shelter, wayside cross, guidepost, street lamp and the like.
    PointObject,
}

impl Kind {
    /// The `snake_case` id of the kind, as the report names it.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Road => "road",
            Self::Path => "path",
            Self::Lot => "lot",
            Self::Railway => "railway",
            Self::RailPoint => "rail_point",
            Self::Platform => "platform",
            Self::Waterway => "waterway",
            Self::WaterPoint => "water_point",
            Self::WaterArea => "water_area",
            Self::Ground => "ground",
            Self::Piste => "piste",
            Self::Woodland => "woodland",
            Self::TreeLine => "tree_line",
            Self::Tree => "tree",
            Self::Building => "building",
            Self::Settlement => "settlement",
            Self::Place => "place",
            Self::Barrier => "barrier",
            Self::Power => "power",
            Self::Aerialway => "aerialway",
            Self::PointObject => "point_object",
        }
    }
}

/// One element of an [`OsmData`]: its kind of id and its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementRef {
    /// A node with this id.
    Node(i64),
    /// A way with this id.
    Way(i64),
    /// A relation with this id.
    Relation(i64),
}

/// The kinds of an element with these tags and this shape: sorted, without duplicates. Empty when no row matches.
#[must_use]
pub fn kinds(tags: &BTreeMap<String, String>, shape: Shape) -> Vec<Kind> {
    let ways = matches!(shape, Shape::Way | Shape::ClosedWay);
    let areas = matches!(shape, Shape::ClosedWay | Shape::AreaRelation);
    let nodes = shape == Shape::Node;
    let get = |key: &str| tags.get(key).map(String::as_str);
    let mut found = Vec::new();

    match features::classify(tags) {
        Some(FeatureKind::Road { .. }) if ways => found.push(Kind::Road),
        Some(FeatureKind::Path { .. }) if ways => found.push(Kind::Path),
        _ => {}
    }
    if areas && osm::lot_tags_of(tags).is_some() {
        found.push(Kind::Lot);
    }
    // a `place=*` area is a settlement; a named place of the list is a place, as a node or as an area
    if let Some(place) = get("place") {
        if areas {
            found.push(Kind::Settlement);
        }
        if (nodes || areas)
            && get("name").is_some()
            && matches!(
                place,
                "city" | "town" | "village" | "hamlet" | "isolated_dwelling" | "farm" | "locality"
            )
        {
            found.push(Kind::Place);
        }
    }
    if nodes
        && get("tourism") == Some("information")
        && matches!(get("information"), Some("guidepost" | "board"))
    {
        found.push(Kind::PointObject);
    }

    for (key, value) in tags {
        found.extend(tag_kind(tags, key, value, shape));
    }
    found.sort();
    found.dedup();
    found
}

/// The kind an OSM tag `key=value` gives an element of this shape, for the rows of the table with one tag.
fn tag_kind(tags: &BTreeMap<String, String>, key: &str, value: &str, shape: Shape) -> Option<Kind> {
    let ways = matches!(shape, Shape::Way | Shape::ClosedWay);
    let areas = matches!(shape, Shape::ClosedWay | Shape::AreaRelation);
    let nodes = shape == Shape::Node;
    let way_or_area = ways || areas;
    match (key, value) {
        ("railway", "rail" | "light_rail" | "narrow_gauge" | "abandoned" | "disused" | "razed")
            if ways =>
        {
            Some(Kind::Railway)
        }
        (
            "railway",
            "switch" | "level_crossing" | "crossing" | "signal" | "buffer_stop" | "stop"
            | "station" | "halt",
        ) if nodes => Some(Kind::RailPoint),
        ("railway", "platform") if way_or_area => Some(Kind::Platform),
        ("public_transport", "platform")
            if way_or_area && tags.get("train").map(String::as_str) == Some("yes") =>
        {
            Some(Kind::Platform)
        }
        ("waterway", "river" | "stream" | "canal" | "ditch" | "drain" | "brook") if ways => {
            Some(Kind::Waterway)
        }
        ("waterway", "waterfall" | "weir" | "dam" | "lock_gate") if (ways || nodes) => {
            Some(Kind::WaterPoint)
        }
        ("ford", value) if (ways || nodes) && value != "no" => Some(Kind::WaterPoint),
        ("natural", "water" | "wetland") | ("landuse", "reservoir") if areas => {
            Some(Kind::WaterArea)
        }
        (
            "natural",
            "bare_rock" | "scree" | "shingle" | "glacier" | "sand" | "beach" | "heath"
            | "grassland" | "fell" | "desert",
        )
        | (
            "landuse",
            "meadow" | "grass" | "farmland" | "orchard" | "vineyard" | "quarry" | "cemetery"
            | "allotments" | "village_green" | "recreation_ground",
        )
        | ("leisure", "park" | "garden" | "pitch" | "golf_course")
            if areas =>
        {
            Some(Kind::Ground)
        }
        ("piste:type", "downhill" | "nordic") if way_or_area => Some(Kind::Piste),
        ("landuse", "forest") | ("natural", "wood" | "scrub") if areas => Some(Kind::Woodland),
        ("natural", "tree_row") | ("barrier", "hedge") if ways => Some(Kind::TreeLine),
        ("natural", "tree") if nodes => Some(Kind::Tree),
        ("building", value) if areas && value != "no" => Some(Kind::Building),
        (
            "landuse",
            "residential" | "commercial" | "retail" | "industrial" | "farmyard" | "military",
        ) if areas => Some(Kind::Settlement),
        ("military", value) if areas && value != "no" => Some(Kind::Settlement),
        ("barrier", "fence" | "wall" | "retaining_wall" | "guard_rail") if ways => {
            Some(Kind::Barrier)
        }
        ("barrier", "gate" | "stile") if (ways || nodes) => Some(Kind::Barrier),
        ("power", "line" | "minor_line") if ways => Some(Kind::Power),
        ("power", "tower" | "pole") if nodes => Some(Kind::Power),
        ("power", "substation") if nodes || areas => Some(Kind::Power),
        ("aerialway", "pylon" | "station") if nodes => Some(Kind::Aerialway),
        ("aerialway", _) if ways => Some(Kind::Aerialway),
        ("amenity", "bench" | "waste_basket" | "shelter" | "hunting_stand" | "drinking_water")
        | ("man_made", "cross" | "water_well" | "mast" | "tower" | "water_tower")
        | ("historic", "wayside_cross" | "wayside_shrine")
        | ("highway", "street_lamp" | "bus_stop")
            if nodes =>
        {
            Some(Kind::PointObject)
        }
        _ => None,
    }
}

/// The elements of `data` per kind, each list in id order (nodes, then ways, then relations, each by id).
#[must_use]
pub fn index(data: &OsmData) -> BTreeMap<Kind, Vec<ElementRef>> {
    let mut out: BTreeMap<Kind, Vec<ElementRef>> = BTreeMap::new();
    let mut add = |tags: &BTreeMap<String, String>, shape: Shape, element: ElementRef| {
        for kind in kinds(tags, shape) {
            out.entry(kind).or_default().push(element);
        }
    };
    for (id, node) in &data.nodes {
        add(&node.tags, Shape::Node, ElementRef::Node(*id));
    }
    for (id, way) in &data.ways {
        let closed = way.nodes.len() >= 4 && way.nodes.first() == way.nodes.last();
        let shape = if closed { Shape::ClosedWay } else { Shape::Way };
        add(&way.tags, shape, ElementRef::Way(*id));
    }
    for (id, relation) in &data.relations {
        let shape = if relation.tags.get("type").map(String::as_str) == Some("multipolygon") {
            Shape::AreaRelation
        } else {
            Shape::OtherRelation
        };
        add(&relation.tags, shape, ElementRef::Relation(*id));
    }
    out
}
