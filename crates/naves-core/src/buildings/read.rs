// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The buildings of OpenStreetMap as rectangles: real size at their scaled place (design 6.3).

use std::collections::{BTreeMap, BTreeSet};

use naves_formats::osm::{MemberType, OsmData, Way};
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use super::group::OUTBUILDING_KINDS;
use super::look::named_by;
use super::models::has_castle_tag;
use super::{BuildingId, Purpose};
use crate::fill::in_rings;
use crate::flat::{LIMIT, Point, Rect, overlap_area, segment_distance, smallest_rect};
use crate::heightmap::MapGeo;
use crate::osm::{RawWay, assemble};
use crate::osmkind::ring_centroid;
use crate::project::Scale;

/// Smaller buildings, in real square metres, are left out.
const MIN_AREA_M2: f64 = 12.0;
/// A ring with less than this, in real square metres, has no area.
const NO_AREA_M2: f64 = 0.1;
/// Two buildings are one when they share this part of the smaller one.
const DOUBLE_SHARE: f64 = 0.6;
/// The values of `building` that are no house.
const NO_HOUSE: [&str; 6] = ["roof", "ruins", "carport", "service", "construction", "no"];
/// The tags of a building that is left out as a double which the one that stays takes over where it says nothing
/// itself (for `building`, nothing but `yes`): what decides the role and the category. `building` comes first.
const HANDED_OVER: [&str; 11] = [
    "building",
    "amenity",
    "castle_type",
    "craft",
    "historic",
    "name",
    "office",
    "railway",
    "ruins",
    "shop",
    "tourism",
];
/// The tags of these that an outbuilding does not take: they would make a landmark of it.
const NOT_FOR_OUTBUILDINGS: [&str; 5] =
    ["amenity", "castle_type", "historic", "railway", "tourism"];
/// A double hands its tags over only if it has at least this part of the area of the one that stays: a small thing
/// drawn inside a building says nothing about the whole of it.
const HAND_OVER_SHARE: f64 = 0.6;
/// The keys that say what is inside a building.
const INSIDE_KEYS: [&str; 5] = ["shop", "office", "amenity", "tourism", "craft"];
/// An area inside a building is at most this much larger than it, for the rounding of equal outlines.
const INSIDE_SLACK: f64 = 1.01;
/// The most corners of a land use ring that is checked for crossing itself.
const CHECKED_POINTS: usize = 2000;
/// Farmed land reaches this far, in real metres: a large building alone is a barn only there.
const FARMED_M: f64 = 100.0;
/// A building this near to a forest, in real metres, stands in it: a clearing is cut out of the area.
const FOREST_M: f64 = 30.0;
/// So many buildings near one are looked at, which bounds the work on data made to overlap.
const MOST_NEAR: usize = 256;

/// How an element is read.
#[derive(Clone, Copy)]
struct Limits {
    /// The most members of a relation, and
    members: usize,
    /// the most node references of its ways. Above either the element counts as broken: the checks of a ring and
    /// the joining of ways would take too long. A way of OpenStreetMap holds at most 2000.
    nodes: usize,
    /// Whether a relation with an outer way that is not there is broken, not just without that ring.
    whole: bool,
    /// Whether a ring that crosses or touches itself is no ring. The check is quadratic for a long one.
    simple: bool,
}

const BUILDING_LIMITS: Limits = Limits {
    members: 500,
    nodes: 2000,
    whole: true,
    simple: true,
};
/// A land use area is only asked what it holds: a pinched or torn one still says that for the rest of it.
const LANDUSE_LIMITS: Limits = Limits {
    members: 5000,
    nodes: 100_000,
    whole: false,
    simple: false,
};

/// The land use around a building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landuse {
    /// `landuse=farmyard`.
    Farmyard,
    /// `landuse=industrial`.
    Industrial,
    /// `landuse=commercial`.
    Commercial,
    /// `landuse=retail`.
    Retail,
    /// `landuse=residential`.
    Residential,
}

