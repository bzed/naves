// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Land polygons from OpenStreetMap `.osm.pbf` extracts: the water areas (the only class this module decides, a lake
//! or a reservoir is a water bed), the ground areas, which keep their tags because the class of one comes from them
//! ([`crate::surface::osm_ground`]), and the lots (car parks, camp sites and similar areas) that the `lot` module
//! reads.
//!
//! The ground areas have no priority and keep their tags, because the class of one depends on the climate: they are
//! classes when the project's climate is known, in [`crate::surface::LoadedSources`].
//!
//! The areas and the highway ways are derived from the project's own copy of the OSM data ([`OsmData`], see
//! [`crate::osmcopy`]): [`land_from`] and [`ways_from`] look up relations, ways and nodes by id in memory.
//!
//! The `osmpbf` crate can panic on a damaged file (unchecked delta sums, an unknown member type). The readers of
//! [`crate::osmdata`] and [`crate::osmcopy`] run under `catch_unwind` and turn such a panic into
//! [`OsmError::Malformed`]. The unit test of the guard, the damaged-file tests and the fuzz targets `osm_read` and
//! `osm_ways` (which silence libFuzzer's aborting panic hook, so that the guard can do its work) check that
//! nothing else escapes.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use naves_formats::osm::{MemberType, OsmData};

use crate::landcover::GeoWindow;
use crate::surface::SurfaceClass;

/// Errors reading OSM data.
#[derive(Debug, thiserror::Error)]
pub enum OsmError {
    /// The PBF decoder rejected the data.
    #[error("cannot read OSM data: {0}")]
    Pbf(#[from] osmpbf::Error),
    /// The data made the decoder fail in a way it does not report itself (a damaged file).
    #[error("damaged OSM data: {0}")]
    Malformed(String),
    /// An error in one of the files that were read.
    #[error("{}: {source}", path.display())]
    File {
        /// The file concerned.
        path: PathBuf,
        /// What went wrong.
        source: Box<OsmError>,
    },
}

/// A (latitude, longitude) pair in degrees.
type Point = (f64, f64);

/// An area of one ground class.
#[derive(Debug, Clone, PartialEq)]
pub struct LandPolygon {
    /// The ground class the area paints.
    pub class: SurfaceClass,
    /// Higher wins where areas overlap.
    pub priority: u8,
    /// The outer ring, closed (the first point is repeated at the end), as (lat, lon).
    pub outer: Vec<(f64, f64)>,
    /// Holes in the area, closed rings.
    pub holes: Vec<Vec<(f64, f64)>>,
}

/// A lot area: a car park, camp site or similar place, before it is projected onto the map.
///
/// Not a [`LandPolygon`]: it paints nothing by itself; the `lot` module turns it into a `LotArea`.
#[derive(Debug, Clone, PartialEq)]
pub struct LotPolygon {
    /// The OpenStreetMap id of the way or of the relation.
    pub id: i64,
    /// The area is a multipolygon relation (the id is a relation id), not a way.
    pub relation: bool,
    /// The index of the outer ring among the rings of the relation (0 for a way).
    pub part: usize,
    /// The tags that matter for a lot (see [`LOT_TAGS`]); of the relation for a relation.
    pub tags: BTreeMap<String, String>,
    /// The outer ring, closed, as (lat, lon).
    pub outer: Vec<(f64, f64)>,
    /// Holes in the area, closed rings.
    pub holes: Vec<Vec<(f64, f64)>>,
}

/// An area whose ground class comes from its tags (design 5.2): a meadow, a scrub patch, a field, an orchard, a
/// forest.
///
/// Not a [`LandPolygon`]: the class depends on the climate and is decided later, by
/// [`crate::surface::osm_ground_class`]; and where ground areas overlap, the smallest decides rather than a priority.
#[derive(Debug, Clone, PartialEq)]
pub struct GroundArea {
    /// The tags that decide the class (`natural`, `landuse`, `leisure`, `grassland`, `leaf_type`, `wood`:
    /// [`crate::surface::GROUND_TAGS`]), and `species` and `genus`, which a forest area keeps for its trees.
    pub tags: BTreeMap<String, String>,
    /// The outer ring, closed, as (lat, lon).
    pub outer: Vec<(f64, f64)>,
    /// Holes in the area, closed rings.
    pub holes: Vec<Vec<(f64, f64)>>,
}

/// The tags kept on a [`LotPolygon`].
pub const LOT_TAGS: [&str; 12] = [
    "amenity",
    "tourism",
    "highway",
    "parking",
    "surface",
    "layer",
    "building",
    "location",
    "access",
    "caravan_site:type",
    "area",
    "place",
];

/// The areas of a window and the number of rings that could not be built.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OsmLand {
    /// The areas, ways first and relations after them, each in id order.
    pub polygons: Vec<LandPolygon>,
    /// The ground areas (meadow, grass, scrub, farmland, orchard, forest and the like), ways first and relations
    /// after them, each in id order, and the parts of a relation in ring order.
    pub ground: Vec<GroundArea>,
    /// The lots (car parks, camp sites and similar areas), ways first and relations after them, each in id
    /// order and the parts of a relation in ring order.
    pub lots: Vec<LotPolygon>,
    /// Rings skipped because they are unclosed, miss nodes or ways, or have no outer ring (the usual
    /// result of an extract that cuts a polygon at its border).
    pub skipped_rings: usize,
    /// Rings of lots (car parks, camp sites and similar areas) skipped for the same reasons. Counted apart from
    /// [`OsmLand::skipped_rings`], which the land cover's warning reads: a lot is not decided by the land cover.
    pub skipped_lot_rings: usize,
}

