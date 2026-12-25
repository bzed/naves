// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The OSM feature table: which feature kinds an OSM element is, from its tags and its shape (spec 5.4).
//!
//! Generators read the tags of the elements a kind lists; this module decides only the kinds. An element
//! that no row matches has no kind and stays in the copy all the same.

use std::collections::BTreeMap;

use naves_formats::osm::OsmData;

use crate::features::{self, FeatureKind};
use crate::heightmap::MapGeo;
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
    /// Every kind, in the order of the table.
    pub const ALL: [Kind; 21] = [
        Self::Road,
        Self::Path,
        Self::Lot,
        Self::Railway,
        Self::RailPoint,
        Self::Platform,
        Self::Waterway,
        Self::WaterPoint,
        Self::WaterArea,
        Self::Ground,
        Self::Piste,
        Self::Woodland,
        Self::TreeLine,
        Self::Tree,
        Self::Building,
        Self::Settlement,
        Self::Place,
        Self::Barrier,
        Self::Power,
        Self::Aerialway,
        Self::PointObject,
    ];

    /// The kind with this [`Kind::id`], if there is one.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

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
        // hunting stands and feeding places are also mapped as small areas
        ("amenity", "hunting_stand" | "game_feeding") if nodes || areas => Some(Kind::PointObject),
        ("amenity", "bench" | "waste_basket" | "shelter" | "drinking_water")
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

/// How the in-game map draws a place: the `type` of an entry of the world config's `class Names`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// A city or a town.
    City,
    /// A village.
    Village,
    /// A hamlet, a single dwelling, a farm or a locality.
    Local,
}

impl NameKind {
    /// The `type` string the game's world configs use (Livonia's `class Names` has `City`, `Village`, `Local`).
    #[must_use]
    pub fn config_type(self) -> &'static str {
        match self {
            Self::City => "City",
            Self::Village => "Village",
            Self::Local => "Local",
        }
    }

    fn of_place(place: &str) -> Option<Self> {
        match place {
            "city" | "town" => Some(Self::City),
            "village" => Some(Self::Village),
            "hamlet" | "isolated_dwelling" | "farm" | "locality" => Some(Self::Local),
            _ => None,
        }
    }
}

/// A named place on the map, for the world config's `class Names`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceName {
    /// The OSM element: `n`, `w` or `r` and its id (`n123`).
    pub osm_id: String,
    /// The name as OSM spells it.
    pub name: String,
    /// East of the map's south-west corner, in map metres.
    pub x: f64,
    /// North of the map's south-west corner, in map metres.
    pub y: f64,
    /// How the map draws it.
    pub kind: NameKind,
}

/// The centroid of a closed ring of map points (shoelace), or the mean of the points when the ring has no area.
pub(crate) fn ring_centroid(points: &[(f64, f64)]) -> Option<((f64, f64), f64)> {
    let (mut area2, mut cx, mut cy) = (0.0_f64, 0.0_f64, 0.0_f64);
    for pair in points.windows(2) {
        let [(x0, y0), (x1, y1)] = pair else {
            continue;
        };
        let cross = x0 * y1 - x1 * y0;
        area2 += cross;
        cx += (x0 + x1) * cross;
        cy += (y0 + y1) * cross;
    }
    if area2.abs() > 1e-9 {
        return Some(((cx / (3.0 * area2), cy / (3.0 * area2)), area2.abs() / 2.0));
    }
    let count = u32::try_from(points.len()).ok().filter(|n| *n > 0)?;
    let n = f64::from(count);
    let (sx, sy) = points
        .iter()
        .fold((0.0, 0.0), |(ax, ay), (x, y)| (ax + x, ay + y));
    Some(((sx / n, sy / n), 0.0))
}

/// The named places of `data` that lie on the map, as the map draws them, in element order (nodes, ways,
/// relations, each by id). An area place is at the centroid of its outer ring; of a multipolygon relation, the
/// largest outer ring that a single closed way makes (a ring of several ways is not assembled, so such a
/// relation gives no name). A place without a name, or at a position that cannot be projected or lies outside
/// `0..=map_size_m`, is left out. An area place with the same `place` value and name as a place node within
/// [`SAME_PLACE_M`] of it is that node's area (OSM often has both): only the node is kept.
#[must_use]
pub fn place_names(data: &OsmData, frame: &MapGeo, map_size_m: f64) -> Vec<PlaceName> {
    let Some(places) = index(data).remove(&Kind::Place) else {
        return Vec::new();
    };
    let project = |node_id: &i64| {
        let node = data.nodes.get(node_id)?;
        frame.to_map(node.lat, node.lon).ok()
    };
    let way_ring = |way_id: i64| -> Option<((f64, f64), f64)> {
        let way = data.ways.get(&way_id)?;
        if way.nodes.len() < 4 || way.nodes.first() != way.nodes.last() {
            return None;
        }
        let points: Option<Vec<(f64, f64)>> = way.nodes.iter().map(project).collect();
        ring_centroid(&points?)
    };
    let mut out: Vec<(PlaceName, String)> = Vec::new();
    for element in places {
        let (osm_id, tags, position) = match element {
            ElementRef::Node(id) => {
                let Some(node) = data.nodes.get(&id) else {
                    continue;
                };
                (format!("n{id}"), &node.tags, project(&id))
            }
            ElementRef::Way(id) => {
                let Some(way) = data.ways.get(&id) else {
                    continue;
                };
                (format!("w{id}"), &way.tags, way_ring(id).map(|(c, _)| c))
            }
            ElementRef::Relation(id) => {
                let Some(relation) = data.relations.get(&id) else {
                    continue;
                };
                let largest = relation
                    .members
                    .iter()
                    .filter(|m| m.kind == naves_formats::osm::MemberType::Way && m.role == "outer")
                    .filter_map(|m| way_ring(m.id))
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                (format!("r{id}"), &relation.tags, largest.map(|(c, _)| c))
            }
        };
        let name = tags.get("name").map_or("", |n| n.trim());
        let kind = tags.get("place").and_then(|p| NameKind::of_place(p));
        let (Some(kind), Some((x, y))) = (kind, position) else {
            continue;
        };
        let inside = |v: f64| v.is_finite() && (0.0..=map_size_m).contains(&v);
        if name.is_empty() || !inside(x) || !inside(y) {
            continue;
        }
        let place = tags.get("place").cloned().unwrap_or_default();
        out.push((
            PlaceName {
                osm_id,
                name: name.to_string(),
                x,
                y,
                kind,
            },
            place,
        ));
    }
    let nodes: Vec<(PlaceName, String)> = out
        .iter()
        .filter(|(n, _)| n.osm_id.starts_with('n'))
        .cloned()
        .collect();
    out.into_iter()
        .filter(|(n, place)| {
            n.osm_id.starts_with('n')
                || !nodes.iter().any(|(node, node_place)| {
                    node_place == place
                        && node.name == n.name
                        && (node.x - n.x).hypot(node.y - n.y) <= SAME_PLACE_M
                })
        })
        .map(|(n, _)| n)
        .collect()
}

/// Within this many map metres, a place node and an area with the same `place` and name are one place.
pub const SAME_PLACE_M: f64 = 2000.0;