impl Landuse {
    fn of(value: &str) -> Option<Landuse> {
        match value {
            "farmyard" => Some(Self::Farmyard),
            "industrial" => Some(Self::Industrial),
            "commercial" => Some(Self::Commercial),
            "retail" => Some(Self::Retail),
            "residential" => Some(Self::Residential),
            _ => None,
        }
    }
}

/// The tags of an element.
pub(super) type Tags = BTreeMap<String, String>;

/// What lies around a building beside its land use, as OpenStreetMap has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setting {
    /// It stands in a forest (`landuse=forest`, `natural=wood`) or at most 30 m from one.
    pub forest: bool,
    /// It stands on a camp site (`tourism=camp_site`, `caravan_site`, `leisure=summer_camp`).
    pub camp: bool,
    /// `landuse=farmland` or `farmyard` is at most 100 m away.
    pub farmed: bool,
    /// What the areas that hold it are of the things there are models for, in order: `landuse=quarry`, `power=plant`.
    pub purposes: Vec<Purpose>,
}

/// One building of OpenStreetMap: its real size at its scaled place.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    /// The element it comes from.
    pub id: BuildingId,
    /// The smallest rectangle around its outline, shrunk evenly to its area. The centre is in map metres, the half
    /// sides are in real metres.
    pub rect: Rect,
    /// The long side of the smallest rectangle around the outline, in real metres: longer than that of `rect` where
    /// the outline does not fill it.
    pub long_m: f64,
    /// The real area in square metres, without its courtyards.
    pub area_m2: f64,
    /// The tags of the element, with those a double of it handed over.
    pub tags: BTreeMap<String, String>,
    /// The smallest land use area that holds the centre.
    pub around: Option<Landuse>,
    /// Which `landuse=farmyard` area holds the centre, numbered in the order the areas are read (ways by number, then
    /// relations); None outside a farmyard. Of several, the smallest holds it, as for [`Site::around`]. The dwelling of
    /// a farm is chosen per farm (design 6.5), the one of every other group per farmyard area.
    pub farmyard: Option<usize>,
    /// What else lies around it.
    pub setting: Setting,
    /// The tags of the nodes and areas with `shop`, `office`, `amenity`, `tourism` or `craft` in the outline:
    /// nodes, then ways, then relations, each by id.
    pub inside: Vec<BTreeMap<String, String>>,
}

/// The buildings that are no [`Site`], by reason. An element counts once, for the first reason in the order
/// `broken`, `outside`, `kind`, `small`, `double`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SkippedSites {
    /// Under 12 m².
    pub small: usize,
    /// A roof, a carport, a ruin that was no castle and the like.
    pub kind: usize,
    /// No ring without crossings and with an area can be made of it.
    pub broken: usize,
    /// The centre is not on the map.
    pub outside: usize,
    /// The same building as another one.
    pub double: usize,
}

/// What [`read_sites`] found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReadSites {
    /// The buildings, by id.
    pub sites: Vec<Site>,
    /// What is none.
    pub skipped: SkippedSites,
}

/// The outer ring of an area and its holes, in map metres, no ring closed by a repeated point.
struct Outline {
    /// The outer ring first.
    rings: Vec<Vec<Point>>,
    /// The area in map square metres, without the holes.
    area: f64,
}

/// A building while it is read.
struct Found {
    site: Site,
    outline: Outline,
}

/// The buildings of `osm` that lie on the map of `frame`.
///
/// An area is a building when it is a closed way or a multipolygon relation with `building`. Of a relation with
/// several outer rings the largest is the building.
#[must_use]
pub fn read_sites(osm: &OsmData, frame: &MapGeo, scale: &Scale) -> ReadSites {
    let mut skipped = SkippedSites::default();
    let found = buildings(osm, frame, scale.horizontal, &mut skipped);
    let mut found = without_doubles(found, scale.horizontal, &mut skipped);
    find_around(osm, frame, &mut found);
    find_setting(osm, frame, scale.horizontal, &mut found);
    find_inside(osm, frame, &mut found);
    ReadSites {
        sites: found.into_iter().map(|f| f.site).collect(),
        skipped,
    }
}