/// A way as a member of an area: its node ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawWay {
    /// Node ids in order.
    pub nodes: Vec<i64>,
    /// The relation member role was `inner`.
    pub inner: bool,
}

/// An outer ring and the holes in it, as (lat, lon) points.
pub type RingsWithHoles = (Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>);

/// The polygons made from a set of ways.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rings {
    /// Outer ring and holes of every polygon.
    pub polygons: Vec<RingsWithHoles>,
    /// Rings that could not be built.
    pub skipped: usize,
}

/// The class and priority of an area with these tags: the water beds alone.
///
/// Every other class of the table of design 5.2 is a [`GroundArea`]: the snow, sand, rock and settlement areas of
/// OpenStreetMap compete with the meadows, forests and parks drawn inside them like any other ground area, by size, so
/// a park inside a village and a forest inside a training area keep their class. A water bed needs no such rule: it is
/// the bed of a lake whatever is drawn on it.
fn classify<'a>(tags: impl Iterator<Item = (&'a str, &'a str)>) -> Option<(SurfaceClass, u8)> {
    tags.into_iter()
        .find_map(|(key, value)| match (key, value) {
            // the priority of the water beds; `validate::water_test` reads it
            ("natural", "water") | ("landuse", "reservoir") => Some((SurfaceClass::WaterBed, 3)),
            _ => None,
        })
}

/// The kept tags of an area that is a lot: a way or relation tagged `amenity=parking`, `amenity=tourist_bus_parking`,
/// `highway=rest_area`, `tourism=camp_site` or `tourism=caravan_site`, or a place where people walk — `highway=pedestrian`
/// tagged `area=yes`, and `place=square` whose own `surface` says paved. Single bays (`amenity=parking_space`) and
/// pitches (`tourism=camp_pitch`) are not lots, and neither is a square of gravel, ground or grass: only a paved one is
/// paved ground.
///
/// A multipolygon is an area by its type, so a pedestrian one needs no `area=yes`; it is kept with that tag, because the
/// kind of the lot is read from the kept tags, which do not have the type.
fn lot_tags<'a>(
    tags: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<BTreeMap<String, String>> {
    let mut is_lot = false;
    let mut multipolygon = false;
    let mut kept = BTreeMap::new();
    for (key, value) in tags {
        multipolygon |= (key, value) == ("type", "multipolygon");
        is_lot |= matches!(
            (key, value),
            ("amenity", "parking" | "tourist_bus_parking")
                | ("highway", "rest_area")
                | ("tourism", "camp_site" | "caravan_site")
        );
        if LOT_TAGS.contains(&key) {
            kept.insert(key.to_string(), value.to_string());
        }
    }
    if multipolygon
        && kept
            .get("highway")
            .is_some_and(|value| value == "pedestrian")
    {
        kept.insert("area".to_string(), "yes".to_string());
    }
    let get = |key: &str| kept.get(key).map(String::as_str);
    let walks = get("highway") == Some("pedestrian") && get("area") == Some("yes");
    let square = get("place") == Some("square")
        && get("surface").and_then(crate::lot::paving) == Some(crate::lot::Paving::Paved);
    (is_lot || walks || square).then_some(kept)
}