/// The elements that are areas, ways first, each in id order, with their tags.
fn areas(osm: &OsmData) -> impl Iterator<Item = (BuildingId, &BTreeMap<String, String>)> {
    let ways = osm
        .ways
        .iter()
        .map(|(&id, way)| (BuildingId::Way(id), &way.tags));
    let relations = osm
        .relations
        .iter()
        .filter(|(_, r)| r.tags.get("type").is_some_and(|t| t == "multipolygon"))
        .map(|(&id, r)| (BuildingId::Relation(id), &r.tags));
    ways.chain(relations)
}

/// The polygons of an element, each with its area; None when it has none.
fn outlines(osm: &OsmData, frame: &MapGeo, id: BuildingId, limits: Limits) -> Option<Vec<Outline>> {
    let mut parts: Vec<(&Way, bool)> = Vec::new();
    match id {
        BuildingId::Way(id) => parts.push((osm.ways.get(&id)?, false)),
        BuildingId::Relation(id) => {
            let members = &osm.relations.get(&id)?.members;
            if members.len() > limits.members {
                return None;
            }
            for member in members.iter().filter(|m| m.kind == MemberType::Way) {
                let inner = member.role == "inner";
                match osm.ways.get(&member.id) {
                    Some(way) => parts.push((way, inner)),
                    // Without an outer way the building is not what the data says. Without an inner one it is,
                    // but for a courtyard: that one is ignored.
                    None if limits.whole && !inner => return None,
                    None => {}
                }
            }
        }
    }
    let count = parts.iter().map(|(w, _)| w.nodes.len()).sum::<usize>();
    if count > limits.nodes {
        return None;
    }
    let mut nodes = BTreeMap::new();
    let ways: Vec<RawWay> = parts
        .into_iter()
        .map(|(way, inner)| {
            for id in &way.nodes {
                if let Some(node) = osm.nodes.get(id) {
                    nodes.insert(*id, (node.lat, node.lon));
                }
            }
            RawWay {
                nodes: way.nodes.clone(),
                inner,
            }
        })
        .collect();
    let found: Vec<Outline> = assemble(&ways, &nodes)
        .polygons
        .into_iter()
        .filter_map(|(outer, holes)| {
            let (outer, mut area) = map_ring(frame, &outer, limits.simple)?;
            let mut rings = vec![outer];
            let holes = holes
                .iter()
                .filter_map(|h| map_ring(frame, h, limits.simple));
            for (hole, of_hole) in holes {
                area -= of_hole;
                rings.push(hole);
            }
            (area > 0.0).then_some(Outline { rings, area })
        })
        .collect();
    (!found.is_empty()).then_some(found)
}

/// A closed ring of (lat, lon) as map points without the repeated one, and its area; None when it has a point
/// that is nowhere, under three corners, no area, or, with `simple`, crosses itself.
fn map_ring(frame: &MapGeo, ring: &[(f64, f64)], simple: bool) -> Option<(Vec<Point>, f64)> {
    let mut points = Vec::with_capacity(ring.len());
    for &(lat, lon) in ring {
        if !(lat.abs() <= 90.0 && lon.abs() <= 180.0) {
            return None;
        }
        let (x, y) = frame.to_map(lat, lon).ok()?;
        if !(x.abs() <= LIMIT && y.abs() <= LIMIT) {
            return None;
        }
        points.push((x, y));
    }
    points.dedup();
    let (_, area) = ring_centroid(&points)?;
    points.pop();
    let good = points.len() >= 3 && area > 0.0 && !(simple && crosses_itself(&points));
    good.then_some((points, area))
}

/// Whether two sides of the ring that are no neighbours meet.
fn crosses_itself(ring: &[Point]) -> bool {
    let n = ring.len();
    let mut sides: Vec<(usize, Point, Point)> = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .enumerate()
        .map(|(i, (&a, &b))| (i, a, b))
        .collect();
    // from west to east, so that only sides whose shadows overlap are compared
    sides.sort_by(|a, b| a.1.0.min(a.2.0).total_cmp(&b.1.0.min(b.2.0)));
    sides.iter().enumerate().any(|(at, &(i, a, b))| {
        let east = a.0.max(b.0);
        sides
            .iter()
            .skip(at + 1)
            .take_while(|(_, c, d)| c.0.min(d.0) <= east)
            .any(|&(j, c, d)| {
                let apart = i.abs_diff(j);
                apart != 1 && apart != n - 1 && meet(a, b, c, d)
            })
    })
}

/// Whether the segments `a`-`b` and `c`-`d` cross or touch.
fn meet(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |o: Point, p: Point, q: Point| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
    // for a point on the line of a segment: whether it is between the ends
    let between = |p: Point, q: Point, at: Point| {
        at.0 >= p.0.min(q.0) && at.0 <= p.0.max(q.0) && at.1 >= p.1.min(q.1) && at.1 <= p.1.max(q.1)
    };
    let (c_side, d_side) = (side(a, b, c), side(a, b, d));
    let (a_side, b_side) = (side(c, d, a), side(c, d, b));
    if c_side * d_side < 0.0 && a_side * b_side < 0.0 {
        return true;
    }
    [
        (c_side, a, b, c),
        (d_side, a, b, d),
        (a_side, c, d, a),
        (b_side, c, d, b),
    ]
    .into_iter()
    .any(|(off, p, q, at)| off.abs() <= 0.0 && between(p, q, at))
}

/// The buildings, by id, with those left out that have no ring, are not on the map, are no house or are too small.
fn buildings(
    osm: &OsmData,
    frame: &MapGeo,
    horizontal: f64,
    skipped: &mut SkippedSites,
) -> Vec<Found> {
    let size = frame.map_size_m();
    let square = horizontal * horizontal;
    let mut found = Vec::new();
    for (id, tags) in areas(osm) {
        let Some(building) = tags.get("building") else {
            continue;
        };
        let largest = outlines(osm, frame, id, BUILDING_LIMITS)
            .and_then(|all| all.into_iter().max_by(|a, b| a.area.total_cmp(&b.area)));
        let Some((outline, boxed)) = largest
            .filter(|o| o.area / square >= NO_AREA_M2)
            .and_then(|o| smallest_rect(o.rings.first()?).map(|r| (o, r)))
        else {
            skipped.broken += 1;
            continue;
        };
        let on_map = |v: f64| (0.0..=size).contains(&v);
        if !(on_map(boxed.centre.0) && on_map(boxed.centre.1)) {
            skipped.outside += 1;
            continue;
        }
        // a ruin of a castle is read
        if NO_HOUSE.contains(&building.as_str()) && !(building == "ruins" && has_castle_tag(tags)) {
            skipped.kind += 1;
            continue;
        }
        let area_m2 = outline.area / square;
        if area_m2 < MIN_AREA_M2 {
            skipped.small += 1;
            continue;
        }
        let shrink = (outline.area / (4.0 * boxed.half.0 * boxed.half.1)).sqrt() / horizontal;
        let rect = Rect {
            half: (boxed.half.0 * shrink, boxed.half.1 * shrink),
            ..boxed
        };
        let long_m = 2.0 * boxed.half.0.max(boxed.half.1) / horizontal;
        found.push(Found {
            site: Site {
                id,
                rect,
                long_m,
                area_m2,
                tags: tags.clone(),
                around: None,
                farmyard: None,
                setting: Setting::default(),
                inside: Vec::new(),
            },
            outline,
        });
    }
    found
}

pub(super) fn envelope(points: &[Point]) -> AABB<[f64; 2]> {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for p in points {
        low = [low[0].min(p.0), low[1].min(p.1)];
        high = [high[0].max(p.0), high[1].max(p.1)];
    }
    AABB::from_corners(low, high)
}

pub(super) fn boxed<T>(points: &[Point], data: T) -> GeomWithData<Rectangle<[f64; 2]>, T> {
    let envelope = envelope(points);
    GeomWithData::new(
        Rectangle::from_corners(envelope.lower(), envelope.upper()),
        data,
    )
}