/// The kept tags of `tags` if they make a lot (see [`LOT_TAGS`]), else `None`: the test the reader of an extract
/// applies, for ways that come from elsewhere (the hand-made edits).
#[must_use]
pub fn lot_tags_of(tags: &BTreeMap<String, String>) -> Option<BTreeMap<String, String>> {
    lot_tags(tags.iter().map(|(k, v)| (k.as_str(), v.as_str())))
}

/// The kept tags of `tags` if they make a ground area (design 5.2), else `None`.
fn ground_tags<'a>(
    tags: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<BTreeMap<String, String>> {
    let kept: BTreeMap<String, String> = tags
        .filter(|(key, _)| crate::surface::GROUND_TAGS.contains(key))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    crate::surface::osm_ground::is_ground(&kept).then_some(kept)
}

/// Even-odd test of `point` against a closed ring.
fn ring_contains(ring: &[Point], point: Point) -> bool {
    let mut inside = false;
    for pair in ring.windows(2) {
        let [(lat_a, lon_a), (lat_b, lon_b)] = pair else {
            continue;
        };
        if (*lat_a > point.0) != (*lat_b > point.0) {
            let at = lon_a + (point.0 - lat_a) / (lat_b - lat_a) * (lon_b - lon_a);
            if point.1 < at {
                inside = !inside;
            }
        }
    }
    inside
}

/// Joins ways end to end into closed rings; counts what cannot be closed or resolved in `skipped`.
fn join_rings(
    ways: &[&[i64]],
    nodes: &BTreeMap<i64, (f64, f64)>,
    skipped: &mut usize,
) -> Vec<Vec<Point>> {
    // node id -> the ways that start or end there, in input order
    let mut at_end: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, way) in ways.iter().enumerate() {
        if let (Some(first), Some(last)) = (way.first(), way.last()) {
            at_end.entry(*first).or_default().push(index);
            if first != last {
                at_end.entry(*last).or_default().push(index);
            }
        }
    }
    let mut used = vec![false; ways.len()];
    let mut rings = Vec::new();
    for (start, way) in ways.iter().enumerate() {
        if used.get(start).copied().unwrap_or(true) {
            continue;
        }
        if let Some(flag) = used.get_mut(start) {
            *flag = true;
        }
        let mut chain: Vec<i64> = way.to_vec();
        let closed = loop {
            let (Some(first), Some(last)) = (chain.first().copied(), chain.last().copied()) else {
                break false;
            };
            if chain.len() >= 2 && first == last {
                break true;
            }
            let next = at_end.get(&last).and_then(|candidates| {
                candidates
                    .iter()
                    .copied()
                    .find(|&c| !used.get(c).copied().unwrap_or(true))
            });
            let Some(next) = next else { break false };
            if let Some(flag) = used.get_mut(next) {
                *flag = true;
            }
            let Some(other) = ways.get(next) else {
                break false;
            };
            if other.first() == Some(&last) {
                chain.extend(other.iter().skip(1));
            } else {
                chain.extend(other.iter().rev().skip(1));
            }
        };
        // a ring needs three corners and the closing point
        if !closed || chain.len() < 4 {
            *skipped += 1;
            continue;
        }
        let points: Option<Vec<Point>> = chain.iter().map(|id| nodes.get(id).copied()).collect();
        match points {
            Some(points) => rings.push(points),
            None => *skipped += 1,
        }
    }
    rings
}

/// Joins the member ways end to end into rings and pairs holes with the outer ring that contains them.
///
/// A ring that cannot be closed (an extract cut it), misses a node, has fewer than three corners, or is a
/// hole inside no outer ring is skipped and counted in [`Rings::skipped`].
#[must_use]
pub fn assemble(ways: &[RawWay], nodes: &BTreeMap<i64, (f64, f64)>) -> Rings {
    let mut skipped = 0;
    let outer: Vec<&[i64]> = ways
        .iter()
        .filter(|w| !w.inner)
        .map(|w| w.nodes.as_slice())
        .collect();
    let inner: Vec<&[i64]> = ways
        .iter()
        .filter(|w| w.inner)
        .map(|w| w.nodes.as_slice())
        .collect();
    let mut polygons: Vec<(Vec<Point>, Vec<Vec<Point>>)> = join_rings(&outer, nodes, &mut skipped)
        .into_iter()
        .map(|ring| (ring, Vec::new()))
        .collect();
    for hole in join_rings(&inner, nodes, &mut skipped) {
        let owner = hole.first().and_then(|&corner| {
            polygons
                .iter_mut()
                .find(|(outer, _)| ring_contains(outer, corner))
        });
        match owner {
            Some((_, holes)) => holes.push(hole),
            None => skipped += 1,
        }
    }
    Rings { polygons, skipped }
}

/// Whether `tags` make an area that [`land_from`] looks at: a ground class or a lot.
pub(crate) fn is_land_area<'a>(tags: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> bool {
    classify(tags.clone()).is_some() || lot_tags(tags).is_some()
}

/// A relation that describes an area.
struct Relation {
    id: i64,
    area: Option<(SurfaceClass, u8)>,
    ground: Option<BTreeMap<String, String>>,
    lot: Option<BTreeMap<String, String>>,
    /// (way id, role is `inner`)
    members: Vec<(i64, bool)>,
}

/// A way that is an area or a member of one.
struct WayRecord {
    id: i64,
    area: Option<(SurfaceClass, u8)>,
    ground: Option<BTreeMap<String, String>>,
    lot: Option<BTreeMap<String, String>>,
    nodes: Vec<i64>,
}

fn touches(window: GeoWindow, ring: &[Point]) -> bool {
    let (mut south, mut north) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut west, mut east) = (f64::INFINITY, f64::NEG_INFINITY);
    for &(lat, lon) in ring {
        south = south.min(lat);
        north = north.max(lat);
        west = west.min(lon);
        east = east.max(lon);
    }
    south <= window.north && north >= window.south && west <= window.east && east >= window.west
}

/// A group of ways that make one area: a tagged way, or the members of a multipolygon relation.
struct Group {
    area: Option<(SurfaceClass, u8)>,
    ground: Option<BTreeMap<String, String>>,
    /// The id, whether it is a relation, and the kept tags, if the group is a lot.
    lot: Option<(i64, bool, BTreeMap<String, String>)>,
    ways: Vec<RawWay>,
    /// Member ways that are in none of the sources.
    missing: usize,
}

/// The south-west and north-east corner of the nodes of `ways` that are known, if any.
fn extent(ways: &[RawWay], nodes: &BTreeMap<i64, Point>) -> Option<GeoWindow> {
    let mut known = ways
        .iter()
        .flat_map(|w| w.nodes.iter())
        .filter_map(|id| nodes.get(id));
    let &(lat, lon) = known.next()?;
    let mut window = GeoWindow {
        south: lat,
        west: lon,
        north: lat,
        east: lon,
    };
    for &(lat, lon) in known {
        window.south = window.south.min(lat);
        window.north = window.north.max(lat);
        window.west = window.west.min(lon);
        window.east = window.east.max(lon);
    }
    Some(window)
}

fn overlaps(a: GeoWindow, b: GeoWindow) -> bool {
    a.south <= b.north && a.north >= b.south && a.west <= b.east && a.east >= b.west
}

/// Assembles the rings of `group` and adds the ones that touch `window` to `land`, as an area and as a lot.
fn add_group(land: &mut OsmLand, group: &Group, nodes: &BTreeMap<i64, Point>, window: GeoWindow) {
    // Only what lies on the map counts, so that the extract's cut polygons far away neither cost time
    // nor show up as skipped rings.
    if !extent(&group.ways, nodes).is_some_and(|e| overlaps(e, window)) {
        return;
    }
    let rings = assemble(&group.ways, nodes);
    // The land cover's warning reads `skipped_rings`; a group that is only a lot is counted apart.
    if group.area.is_some() {
        land.skipped_rings += rings.skipped + group.missing;
    } else {
        land.skipped_lot_rings += rings.skipped + group.missing;
    }
    for (part, (outer, holes)) in rings.polygons.into_iter().enumerate() {
        if !touches(window, &outer) {
            continue;
        }
        if let Some((class, priority)) = group.area {
            land.polygons.push(LandPolygon {
                class,
                priority,
                outer: outer.clone(),
                holes: holes.clone(),
            });
        }
        // A water bed is decided before every ground area, so an area that is water and something else needs no ground
        // area: it would never decide a cell and only be painted a second time.
        if group.area.is_none()
            && let Some(tags) = &group.ground
        {
            land.ground.push(GroundArea {
                tags: tags.clone(),
                outer: outer.clone(),
                holes: holes.clone(),
            });
        }
        if let Some((id, relation, tags)) = &group.lot {
            land.lots.push(LotPolygon {
                id: *id,
                relation: *relation,
                part,
                tags: tags.clone(),
                outer,
                holes,
            });
        }
    }
}