/// Takes out every building that is the same as a larger one, or as one of its size with a lower id, and hands
/// its telling tags to the one that stays. Two are the same when their rectangles say so, judged with the real sizes
/// at the real places (at a small scale the outlines of real neighbours overlap on the map), and the smaller one
/// also stands in the outline of the other: the rectangle of an L reaches over the house in its nook.
fn without_doubles(
    mut found: Vec<Found>,
    horizontal: f64,
    skipped: &mut SkippedSites,
) -> Vec<Found> {
    let real: Vec<Rect> = found
        .iter()
        .map(|f| Rect {
            centre: (
                f.site.rect.centre.0 / horizontal,
                f.site.rect.centre.1 / horizontal,
            ),
            ..f.site.rect
        })
        .collect();
    // the largest first; areas are equal to the square decimetre
    let area = |i: usize| {
        found
            .get(i)
            .map_or(0.0, |f| (f.site.area_m2 * 100.0).round())
    };
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_by(|&a, &b| area(b).total_cmp(&area(a)).then(a.cmp(&b)));
    let mut kept: RTree<GeomWithData<Rectangle<[f64; 2]>, usize>> = RTree::new();
    let mut stays = vec![false; found.len()];
    // (the one that goes, the one it is the same as), the larger ones first
    let mut doubles = Vec::new();
    for i in order {
        let (Some(rect), Some(f)) = (real.get(i), found.get(i)) else {
            continue;
        };
        let corners = rect.corners();
        // a point of the outline itself, in map metres: the same at any scale
        let inner = inner_point(&f.outline.rings);
        let same = kept
            .locate_in_envelope_intersecting(envelope(&corners))
            .take(MOST_NEAR)
            .map(|near| near.data)
            .find(|&j| {
                let (Some(other), Some(larger)) = (real.get(j), found.get(j)) else {
                    return false;
                };
                (other.contains(rect.centre) || rect.contains(other.centre))
                    && overlap_area(rect, other) >= DOUBLE_SHARE * area_of(rect).min(area_of(other))
                    && inner.is_some_and(|p| in_rings(&larger.outline.rings, p.0, p.1))
            });
        if let Some(j) = same {
            skipped.double += 1;
            doubles.push((i, j));
        } else {
            kept.insert(boxed(&corners, i));
            if let Some(stay) = stays.get_mut(i) {
                *stay = true;
            }
        }
    }
    for (gone, stays) in doubles {
        let Some((tags, area)) = found
            .get(gone)
            .map(|f| (f.site.tags.clone(), f.site.area_m2))
        else {
            continue;
        };
        if let Some(f) = found.get_mut(stays)
            && area >= HAND_OVER_SHARE * f.site.area_m2
        {
            hand_over(&tags, &mut f.site.tags);
        }
    }
    found
        .into_iter()
        .zip(stays)
        .filter_map(|(f, stays)| stays.then_some(f))
        .collect()
}

/// Gives `to` the telling tags of `from` that it lacks.
fn hand_over(from: &BTreeMap<String, String>, to: &mut BTreeMap<String, String>) {
    for key in HANDED_OVER {
        let outbuilding = to
            .get("building")
            .is_some_and(|v| OUTBUILDING_KINDS.contains(&v.as_str()));
        if outbuilding && NOT_FOR_OUTBUILDINGS.contains(&key) {
            continue;
        }
        let lacks = to.get(key).is_none_or(|v| key == "building" && v == "yes");
        if lacks && let Some(value) = from.get(key) {
            to.insert(key.to_string(), value.clone());
        }
    }
}