/// The groups of ways that make an area, assembled into rings and cut to `window`.
fn land_of(
    relations: &[Relation],
    ways: &[WayRecord],
    nodes: &BTreeMap<i64, Point>,
    window: GeoWindow,
) -> OsmLand {
    let mut groups: Vec<Group> = Vec::new();
    for way in ways {
        if way.area.is_some() || way.lot.is_some() || way.ground.is_some() {
            groups.push(Group {
                area: way.area,
                ground: way.ground.clone(),
                lot: way.lot.clone().map(|tags| (way.id, false, tags)),
                ways: vec![RawWay {
                    nodes: way.nodes.clone(),
                    inner: false,
                }],
                missing: 0,
            });
        }
    }
    let by_id: BTreeMap<i64, &WayRecord> = ways.iter().map(|w| (w.id, w)).collect();
    for relation in relations {
        let mut group = Group {
            area: relation.area,
            ground: relation.ground.clone(),
            lot: relation.lot.clone().map(|tags| (relation.id, true, tags)),
            ways: Vec::new(),
            missing: 0,
        };
        for &(id, inner) in &relation.members {
            match by_id.get(&id) {
                Some(way) => group.ways.push(RawWay {
                    nodes: way.nodes.clone(),
                    inner,
                }),
                None => group.missing += 1,
            }
        }
        groups.push(group);
    }

    let mut land = OsmLand::default();
    for group in &groups {
        add_group(&mut land, group, nodes, window);
    }
    land
}

/// The areas of `data` that touch `window`: water, rock and built-up areas and the lots.
///
/// The same result as reading the extracts the data came from, as far as `data` holds them: relations, ways and
/// nodes are looked up by id, rings are assembled from the ways of a polygon, and only areas that lie on `window`
/// count, also in [`OsmLand::skipped_rings`]. A member way that is not in `data` makes its ring a skipped one.
#[must_use]
pub fn land_from(data: &OsmData, window: GeoWindow) -> OsmLand {
    let relations: Vec<Relation> = data
        .relations
        .values()
        .filter_map(|relation| {
            let tags = || relation.tags.iter().map(|(k, v)| (k.as_str(), v.as_str()));
            let is_area = relation
                .tags
                .get("type")
                .is_some_and(|value| value == "multipolygon");
            let area = classify(tags());
            let ground = ground_tags(tags());
            let lot = lot_tags(tags());
            (is_area && (area.is_some() || ground.is_some() || lot.is_some())).then(|| Relation {
                id: relation.id,
                area,
                ground,
                lot,
                members: relation
                    .members
                    .iter()
                    .filter(|m| m.kind == MemberType::Way)
                    .map(|m| (m.id, m.role == "inner"))
                    .collect(),
            })
        })
        .collect();
    let members: BTreeSet<i64> = relations
        .iter()
        .flat_map(|r| r.members.iter().map(|&(id, _)| id))
        .collect();
    let ways: Vec<WayRecord> =
        data.ways
            .values()
            .filter_map(|way| {
                let tags = || way.tags.iter().map(|(k, v)| (k.as_str(), v.as_str()));
                let area = classify(tags());
                let ground = ground_tags(tags());
                let lot = lot_tags(tags());
                (area.is_some() || ground.is_some() || lot.is_some() || members.contains(&way.id))
                    .then(|| WayRecord {
                        id: way.id,
                        area,
                        ground,
                        lot,
                        nodes: way.nodes.clone(),
                    })
            })
            .collect();
    let nodes: BTreeMap<i64, Point> = ways
        .iter()
        .flat_map(|w| w.nodes.iter())
        .filter_map(|id| data.nodes.get(id).map(|n| (*id, (n.lat, n.lon))))
        .collect();
    land_of(&relations, &ways, &nodes, window)
}

/// Runs `read` and turns a panic inside the PBF decoder into [`OsmError::Malformed`].
pub(crate) fn guarded<T>(read: impl FnOnce() -> Result<T, OsmError>) -> Result<T, OsmError> {
    catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| {
        Err(OsmError::Malformed(
            "the decoder failed on this data".to_string(),
        ))
    })
}

// --- highway ways -------------------------------------------------------------------------------------------------

/// The tags of a highway way that are kept: the ones the road classification reads.
pub const WAY_TAGS: [&str; 15] = [
    "highway",
    "tracktype",
    "surface",
    "smoothness",
    "service",
    "sac_scale",
    "trail_visibility",
    "bridge",
    "tunnel",
    "area",
    "waterway",
    "junction",
    "layer",
    "foot",
    "oneway",
];