/// The centroid of the outer ring where that is in the outline, holes excepted; else, as for a U or a house round a
/// courtyard, the middle of the widest stretch of the outline on the line west to east through it.
fn inner_point(rings: &[Vec<Point>]) -> Option<Point> {
    let outer = rings.first()?;
    let closed: Vec<Point> = outer.iter().chain(outer.first()).copied().collect();
    let (centre, _) = ring_centroid(&closed)?;
    if in_rings(rings, centre.0, centre.1) {
        return Some(centre);
    }
    let y = centre.1;
    let mut crossings: Vec<f64> = rings
        .iter()
        .flat_map(|ring| ring.iter().zip(ring.iter().cycle().skip(1)))
        .filter(|(a, b)| (a.1 > y) != (b.1 > y))
        .map(|(a, b)| (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0)
        .collect();
    crossings.sort_by(f64::total_cmp);
    crossings
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[west, east]| (west, east))
        .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
        .map(|(west, east)| (f64::midpoint(west, east), y))
}

fn area_of(rect: &Rect) -> f64 {
    4.0 * rect.half.0 * rect.half.1
}

/// The size a land use area counts with when the smallest is asked for, in map square metres: its own, but that of
/// its bounding box where its outer ring crosses or touches itself, as the halves of a figure eight cancel each other
/// in its area. A ring too long to check, which no way of OpenStreetMap is, counts with its box too.
fn rank(outline: &Outline) -> f64 {
    let Some(outer) = outline.rings.first() else {
        return outline.area;
    };
    if outer.len() <= CHECKED_POINTS && !crosses_itself(outer) {
        return outline.area;
    }
    let around = envelope(outer);
    let (low, high) = (around.lower(), around.upper());
    (high[0] - low[0]) * (high[1] - low[1])
}

/// Sets [`Site::around`] and [`Site::farmyard`]: the land use areas, the smallest first, take the centres they hold.
fn find_around(osm: &OsmData, frame: &MapGeo, found: &mut [Found]) {
    let mut farmyards = 0_usize;
    let mut uses: Vec<(f64, Landuse, Outline, Option<usize>)> = Vec::new();
    for (id, tags) in areas(osm) {
        let Some(landuse) = tags.get("landuse").and_then(|v| Landuse::of(v)) else {
            continue;
        };
        // the number a farmyard is known by: the order the areas are read in, whatever their size
        let number = if landuse == Landuse::Farmyard {
            let number = farmyards;
            farmyards = farmyards.saturating_add(1);
            Some(number)
        } else {
            None
        };
        uses.extend(
            outlines(osm, frame, id, LANDUSE_LIMITS)
                .unwrap_or_default()
                .into_iter()
                .map(|outline| (rank(&outline), landuse, outline, number)),
        );
    }
    // stable: equal areas stay in the order of their ids
    uses.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut free = RTree::bulk_load(
        found
            .iter()
            .enumerate()
            .map(|(i, f)| GeomWithData::new([f.site.rect.centre.0, f.site.rect.centre.1], i))
            .collect(),
    );
    for (_, landuse, outline, number) in uses {
        let Some(outer) = outline.rings.first() else {
            continue;
        };
        let held: Vec<GeomWithData<[f64; 2], usize>> = free
            .locate_in_envelope(envelope(outer))
            .filter(|p| in_rings(&outline.rings, p.geom()[0], p.geom()[1]))
            .copied()
            .collect();
        for point in held {
            free.remove(&point);
            if let Some(f) = found.get_mut(point.data) {
                f.site.around = Some(landuse);
                f.site.farmyard = number;
            }
        }
    }
}

/// Whether the tags of an area are those of a forest, of a camp site and of farmed land.
fn setting_of(tags: &Tags) -> (bool, bool, bool) {
    let value = |key: &str| tags.get(key).map_or("", String::as_str);
    (
        value("landuse") == "forest" || value("natural") == "wood",
        matches!(value("tourism"), "camp_site" | "caravan_site")
            || value("leisure") == "summer_camp",
        matches!(value("landuse"), "farmland" | "farmyard"),
    )
}

/// The distance from `p` to the nearest side of `rings`.
fn to_edge(rings: &[Vec<Point>], p: Point) -> f64 {
    rings
        .iter()
        .flat_map(|ring| ring.iter().zip(ring.iter().cycle().skip(1)))
        .map(|(&a, &b)| segment_distance(p, a, b))
        .fold(f64::INFINITY, f64::min)
}