/// The tags a water way keeps besides [`WAY_TAGS`]: its `width`, which decides whether a culvert can carry it under a
/// road (see [`crate::bridgekind::CULVERT_WATER_MAX_M`]). Not part of [`WAY_TAGS`], so the fingerprints of edits on
/// roads stay as they are.
pub const WATER_WAY_TAGS: [&str; 1] = ["width"];

/// The tags a railway way keeps: the ones [`crate::features::classify`] reads for a line of rails. Kept apart from
/// [`WAY_TAGS`] so that the fingerprints of edits on roads stay as they are.
pub const RAIL_WAY_TAGS: [&str; 8] = [
    "railway", "gauge", "tracks", "usage", "service", "bridge", "tunnel", "layer",
];

/// The tags a railway node keeps: the ones the stages of the railway read ([`crate::railgraph::RailNode`]).
pub const RAIL_NODE_TAGS: [&str; 9] = [
    "railway",
    "railway:signal:position",
    "railway:signal:direction",
    "name",
    "public_transport",
    "platform",
    "local_ref",
    "ref",
    "crossing:barrier",
];

/// An OpenStreetMap node with a `railway` tag that is a point of a railway (see [`rail_nodes_from`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OsmRailNode {
    /// The OSM node id.
    pub id: i64,
    /// Latitude in degrees.
    pub lat: f64,
    /// Longitude in degrees.
    pub lon: f64,
    /// The tags of [`RAIL_NODE_TAGS`] the node has.
    pub tags: BTreeMap<String, String>,
}

/// The nodes of `data` inside `window` whose `railway` tag is a point of a railway (a switch, a level crossing, a
/// signal, a stop, a buffer stop: see [`crate::railgraph::RailPointKind`]), in the order of their ids. Like
/// [`rail_ways_from`] they are kept apart from everything the road stages read.
#[must_use]
pub fn rail_nodes_from(data: &OsmData, window: GeoWindow) -> Vec<OsmRailNode> {
    data.nodes
        .values()
        .filter(|n| {
            n.lat >= window.south
                && n.lat <= window.north
                && n.lon >= window.west
                && n.lon <= window.east
                && n.tags
                    .get("railway")
                    .is_some_and(|v| crate::railgraph::RailPointKind::from_tag(v).is_some())
        })
        .map(|n| OsmRailNode {
            id: n.id,
            lat: n.lat,
            lon: n.lon,
            tags: n
                .tags
                .iter()
                .filter(|(key, _)| RAIL_NODE_TAGS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        })
        .collect()
}

/// The `railway` values of a line of rails (not a platform or a point): the rows of [`crate::osmkind::Kind::Railway`].
const RAILWAYS: [&str; 6] = [
    "rail",
    "light_rail",
    "narrow_gauge",
    "abandoned",
    "disused",
    "razed",
];

/// The `waterway` values that are kept: the water lines that are wide or steady enough to be a dip in a road.
const WATERWAYS: [&str; 3] = ["stream", "river", "canal"];

/// A way with a `highway` tag, or a stream, river or canal, and the positions of its nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct OsmWay {
    /// The OSM way id.
    pub id: i64,
    /// The tags that the classification reads (`highway`, `tracktype`, `surface`, `smoothness`, `service`, `sac_scale`, `trail_visibility`, `bridge`, `tunnel`, `area`, `waterway`, `junction`, `layer`, `foot`, `oneway`; a water way also its `width`).
    pub tags: BTreeMap<String, String>,
    /// Node ids in order.
    pub nodes: Vec<i64>,
    /// (latitude, longitude) of each node, in the order of `nodes`.
    pub points: Vec<(f64, f64)>,
}

/// The highway ways and the streams, rivers and canals that touch a window.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OsmWays {
    /// The highway ways and the water ways (streams, rivers, canals), each once, in id order.
    pub ways: Vec<OsmWay>,
    /// Highway or water ways that touch the window but miss nodes in all sources (an extract that cut
    /// them), and so were left out.
    pub skipped: usize,
}