/// Sets [`Site::setting`].
fn find_setting(osm: &OsmData, frame: &MapGeo, horizontal: f64, found: &mut [Found]) {
    let tree = RTree::bulk_load(
        found
            .iter()
            .enumerate()
            .map(|(i, f)| GeomWithData::new([f.site.rect.centre.0, f.site.rect.centre.1], i))
            .collect(),
    );
    for (id, tags) in areas(osm) {
        // what a building says of itself it does not say of its neighbours
        if tags.contains_key("building") {
            continue;
        }
        let (forest, camp, farmed) = setting_of(tags);
        let purposes = named_by(tags);
        if !(forest || camp || farmed) && purposes.is_empty() {
            continue;
        }
        let reach_of = |is: bool, real_m: f64| if is { real_m * horizontal } else { 0.0 };
        let forest_reach = reach_of(forest, FOREST_M);
        let farmed_reach = reach_of(farmed, FARMED_M);
        let reach = forest_reach.max(farmed_reach);
        for outline in outlines(osm, frame, id, LANDUSE_LIMITS).unwrap_or_default() {
            let Some(outer) = outline.rings.first() else {
                continue;
            };
            let bounds = envelope(outer);
            let (low, high) = (bounds.lower(), bounds.upper());
            let grown = AABB::from_corners(
                [low[0] - reach, low[1] - reach],
                [high[0] + reach, high[1] + reach],
            );
            for point in tree.locate_in_envelope(grown) {
                let at = (point.geom()[0], point.geom()[1]);
                let Some(f) = found.get_mut(point.data) else {
                    continue;
                };
                let setting = &mut f.site.setting;
                let holds = in_rings(&outline.rings, at.0, at.1);
                if holds {
                    setting.camp |= camp;
                    setting.purposes.extend(&purposes);
                }
                let asked = forest && !setting.forest || farmed && !setting.farmed;
                if asked {
                    let away = if holds {
                        0.0
                    } else {
                        to_edge(&outline.rings, at)
                    };
                    setting.forest |= forest && away <= forest_reach;
                    setting.farmed |= farmed && away <= farmed_reach;
                }
            }
        }
    }
    for f in found {
        f.site.setting.purposes.sort_unstable();
        f.site.setting.purposes.dedup();
    }
}

/// Sets [`Site::inside`].
fn find_inside(osm: &OsmData, frame: &MapGeo, found: &mut [Found]) {
    let tree = RTree::bulk_load(
        found
            .iter()
            .enumerate()
            .filter_map(|(i, f)| Some(boxed(f.outline.rings.first()?, i)))
            .collect(),
    );
    let sites: BTreeSet<BuildingId> = found.iter().map(|f| f.site.id).collect();
    let says_something =
        |tags: &BTreeMap<String, String>| INSIDE_KEYS.iter().any(|k| tags.contains_key(*k));
    let mut put = |at: Point, area: f64, tags: &BTreeMap<String, String>| {
        let point = AABB::from_point([at.0, at.1]);
        for near in tree.locate_in_envelope_intersecting(point).take(MOST_NEAR) {
            if let Some(f) = found.get_mut(near.data)
                && area <= f.outline.area * INSIDE_SLACK
                && in_rings(&f.outline.rings, at.0, at.1)
            {
                f.site.inside.push(tags.clone());
            }
        }
    };
    for node in osm.nodes.values().filter(|n| says_something(&n.tags)) {
        if let Ok(at) = frame.to_map(node.lat, node.lon) {
            put(at, 0.0, &node.tags);
        }
    }
    // an area that is a building of its own is not inside another one
    for (id, tags) in areas(osm).filter(|(id, tags)| says_something(tags) && !sites.contains(id)) {
        for outline in outlines(osm, frame, id, BUILDING_LIMITS).unwrap_or_default() {
            let Some(outer) = outline.rings.first() else {
                continue;
            };
            let closed: Vec<Point> = outer.iter().chain(outer.first()).copied().collect();
            if let Some((centre, _)) = ring_centroid(&closed) {
                put(centre, outline.area, tags);
            }
        }
    }
}