/// The tags of a way kept for the road classification, if it is a highway or a stream, river or canal, and for a
/// water way its `width` as well ([`WATER_WAY_TAGS`]).
fn way_tags_of(tags: &BTreeMap<String, String>) -> Option<BTreeMap<String, String>> {
    let water = tags
        .get("waterway")
        .is_some_and(|value| WATERWAYS.contains(&value.as_str()));
    let wanted = water || tags.contains_key("highway");
    wanted.then(|| {
        tags.iter()
            .filter(|(key, _)| {
                WAY_TAGS.contains(&key.as_str())
                    || (water && WATER_WAY_TAGS.contains(&key.as_str()))
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    })
}

/// The highway ways of `data` that touch `window`, with the positions of their nodes, and the streams, rivers and
/// canals.
///
/// A way is kept if one of its nodes lies in the window; its other nodes may lie outside, so that a road can be
/// clipped at the map's edge afterwards. The ways come in id order. Ways that miss nodes in `data` (an extract cut
/// them) or have fewer than two are counted in [`OsmWays::skipped`].
#[must_use]
pub fn ways_from(data: &OsmData, window: GeoWindow) -> OsmWays {
    let inside = |lat: f64, lon: f64| {
        lat >= window.south && lat <= window.north && lon >= window.west && lon <= window.east
    };
    let mut result = OsmWays::default();
    for way in data.ways.values() {
        let Some(tags) = way_tags_of(&way.tags) else {
            continue;
        };
        let touches_window = way
            .nodes
            .iter()
            .any(|id| data.nodes.get(id).is_some_and(|n| inside(n.lat, n.lon)));
        if !touches_window {
            continue;
        }
        let points: Option<Vec<Point>> = way
            .nodes
            .iter()
            .map(|id| data.nodes.get(id).map(|n| (n.lat, n.lon)))
            .collect();
        match points {
            Some(points) if points.len() >= 2 => result.ways.push(OsmWay {
                id: way.id,
                tags,
                nodes: way.nodes.clone(),
                points,
            }),
            _ => result.skipped += 1,
        }
    }
    result
}

/// The railway ways of `data` that touch `window`, with the positions of their nodes, in id order.
///
/// They are kept out of [`ways_from`] on purpose: everything that reads the ways of roads (the editor, the way edits,
/// the road graph) sees no railway while the rail stage is off. A way that also has a `highway` tag is a road and is not
/// listed. A way that misses nodes in `data` or has fewer than two is left out.
#[must_use]
pub fn rail_ways_from(data: &OsmData, window: GeoWindow) -> Vec<OsmWay> {
    let inside = |lat: f64, lon: f64| {
        lat >= window.south && lat <= window.north && lon >= window.west && lon <= window.east
    };
    let mut result = Vec::new();
    for way in data.ways.values() {
        let is_rail = way
            .tags
            .get("railway")
            .is_some_and(|value| RAILWAYS.contains(&value.as_str()))
            && !way.tags.contains_key("highway");
        if !is_rail {
            continue;
        }
        let points: Option<Vec<Point>> = way
            .nodes
            .iter()
            .map(|id| data.nodes.get(id).map(|n| (n.lat, n.lon)))
            .collect();
        let Some(points) = points.filter(|p| p.len() >= 2) else {
            continue;
        };
        if !points.iter().any(|&(lat, lon)| inside(lat, lon)) {
            continue;
        }
        let tags = way
            .tags
            .iter()
            .filter(|(key, _)| RAIL_WAY_TAGS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        result.push(OsmWay {
            id: way.id,
            tags,
            nodes: way.nodes.clone(),
            points,
        });
    }
    result
}

// --- water ways and water points ------------------------------------------------------------------------------------

/// The tags a water way keeps: the ones the water stage reads. Kept apart from [`WAY_TAGS`], so that the fingerprints
/// of edits on roads, the bridge water and the corridor step's members stay as they are while the water stage is off
/// (ruling F1). A water way of this set is not in [`ways_from`].
pub const WATERWAY_TAGS: [&str; 7] = [
    "waterway",
    "width",
    "intermittent",
    "seasonal",
    "tunnel",
    "bridge",
    "layer",
];

/// The tags a water point keeps: the ones that make a step of a waterway, and the height of a waterfall.
pub const WATER_NODE_TAGS: [&str; 3] = ["waterway", "ford", "height"];

/// An OpenStreetMap node that is a step of a waterway or a ford (see [`water_nodes_from`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OsmWaterNode {
    /// The OSM node id.
    pub id: i64,
    /// Latitude in degrees.
    pub lat: f64,
    /// Longitude in degrees.
    pub lon: f64,
    /// The tags of [`WATER_NODE_TAGS`] the node has.
    pub tags: BTreeMap<String, String>,
}

/// The nodes of `data` inside `window` that make a step of a waterway (a waterfall, a weir, a dam, a lock gate) or a
/// ford, in the order of their ids.
///
/// They are kept apart from everything the road stages read, like [`rail_nodes_from`]: the water stage reads them, and
/// no `ways_from` way does.
#[must_use]
pub fn water_nodes_from(data: &OsmData, window: GeoWindow) -> Vec<OsmWaterNode> {
    data.nodes
        .values()
        .filter(|n| {
            n.lat >= window.south
                && n.lat <= window.north
                && n.lon >= window.west
                && n.lon <= window.east
                && crate::features::WaterStep::of(&n.tags).is_some()
        })
        .map(|n| OsmWaterNode {
            id: n.id,
            lat: n.lat,
            lon: n.lon,
            tags: n
                .tags
                .iter()
                .filter(|(key, _)| WATER_NODE_TAGS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        })
        .collect()
}

/// The water ways of `data` that touch `window`, with the positions of their nodes, in id order.
///
/// A way is kept if [`crate::features::water_kind`] names its water, so a stream, a brook, a river, a canal, a ditch
/// and a drain, and it is no road. The set is wider than the streams, rivers and canals of [`ways_from`]: a ditch, a
/// drain and a brook are water lines the water stage digs and paints, and a way tagged `intermittent` or `seasonal` is
/// a creek. Like [`rail_ways_from`] they are kept out of [`ways_from`] on purpose, so that everything that reads the
/// ways of roads (the bridge water, the corridor members, the culvert pipes) sees what it saw before the water stage
/// existed. A way that misses nodes in `data` or has fewer than two is left out.
#[must_use]
pub fn water_ways_from(data: &OsmData, window: GeoWindow) -> Vec<OsmWay> {
    let inside = |lat: f64, lon: f64| {
        lat >= window.south && lat <= window.north && lon >= window.west && lon <= window.east
    };
    let mut result = Vec::new();
    for way in data.ways.values() {
        if crate::features::water_kind(&way.tags).is_none() {
            continue;
        }
        let points: Option<Vec<Point>> = way
            .nodes
            .iter()
            .map(|id| data.nodes.get(id).map(|n| (n.lat, n.lon)))
            .collect();
        let Some(points) = points.filter(|p| p.len() >= 2) else {
            continue;
        };
        if !points.iter().any(|&(lat, lon)| inside(lat, lon)) {
            continue;
        }
        let tags = way
            .tags
            .iter()
            .filter(|(key, _)| WATERWAY_TAGS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        result.push(OsmWay {
            id: way.id,
            tags,
            nodes: way.nodes.clone(),
            points,
        });
    }
    result
}

/// The `railway=platform` ways of `data` that touch `window` (a platform beside a track; the area of `public_transport=platform`
/// is not read), each with the positions of its nodes, in id order: what the platforms of stations and halts follow. Kept apart
/// from the other ways like [`rail_ways_from`]. A way that misses nodes in `data` or has fewer than two is left out.
#[must_use]
pub fn rail_platforms_from(data: &OsmData, window: GeoWindow) -> Vec<OsmWay> {
    let inside = |lat: f64, lon: f64| {
        lat >= window.south && lat <= window.north && lon >= window.west && lon <= window.east
    };
    let mut result = Vec::new();
    for way in data.ways.values() {
        if way.tags.get("railway").map(String::as_str) != Some("platform") {
            continue;
        }
        let points: Option<Vec<Point>> = way
            .nodes
            .iter()
            .map(|id| data.nodes.get(id).map(|n| (n.lat, n.lon)))
            .collect();
        let Some(points) = points.filter(|p| p.len() >= 2) else {
            continue;
        };
        if !points.iter().any(|&(lat, lon)| inside(lat, lon)) {
            continue;
        }
        result.push(OsmWay {
            id: way.id,
            tags: BTreeMap::from([("railway".to_string(), "platform".to_string())]),
            nodes: way.nodes.clone(),
            points,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_in_the_decoder_becomes_an_error() {
        // resume_unwind raises a panic without running the panic hook, like a panic inside a dependency
        let result: Result<OsmLand, _> =
            guarded(|| std::panic::resume_unwind(Box::new("decoder failure")));
        assert!(matches!(result, Err(OsmError::Malformed(_))), "{result:?}");
    }

    #[test]
    fn a_result_passes_through_the_guard() {
        assert_eq!(
            guarded(|| Ok(OsmLand::default())).unwrap(),
            OsmLand::default()
        );
    }
}
