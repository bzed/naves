// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Road and path features in map coordinates, made from OSM ways.
//!
//! A feature is one stretch of a way that lies on the map. A way that leaves the map is cut where it
//! crosses a line [`CLIP_INSET_M`] inside the edge, so that no road piece can reach past the map; the cut
//! ends get nodes with negative ids, which later steps read as "this road goes on outside, put no end cap
//! here".
//!
//! The classification is the table of the roads plan: what OSM calls a road becomes a family of vanilla
//! road pieces or a footpath. A grade of `hiking` or `mountain_hiking` makes a path a footpath, but leaves a
//! `highway=track` and every road above it what their other tags make them: in the Alps a forest road that
//! belongs to a marked trail carries the grade too. A demanding grade is a trail of its own, and
//! `alpine_hiking` and harder, like a bad `trail_visibility`, leaves no trace at all.
//!
//! A `highway=pedestrian` line is a street (the family of `residential`), so that a lane where only people walk is
//! built, joined and taken for a street beside the houses like a residential one; its `surface` tag decides its
//! paving as it does for any road. Tagged `area=yes` it is no line but paved ground, which the `lot` stage shapes
//! as it shapes a car park ([`crate::lot::LotKind`]) and [`classify`] leaves to it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::catalog::{Family, RoadLook};
use crate::corridor::{MAX_BED_M, WaterClass};
use crate::edits::ElementId;
use crate::heightmap::MapGeo;
use crate::lot::{LotArea, line_in_lots};
use crate::lot::{Paving, paving};
use crate::osm::{OsmWaterNode, OsmWay, OsmWays};
use crate::rail::{STANDARD_GAUGE_MM, TRACKBED_PATH_M};
use crate::water::{MAX_STEP_M, WaterArea, WaterAreaKind};

mod streets;

pub use streets::{
    JOINED_ROAD_M, JOINED_ROAD_TIMES, LINK_WAYS_MAX, painted_bridges, streets_over_bridges,
};

/// How far inside the map's edge ways are cut, in metres: half the longest straight piece (12.5 m)
/// and a little more.
pub const CLIP_INSET_M: f64 = 13.0;

/// Where a feature comes from (spec 5.2). `Osm` and `User` are produced so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// Read from OpenStreetMap.
    Osm,
    /// Drawn by the user.
    User,
    /// Proposed by an AI assistant.
    Ai,
}

/// The one-way direction of a road, relative to the order of its points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Oneway {
    /// Two-way (or not known to be one-way).
    #[default]
    No,
    /// One-way from the first point to the last.
    Forward,
    /// One-way from the last point to the first.
    Backward,
}

impl Oneway {
    /// The direction relative to the reversed point order.
    #[must_use]
    pub fn reversed(self) -> Self {
        match self {
            Self::No => Self::No,
            Self::Forward => Self::Backward,
            Self::Backward => Self::Forward,
        }
    }
}

/// The direction of a way from its tags: `oneway=yes|true|1` forward, `-1|reverse` backward, `no|false|0|reversible|
/// alternating` none; without a known value a roundabout, a circular junction and a motorway (or its link) are
/// forward.
fn oneway_of(tags: &BTreeMap<String, String>) -> Oneway {
    let get = |key: &str| tags.get(key).map(String::as_str);
    match get("oneway") {
        Some("yes" | "true" | "1") => Oneway::Forward,
        Some("-1" | "reverse") => Oneway::Backward,
        Some("no" | "false" | "0" | "reversible" | "alternating") => Oneway::No,
        _ if matches!(get("junction"), Some("roundabout" | "circular"))
            || matches!(get("highway"), Some("motorway" | "motorway_link")) =>
        {
            Oneway::Forward
        }
        _ => Oneway::No,
    }
}

/// What a feature is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FeatureKind {
    /// A road that gets road pieces.
    Road {
        /// The set of pieces.
        family: Family,
        /// Whether a vehicle should be able to drive it. A track that OSM calls very bad is physically a
        /// road but only has to be walkable.
        drivable: bool,
        /// A bridge (`bridge=*` other than `no`).
        bridge: bool,
        /// A tunnel (`tunnel=*` other than `no`).
        tunnel: bool,
        /// Part of a roundabout (`junction=roundabout` or `junction=circular`).
        #[serde(default)]
        roundabout: bool,
        /// The `layer` tag, clamped to -5 to 5; 0 when absent or not a number.
        #[serde(default)]
        layer: i8,
        /// Tagged `foot=use_sidepath`: a road that says its pedestrians use a path beside it.
        #[serde(default)]
        use_sidepath: bool,
        /// The `oneway` tag (or the default of a roundabout or a motorway), relative to the order of the points.
        #[serde(default)]
        oneway: Oneway,
        /// Whether the way's `surface` tag names a paved or an unpaved surface; `None` when it has none or an
        /// unknown one. It never changes the family.
        #[serde(default)]
        paving: Option<Paving>,
        /// Tagged `naves:keep=yes` (a hand-made road): the later network steps keep its line as drawn.
        #[serde(default)]
        held: bool,
        /// Tagged `naves:plan=yes`: road planning may improve the road although it is held.
        #[serde(default)]
        plan: bool,
        /// `false` when tagged `naves:earthwork=no`: the ground is not shaped to this road (default true).
        #[serde(default = "earthwork_default")]
        earthwork: bool,
        /// Tagged `highway=*_link`: the ramp or slip road of the class it is held as.
        #[serde(default)]
        link: bool,
        /// Tagged `highway=unclassified`: held as the tertiary family, but no tertiary road (see
        /// [`crate::rail::has_barriers`]).
        #[serde(default)]
        unclassified: bool,
        /// A town street made small (see [`small_streets`]): held as the tertiary family, but it ranks below a real
        /// tertiary road, has no barriers at a level crossing and paves car parks as a town street.
        #[serde(default)]
        small_street: bool,
        /// Which set of pieces the road is laid with. It says nothing about the family, the rank or the barriers.
        #[serde(default)]
        look: RoadLook,
        /// Tagged `highway=service`: a service road, which the corridor step may cut out where it lies in a railway's bed
        /// (see [`crate::corridor::droppable_stretch`]).
        #[serde(default)]
        service: bool,
    },
    /// A footpath, painted on the ground and never given road pieces.
    Path {
        /// Width of the painted trace in metres.
        width_m: f64,
        /// A street of a lot: `service=driveway` or `service=parking_aisle`.
        #[serde(default)]
        street: bool,
        /// The trackbed of an abandoned railway (see [`FeatureKind::Rail::trackbed_only`]): made by the rail stage,
        /// so that it is dropped with the stage off.
        #[serde(default)]
        trackbed: bool,
        /// Whether the way's own `surface` tag names a paved or an unpaved surface; `None` when it has none or an
        /// unknown one, like [`FeatureKind::Road::paving`]. A paved footpath through a village or a town is painted as
        /// paving there, not as brown earth (see [`crate::surface::SurfaceClass::Tarmac`]).
        #[serde(default)]
        paving: Option<Paving>,
    },
    /// A line of rails (`railway=rail|light_rail|narrow_gauge|abandoned|disused|razed`). Made only by
    /// [`rail_features`], which the build calls only with the rail stage on.
    Rail {
        /// The set of pieces: [`Family::Rail`] or [`Family::RailSmall`] (a narrow gauge line, or a `gauge` under
        /// [`STANDARD_GAUGE_MM`]).
        set: Family,
        /// An abandoned, disused or razed line: only the trackbed is shaped and painted, no pieces are placed.
        trackbed_only: bool,
        /// A bridge (`bridge=*` other than `no`).
        bridge: bool,
        /// A tunnel (`tunnel=*` other than `no`).
        tunnel: bool,
        /// The `service` tag as it is (`siding`, `yard`, `spur`, `crossover` or anything else), if there is one.
        service: Option<String>,
        /// The `layer` tag, clamped to -5 to 5; 0 when absent or not a number.
        layer: i8,
        /// The number of tracks (`tracks=*`): 1 when absent or not a number from 1 to 8.
        tracks: u8,
    },
    /// A waterway: a river, a stream or a creek ([`WaterClass`], spec 5.4). Made only by [`water_features`], which
    /// the build calls only with the water stage on.
    Waterway {
        /// The channel of the line: its bed, its depth and its banks, and what it gives way to in a corridor
        /// ([`crate::corridor::Channel::of`]).
        class: WaterClass,
        /// The `width` tag exactly as it is read, in metres; `None` where there is none or it is no number. Never the
        /// width of the class: [`crate::corridor::Channel::of`] is where a width becomes a bed.
        width_m: Option<f64>,
        /// `tunnel=culvert`: the line runs on under a road, with no water and no bed at the surface (spec 5.6).
        culvert: bool,
        /// `tunnel=*` other than `no`: the line is in a tunnel, so nothing of it is at the surface.
        tunnel: bool,
        /// `intermittent=yes` or `seasonal=yes`: the line carries water part of the year, and a creek is drawn dry
        /// where its bed is too steep for water (spec 5.5).
        intermittent: bool,
    },
    /// A point where the surface of a waterway may drop, or where a road fords it (spec 5.4, 5.6). Made only by
    /// [`water_features`].
    WaterPoint {
        /// What the point is.
        kind: WaterStep,
        /// A waterfall's `height` in metres, if the tag is a number above zero and at most [`MAX_STEP_M`]; `None`
        /// otherwise, and for every other step.
        height_m: Option<f64>,
    },
}

/// One stretch of a road or path on the map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    /// Stable identity: `osm/way/<id>/<part>`, or `user/way/<n>/<part>` for a way drawn by the user; a way that leaves the map and comes back has several parts.
    pub id: String,
    /// The OSM way this comes from, or the OSM node for a [`FeatureKind::WaterPoint`].
    pub way_id: i64,
    /// Where it comes from.
    pub source: Source,
    /// Road or path.
    pub kind: FeatureKind,
    /// Positions in map metres (x east, y north, origin south-west).
    pub points: Vec<(f64, f64)>,
    /// Node id of each point; ends cut at the map's edge have negative ids. Same length as `points`.
    pub nodes: Vec<i64>,
}

/// The switch of rule 1 of the buildings design (6.6), the small streets: see [`small_streets`]. Off until the maintainer
/// has seen it in the game.
pub const SMALL_STREETS_ENABLED: bool = false;

/// Makes the town streets small (buildings design 6.6 rule 1): the [`Family::City`] roads (10 m; `residential`,
/// `living_street`, `pedestrian` and `service`) become [`Family::Asf3`] (7 m, the narrowest paved family), so that houses fit beside
/// them. Bridges and roundabouts too. A road with `naves:keep=yes` stays. A street made small is marked as
/// `small_street`: it has the width of the 7 m family and counts as a town street otherwise (rank, level crossings, car
/// parks). [`classify`] is not changed: the editor sees the classes of OpenStreetMap, and the build
/// calls this where its switch is on. The colour is not decided here: which roads are grey depends on the villages and
/// towns (see [`crate::buildings::network::grey_roads`]).
pub fn small_streets(features: &mut [Feature]) {
    for feature in features {
        if let FeatureKind::Road {
            family: family @ Family::City,
            held: false,
            small_street,
            ..
        } = &mut feature.kind
        {
            *family = Family::Asf3;
            *small_street = true;
        }
    }
}

/// The serde default of `earthwork` of a road: on.
fn earthwork_default() -> bool {
    true
}

fn flagged(tags: &BTreeMap<String, String>, key: &str) -> bool {
    tags.get(key).is_some_and(|v| v != "no")
}

/// Road width of a driveway or parking aisle and of a footpath, and of a demanding mountain trail.
const DRIVEWAY_M: f64 = 3.0;
const FOOTPATH_M: f64 = 1.6;
const MOUNTAIN_TRAIL_M: f64 = 1.0;

/// What a way with these tags is, if it leaves a trace on the ground.
///
/// `motor_vehicle=no` and `access=*` do not count: they say what is allowed in the real world, and a
/// forestry road in a national park is still physically a road.
#[must_use]
pub fn classify(tags: &BTreeMap<String, String>) -> Option<FeatureKind> {
    let get = |key: &str| tags.get(key).map(String::as_str);
    let Some(highway) = get("highway") else {
        return classify_rail(tags);
    };
    if matches!(
        highway,
        "construction" | "proposed" | "raceway" | "platform" | "abandoned" | "razed"
    ) || get("area") == Some("yes")
    {
        return None;
    }
    // no trace on the ground
    if matches!(
        get("sac_scale"),
        Some("alpine_hiking" | "demanding_alpine_hiking" | "difficult_alpine_hiking")
    ) || matches!(get("trail_visibility"), Some("bad" | "horrible" | "no"))
    {
        return None;
    }
    // A grade of `hiking` or `mountain_hiking` makes a footpath of a path, and nothing of a track or of a road above
    // it: in the Alps mappers put the grade of a marked trail on the forest roads that belong to it, which are still
    // the roads their own tags make them (#135). A demanding grade and a bad `trail_visibility` are about the ground
    // itself and hold for every way.
    let flat = matches!(
        highway,
        "path" | "footway" | "cycleway" | "bridleway" | "steps"
    );
    match get("sac_scale") {
        Some("hiking" | "mountain_hiking") if flat => {
            return Some(FeatureKind::Path {
                width_m: FOOTPATH_M,
                street: false,
                trackbed: false,
                paving: get("surface").and_then(paving),
            });
        }
        Some("demanding_mountain_hiking") => {
            return Some(FeatureKind::Path {
                width_m: MOUNTAIN_TRAIL_M,
                street: false,
                trackbed: false,
                paving: get("surface").and_then(paving),
            });
        }
        _ => {}
    }
    let road = |family, drivable| {
        Some(FeatureKind::Road {
            family,
            drivable,
            bridge: flagged(tags, "bridge"),
            tunnel: flagged(tags, "tunnel"),
            roundabout: matches!(get("junction"), Some("roundabout" | "circular")),
            layer: get("layer")
                .and_then(|v| v.trim().parse::<i8>().ok())
                .map_or(0, |v| v.clamp(-5, 5)),
            use_sidepath: get("foot") == Some("use_sidepath"),
            oneway: oneway_of(tags),
            paving: get("surface").and_then(paving),
            held: get("naves:keep") == Some("yes"),
            plan: get("naves:plan") == Some("yes"),
            earthwork: get("naves:earthwork") != Some("no"),
            link: highway.ends_with("_link"),
            unclassified: highway == "unclassified",
            small_street: false,
            look: RoadLook::Own,
            service: highway == "service",
        })
    };
    match highway {
        "motorway" | "motorway_link" | "trunk" | "trunk_link" | "primary" | "primary_link" => {
            road(Family::Asf1, true)
        }
        "secondary" | "secondary_link" => road(Family::Asf2, true),
        "tertiary" | "tertiary_link" | "unclassified" => road(Family::Asf3, true),
        "residential" | "living_street" | "pedestrian" => road(Family::City, true),
        "service" => match get("service") {
            Some("driveway" | "parking_aisle") => Some(FeatureKind::Path {
                width_m: DRIVEWAY_M,
                street: true,
                trackbed: false,
                paving: get("surface").and_then(paving),
            }),
            _ => road(Family::City, true),
        },
        "track" => classify_track(tags, road),
        "path" | "footway" | "cycleway" | "bridleway" | "steps" => {
            Some(FeatureKind::Path {
                width_m: FOOTPATH_M,
                street: false,
                trackbed: false,
                paving: get("surface").and_then(paving),
            })
        }
        _ => None,
    }
}

/// The line of rails a way with a `railway` tag and no `highway` tag is, if it is one.
///
/// The small set is for `narrow_gauge` and for a `gauge` below [`STANDARD_GAUGE_MM`] (the first number of a list such as
/// `1000;1435`; junk keeps the normal set). `usage` and `service` do not change the set; the choice of the small set for a
/// spur with tight curves is made by the fit, not here.
fn classify_rail(tags: &BTreeMap<String, String>) -> Option<FeatureKind> {
    let get = |key: &str| tags.get(key).map(String::as_str);
    let value = get("railway")?;
    if !matches!(
        value,
        "rail" | "light_rail" | "narrow_gauge" | "abandoned" | "disused" | "razed"
    ) {
        return None;
    }
    let narrow_gauge = get("gauge")
        .and_then(|g| g.split(';').next())
        .and_then(|g| g.trim().parse::<f64>().ok())
        .is_some_and(|mm| mm > 0.0 && mm < STANDARD_GAUGE_MM);
    let small = value == "narrow_gauge" || narrow_gauge;
    Some(FeatureKind::Rail {
        set: if small {
            Family::RailSmall
        } else {
            Family::Rail
        },
        trackbed_only: matches!(value, "abandoned" | "disused" | "razed"),
        bridge: flagged(tags, "bridge"),
        tunnel: flagged(tags, "tunnel"),
        service: get("service").map(str::to_string),
        layer: get("layer")
            .and_then(|v| v.trim().parse::<i8>().ok())
            .map_or(0, |v| v.clamp(-5, 5)),
        tracks: get("tracks")
            .and_then(|v| v.trim().parse::<u8>().ok())
            .filter(|n| (1..=8).contains(n))
            .unwrap_or(1),
    })
}

fn classify_track(
    tags: &BTreeMap<String, String>,
    road: impl Fn(Family, bool) -> Option<FeatureKind>,
) -> Option<FeatureKind> {
    let get = |key: &str| tags.get(key).map(String::as_str);
    if matches!(
        get("smoothness"),
        Some("horrible" | "very_horrible" | "impassable")
    ) {
        return road(Family::Mud, false);
    }
    match get("tracktype") {
        Some("grade1" | "grade2") => road(Family::Grav, true),
        Some("grade3") => road(Family::Mud, true),
        Some("grade4" | "grade5") => road(Family::Mud, false),
        _ => match get("surface") {
            Some("asphalt" | "paved" | "concrete" | "gravel" | "fine_gravel" | "compacted") => {
                road(Family::Grav, true)
            }
            _ => road(Family::Mud, true),
        },
    }
}

/// The part of the segment `p` to `q` inside the square `[lo, hi]²` as parameters `(t0, t1)`
/// (Liang–Barsky), or `None` if it lies outside.
pub(crate) fn clip_segment(p: (f64, f64), q: (f64, f64), lo: f64, hi: f64) -> Option<(f64, f64)> {
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (direction, room) in [
        (-dx, p.0 - lo),
        (dx, hi - p.0),
        (-dy, p.1 - lo),
        (dy, hi - p.1),
    ] {
        if direction.abs() < 1e-12 {
            if room < 0.0 {
                return None;
            }
        } else {
            let t = room / direction;
            if direction < 0.0 {
                if t > t1 {
                    return None;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return None;
                }
                t1 = t1.min(t);
            }
        }
    }
    Some((t0, t1))
}

/// The point `t` of the way from `p` to `q`.
pub(crate) fn lerp(p: (f64, f64), q: (f64, f64), t: f64) -> (f64, f64) {
    (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t)
}

/// A run of a polyline: its points and their node ids.
type Run = (Vec<(f64, f64)>, Vec<i64>);

/// Cut ends a way can have: an OSM way has at most 2000 nodes, so at most two cuts per segment.
const CUTS_PER_WAY: i64 = 4096;

/// The id of the `index`-th cut end of the way `way`: `-(way * 4096 + index + 1)`. It depends on nothing
/// but the way and the place on it, it is negative so that it cannot be an OSM node id, and no two cut ends
/// of any ways share it. `None` if the way id is not positive or the id does not fit.
fn cut_id(way: i64, index: i64) -> Option<i64> {
    if way <= 0 || !(0..CUTS_PER_WAY).contains(&index) {
        return None;
    }
    way.checked_mul(CUTS_PER_WAY)?
        .checked_add(index)?
        .checked_add(1)?
        .checked_neg()
}

/// The runs of a polyline that lie inside the square `[lo, hi]²`, as points and node ids. The cut ends take
/// their ids from [`cut_id`] in the order they are made along `way`; `None` if one cannot get an id.
fn clip_polyline(
    points: &[(f64, f64)],
    nodes: &[i64],
    lo: f64,
    hi: f64,
    way: i64,
) -> Option<Vec<Run>> {
    let mut runs: Vec<Run> = Vec::new();
    // the last run ends exactly at the end of the previous segment
    let mut open = false;
    let mut made = 0_i64;
    let mut cut = || {
        let id = cut_id(way, made);
        made = made.saturating_add(1);
        id
    };
    let segments = points
        .iter()
        .zip(points.iter().skip(1))
        .zip(nodes.iter().zip(nodes.iter().skip(1)));
    for ((&p, &q), (&a, &b)) in segments {
        let Some((t0, t1)) = clip_segment(p, q, lo, hi) else {
            open = false;
            continue;
        };
        if t1 - t0 < 1e-9 {
            // touches the square in a single point
            open = false;
            continue;
        }
        if !(open && t0 <= 0.0) {
            let (start, id) = if t0 <= 0.0 {
                (p, a)
            } else {
                (lerp(p, q, t0), cut()?)
            };
            runs.push((vec![start], vec![id]));
        }
        let (end, id) = if t1 >= 1.0 {
            (q, b)
        } else {
            (lerp(p, q, t1), cut()?)
        };
        if let Some((run_points, run_nodes)) = runs.last_mut() {
            run_points.push(end);
            run_nodes.push(id);
        }
        open = t1 >= 1.0;
    }
    Some(runs)
}

/// The parts of `way` that lie in `[lo, hi]²` in map metres, or `None` if a position cannot be projected or
/// is not a number, or a cut end cannot get an id.
fn clipped_runs(way: &OsmWay, frame: &MapGeo, lo: f64, hi: f64) -> Option<Vec<Run>> {
    let points: Vec<(f64, f64)> = way
        .points
        .iter()
        .map(|&(lat, lon)| frame.to_map(lat, lon))
        .collect::<Result<_, _>>()
        .ok()?;
    if points.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return None;
    }
    clip_polyline(&points, &way.nodes, lo, hi, way.id)
}

/// [`road_features_beside`] on a map without lots.
#[must_use]
pub fn road_features(ways: &OsmWays, frame: &MapGeo, map_size_m: f64) -> Vec<Feature> {
    road_features_beside(ways, frame, map_size_m, &[])
}

/// The roads and paths of `ways` that lie on the map, in map coordinates, in way id order.
///
/// `map_size_m` is the side of the square map. Ways are cut [`CLIP_INSET_M`] inside its edge; the cut ends
/// get negative node ids that depend only on the way and the place on it (`-(way * 4096 + n + 1)` for the
/// `n`-th cut of the way), so that adding or removing other ways does not change them. A way that cannot be
/// projected, or that needs a cut end and has no positive id or one that is too large, is left out.
///
/// The kind is that of [`classify`], but a driveway or a parking aisle that carries a road over a bridge
/// ([`streets_over_bridges`]) is a service road and no path. `lots` are the lots of the map: what lies in one of them is
/// no road.
#[must_use]
pub fn road_features_beside(
    ways: &OsmWays,
    frame: &MapGeo,
    map_size_m: f64,
    lots: &[LotArea],
) -> Vec<Feature> {
    let in_lot = |way: &OsmWay| {
        let points: Result<Vec<(f64, f64)>, _> = way
            .points
            .iter()
            .map(|&(lat, lon)| frame.to_map(lat, lon))
            .collect();
        points.is_ok_and(|points| line_in_lots(&points, lots))
    };
    let over_bridges = streets_over_bridges(&ways.ways, &in_lot);
    features_of_ways(&ways.ways, frame, map_size_m, |way| {
        let kind = if over_bridges.contains(&way.id) {
            // a service road like any other
            let mut tags = way.tags.clone();
            tags.remove("service");
            classify(&tags)
        } else {
            classify(&way.tags)
        };
        // the ways of roads never are lines of rails: railways are kept apart ([`crate::osm::rail_ways_from`])
        kind.filter(|kind| !matches!(kind, FeatureKind::Rail { .. }))
    })
}

/// The railways of `rails` that lie on the map ([`crate::osm::rail_ways_from`]), in map coordinates, in way id order,
/// cut at the map's edge like [`road_features`] cuts roads.
///
/// A line of rails is a [`FeatureKind::Rail`] with the id `osm/way/<id>/<part>`. An abandoned, disused or razed line gets,
/// besides, a [`FeatureKind::Path`] of [`TRACKBED_PATH_M`] with `trackbed: true` on the same line and the id
/// `osm/way/<id>/<part>/trackbed`, except on a bridge (`bridge=*`: no bridge is built for a trackbed, so there is no path
/// over the gap, see `rail_bridge_not_built`). The build calls this only with the rail stage on.
#[must_use]
pub fn rail_features(rails: &[OsmWay], frame: &MapGeo, map_size_m: f64) -> Vec<Feature> {
    let lines = features_of_ways(rails, frame, map_size_m, |way| classify_rail(&way.tags));
    let mut features = Vec::with_capacity(lines.len());
    for line in lines {
        let trackbed = matches!(
            line.kind,
            FeatureKind::Rail {
                trackbed_only: true,
                bridge: false,
                ..
            }
        )
        .then(|| Feature {
            id: format!("{}/trackbed", line.id),
            kind: FeatureKind::Path {
                width_m: TRACKBED_PATH_M,
                street: false,
                trackbed: true,
                paving: None,
            },
            ..line.clone()
        });
        features.push(line);
        features.extend(trackbed);
    }
    features
}

/// The features of the ways whose kind `kind_of` tells, cut at the map's edge, in way id order.
fn features_of_ways(
    ways: &[OsmWay],
    frame: &MapGeo,
    map_size_m: f64,
    kind_of: impl Fn(&OsmWay) -> Option<FeatureKind>,
) -> Vec<Feature> {
    let (lo, hi) = (CLIP_INSET_M, map_size_m - CLIP_INSET_M);
    if hi <= lo {
        return Vec::new();
    }
    let mut features = Vec::new();
    // in way id order whatever the order of the input, so that the ids of the cut ends are reproducible
    let mut ordered: Vec<_> = ways.iter().collect();
    ordered.sort_by_key(|w| w.id);
    for way in ordered {
        let Some(kind) = kind_of(way) else {
            continue;
        };
        let Some(runs) = clipped_runs(way, frame, lo, hi) else {
            continue;
        };
        let (source, prefix) = match ElementId::from_raw(way.id) {
            Some(ElementId::User(n)) => (Source::User, format!("user/way/{n}")),
            _ => (Source::Osm, format!("osm/way/{}", way.id)),
        };
        for (part, (points, nodes)) in runs.into_iter().enumerate() {
            let id = format!("{prefix}/{part}");
            features.push(Feature {
                id,
                way_id: way.id,
                source,
                kind: kind.clone(),
                points,
                nodes,
            });
        }
    }
    features
}

/// The streams, rivers and canals of `ways` that lie on the map, in map metres, by way id and along each way.
///
/// A way is a water line if `waterway` is `stream`, `river` or `canal`, it has no `highway` tag (such a way is a
/// road) and it is not a tunnel (`tunnel=*` other than `no`, a culvert: the water is not at the surface). The
/// lines are cut at the map as [`road_features`] cuts roads, so a way that leaves the map and comes back gives
/// several lines. `map_size_m` is the side of the square map.
///
/// Ditches and drains are not in this set: road planning crosses a stream only as often as the drawn line does,
/// and a ditch is a shallow cut that a road crosses anywhere (see [`bridge_water_lines`] for the wider set).
#[must_use]
pub fn water_lines(ways: &OsmWays, frame: &MapGeo, map_size_m: f64) -> Vec<Vec<(f64, f64)>> {
    water_lines_of(ways, frame, map_size_m, |kind| {
        !matches!(kind, WaterKind::Ditch | WaterKind::Drain)
    })
    .into_iter()
    .map(|line| line.points)
    .collect()
}

/// What kind of water a [`WaterLine`] is: its `waterway` tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaterKind {
    /// `waterway=stream`.
    Stream,
    /// `waterway=brook`: a small stream, of the class of a stream (spec 5.4).
    Brook,
    /// `waterway=river`.
    River,
    /// `waterway=canal`.
    Canal,
    /// `waterway=ditch`.
    Ditch,
    /// `waterway=drain`.
    Drain,
}

impl WaterKind {
    /// The `waterway` tag value of this kind: `stream`, `brook`, `river`, `canal`, `ditch` or `drain`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            WaterKind::Stream => "stream",
            WaterKind::Brook => "brook",
            WaterKind::River => "river",
            WaterKind::Canal => "canal",
            WaterKind::Ditch => "ditch",
            WaterKind::Drain => "drain",
        }
    }

    /// The width a line of this kind has without a readable `width` tag, in metres.
    fn default_width(self) -> f64 {
        match self {
            WaterKind::River => 10.0,
            WaterKind::Canal => 6.0,
            WaterKind::Stream | WaterKind::Brook | WaterKind::Ditch | WaterKind::Drain => 2.0,
        }
    }
}

/// A water line under a bridge or a dip: where it runs, what it is and how wide.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterLine {
    /// The OpenStreetMap way it comes from.
    pub way: i64,
    /// The line in map metres, in order along the way it comes from.
    pub points: Vec<(f64, f64)>,
    /// What the `waterway` tag says.
    pub kind: WaterKind,
    /// The `width` tag read as metres, if it reads as metres: a number, with or without a trailing `m`.
    pub width_m: Option<f64>,
    /// Tagged `intermittent=yes` or `seasonal=yes`: the line carries water only part of the year, so it is a creek in
    /// the corridor ([`crate::corridor::WaterClass::Creek`]), with a creek's narrower and shallower bank.
    pub intermittent: bool,
}

impl WaterLine {
    /// The corridor class of the line ([`water_class`]); `in_river_area` says whether it lies in an area of a river.
    #[must_use]
    pub fn class(&self, in_river_area: bool) -> WaterClass {
        water_class(self.kind, self.intermittent, in_river_area)
    }

    /// The width in metres: [`WaterLine::width_m`] if it is a finite number above zero, else the width of the line's
    /// kind (a stream, a ditch and a drain 2 m, a canal 6 m, a river 10 m).
    #[must_use]
    pub fn width(&self) -> f64 {
        self.width_m
            .filter(|width| width.is_finite() && *width > 0.0)
            .unwrap_or_else(|| self.kind.default_width())
    }
}

/// The streams, rivers, canals, ditches and drains of `ways` that lie on the map: the water under a bridge or
/// a dip, with each line's kind and width.
///
/// The ways and the cutting are those of [`water_lines`], and the lines come in the same order; this set is wider
/// in that it takes ditches and drains too. A dip over one of them is reported rather than filled, and a bridge
/// over one gets a model over the crossing (spec 2026-12-05).
///
/// The ways a build reads hold no ditches or drains (`WATERWAYS` of [`crate::osm`] keeps streams, rivers and canals),
/// so in a build there are none in this set either.
#[must_use]
pub fn bridge_water_lines(ways: &OsmWays, frame: &MapGeo, map_size_m: f64) -> Vec<WaterLine> {
    water_lines_of(ways, frame, map_size_m, |_| true)
}

/// The water lines of `ways` of the kinds `keep` takes, in map metres, by way id and along each way.
///
/// The one filter and cutting behind [`water_lines`] and [`bridge_water_lines`]: a way with a `highway` tag is
/// that road, and a tunnel (a culvert above all) has no water at the surface.
fn water_lines_of(
    ways: &OsmWays,
    frame: &MapGeo,
    map_size_m: f64,
    keep: fn(WaterKind) -> bool,
) -> Vec<WaterLine> {
    let (lo, hi) = (CLIP_INSET_M, map_size_m - CLIP_INSET_M);
    if hi <= lo {
        return Vec::new();
    }
    let mut ordered: Vec<(WaterKind, &OsmWay)> = ways
        .ways
        .iter()
        .filter(|w| !w.tags.contains_key("highway") && !flagged(&w.tags, "tunnel"))
        .filter_map(|w| water_kind(&w.tags).map(|kind| (kind, w)))
        .filter(|(kind, _)| keep(*kind))
        .collect();
    ordered.sort_by_key(|(_, w)| w.id);
    let mut lines = Vec::new();
    for (kind, way) in ordered {
        let width_m = width_of(&way.tags);
        let Some(runs) = clipped_runs(way, frame, lo, hi) else {
            continue;
        };
        for (points, _) in runs {
            lines.push(WaterLine {
                way: way.id,
                points,
                kind,
                width_m,
                intermittent: is_intermittent(&way.tags),
            });
        }
    }
    lines
}

/// What the `waterway` tag of a way says, if it names one of the six kinds of water line.
///
/// A way that is a road is that road, whatever else it is tagged: it carries no waterway of its own, so `None`.
#[must_use]
pub fn water_kind(tags: &BTreeMap<String, String>) -> Option<WaterKind> {
    if tags.contains_key("highway") {
        return None;
    }
    match tags.get("waterway").map(String::as_str) {
        Some("stream") => Some(WaterKind::Stream),
        Some("brook") => Some(WaterKind::Brook),
        Some("river") => Some(WaterKind::River),
        Some("canal") => Some(WaterKind::Canal),
        Some("ditch") => Some(WaterKind::Ditch),
        Some("drain") => Some(WaterKind::Drain),
        _ => None,
    }
}

/// Whether a water line carries water only part of the year: tagged `intermittent=yes` or `seasonal=yes`.
#[must_use]
pub fn is_intermittent(tags: &BTreeMap<String, String>) -> bool {
    ["intermittent", "seasonal"]
        .into_iter()
        .any(|key| tags.get(key).is_some_and(|value| value != "no"))
}

/// The `width` tag of a way read as metres: a number (`4.5`), with a trailing `m` (`3m`) or a trailing ` m`
/// (`3 m`). Anything else is no width.
fn width_of(tags: &BTreeMap<String, String>) -> Option<f64> {
    metres_of(tags, "width")
}

/// The tag `key` read as metres, in the forms a `width` is written in: a number (`4.5`), with a trailing `m` (`3m`)
/// or a trailing ` m` (`3 m`). Anything else is no length.
fn metres_of(tags: &BTreeMap<String, String>, key: &str) -> Option<f64> {
    let raw = tags.get(key)?.trim();
    let number = raw.strip_suffix('m').unwrap_or(raw).trim_end();
    number.parse().ok()
}

/// The class of a waterway (spec 5.4): a river and a canal are rivers; a stream and a brook are streams, but one that
/// carries water part of the year, a ditch and a drain are creeks; and a waterway that lies in the area of a river
/// along **most of its length** is a river, whatever its own tag says (ruling F1, review finding I2).
///
/// This is the one class function of Náves: [`crate::water::WaterArea`] and the water stage read it, and so does the
/// corridor step, which knows of no river area.
#[must_use]
pub fn water_class(kind: WaterKind, intermittent: bool, in_river_area: bool) -> WaterClass {
    if in_river_area {
        return WaterClass::River;
    }
    match kind {
        WaterKind::River | WaterKind::Canal => WaterClass::River,
        WaterKind::Stream | WaterKind::Brook if !intermittent => WaterClass::Stream,
        WaterKind::Stream | WaterKind::Brook | WaterKind::Ditch | WaterKind::Drain => {
            WaterClass::Creek
        }
    }
}

/// A step of a waterway: a point where its surface may drop (spec 5.4), or where a road fords it (spec 5.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum WaterStep {
    /// `waterway=waterfall`.
    Waterfall,
    /// `waterway=weir`.
    Weir,
    /// `waterway=dam`.
    Dam,
    /// `waterway=lock_gate`.
    LockGate,
    /// `ford=*` other than `no`.
    Ford,
}

impl WaterStep {
    /// The step a node's tags make, if they make one.
    #[must_use]
    pub fn of(tags: &BTreeMap<String, String>) -> Option<WaterStep> {
        match tags.get("waterway").map(String::as_str) {
            Some("waterfall") => Some(WaterStep::Waterfall),
            Some("weir") => Some(WaterStep::Weir),
            Some("dam") => Some(WaterStep::Dam),
            Some("lock_gate") => Some(WaterStep::LockGate),
            _ => {
                let ford = tags.get("ford")?;
                (ford != "no").then_some(WaterStep::Ford)
            }
        }
    }

    /// The step in words, for a report.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            WaterStep::Waterfall => "waterfall",
            WaterStep::Weir => "weir",
            WaterStep::Dam => "dam",
            WaterStep::LockGate => "lock gate",
            WaterStep::Ford => "ford",
        }
    }

    /// The `height` of a waterfall in metres, if the tag is a number above zero and at most [`MAX_STEP_M`]: a higher
    /// step or no step at all is a broken tag, not a cliff, and the level solve takes the terrain's own step there
    /// instead (spec 5.4, ruling F15). A weir, a dam, a lock gate and a ford have no height of their own.
    #[must_use]
    pub fn waterfall_height(tags: &BTreeMap<String, String>) -> Option<f64> {
        if WaterStep::of(tags) != Some(WaterStep::Waterfall) {
            return None;
        }
        metres_of(tags, "height")
            .filter(|height| height.is_finite() && *height > 0.0 && *height <= MAX_STEP_M)
    }
}

/// An area of a river with the box of its outline, so that a line far from it costs one comparison and no geometry.
struct RiverArea<'a> {
    /// The area itself, for the ring test.
    area: &'a WaterArea,
    /// The lower corner of the box of its outline.
    lo: (f64, f64),
    /// The upper corner of the box of its outline.
    hi: (f64, f64),
}

impl<'a> RiverArea<'a> {
    /// The river area `area` and the box of its outline.
    fn of(area: &'a WaterArea) -> RiverArea<'a> {
        let (mut lo, mut hi) = (
            (f64::INFINITY, f64::INFINITY),
            (f64::NEG_INFINITY, f64::NEG_INFINITY),
        );
        for &(x, y) in &area.outline {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        RiverArea { area, lo, hi }
    }

    /// Whether `p` lies in the water of the area: the box first, since the ring test costs its vertices.
    fn holds(&self, p: (f64, f64)) -> bool {
        p.0 >= self.lo.0
            && p.0 <= self.hi.0
            && p.1 >= self.lo.1
            && p.1 <= self.hi.1
            && self.area.contains(p)
    }

    /// Whether the box of the segment from `a` to `b` meets the box of the area.
    fn meets(&self, a: (f64, f64), b: (f64, f64)) -> bool {
        a.0.min(b.0) <= self.hi.0
            && a.0.max(b.0) >= self.lo.0
            && a.1.min(b.1) <= self.hi.1
            && a.1.max(b.1) >= self.lo.1
    }

    /// The parameters along the segment from `a` to `b` where it crosses the outline or a hole, added to `cuts`.
    fn crossings(&self, a: (f64, f64), b: (f64, f64), cuts: &mut Vec<f64>) {
        let rings = std::iter::once(&self.area.outline).chain(self.area.holes.iter());
        for ring in rings {
            for pair in ring.windows(2) {
                let &[c, d] = pair else {
                    continue;
                };
                if let Some(t) = crossing(a, b, c, d) {
                    cuts.push(t);
                }
            }
        }
    }
}

/// Where the segment from `from` to `to` crosses the segment from `edge_from` to `edge_to`, as the parameter of the
/// crossing along `from`..`to`, for a crossing inside that segment. Two parallel segments, and a pair that only
/// touches at an end, give nothing: a part that ends on an outline is decided by its own midpoint.
pub(crate) fn crossing(
    from: (f64, f64),
    to: (f64, f64),
    edge_from: (f64, f64),
    edge_to: (f64, f64),
) -> Option<f64> {
    let along = (to.0 - from.0, to.1 - from.1);
    let edge = (edge_to.0 - edge_from.0, edge_to.1 - edge_from.1);
    let denom = along.0 * edge.1 - along.1 * edge.0;
    // parallel segments cross nowhere, and a nearly parallel pair is left to the midpoints of its parts
    if !denom.is_finite() || denom.abs() < 1e-12 {
        return None;
    }
    let (dx, dy) = (edge_from.0 - from.0, edge_from.1 - from.1);
    let cut = (dx * edge.1 - dy * edge.0) / denom;
    let on_edge = (dx * along.1 - dy * along.0) / denom;
    (cut > 0.0 && cut < 1.0 && (0.0..=1.0).contains(&on_edge)).then_some(cut)
}

/// The areas of rivers of a map, read once with the box of each: a line asks them whether it lies in the water and,
/// where it does, how wide the water is there.
pub(crate) struct RiverAreas<'a> {
    /// The areas of a river, boxed.
    rivers: Vec<RiverArea<'a>>,
}

impl<'a> RiverAreas<'a> {
    /// The areas of `areas` that are the areas of a river, each with the box of its outline.
    pub(crate) fn of(areas: &'a [WaterArea]) -> RiverAreas<'a> {
        RiverAreas {
            rivers: areas
                .iter()
                .filter(|area| area.kind == WaterAreaKind::RiverArea)
                .map(RiverArea::of)
                .collect(),
        }
    }

    /// Whether `p` lies in the water of any of the areas.
    pub(crate) fn holds(&self, p: (f64, f64)) -> bool {
        self.rivers.iter().any(|river| river.holds(p))
    }

    /// Whether more than half of the length of `points` lies inside the areas.
    pub(crate) fn mostly_inside(&self, points: &[(f64, f64)]) -> bool {
        mostly_inside(&self.rivers, points)
    }

    /// How wide the water of the areas is along the line `points`, in metres: the median of the cross-sections at
    /// several places along the line that lie inside it, capped at [`MAX_BED_M`] (review finding I4).
    ///
    /// Each cross-section is measured over the **union** of the areas, so that two areas side by side are one water and
    /// the seam between two areas in a line cuts no cross-section in two. A place where the line is not in the water
    /// gives no cross-section at all, and a line that lies in no water at any of its places gives `None`: the class's own
    /// bed is not silently the answer to a river the map drew wide.
    ///
    /// A line shorter than a [`CONNECTOR_SHARE`] of the width it finds cannot show which way the water runs, such as a
    /// connector of a few metres from bank to bank, whose cross-sections would run along the river: it takes the narrowest
    /// of the cross-sections through each place instead.
    pub(crate) fn width_along(&self, points: &[(f64, f64)]) -> Option<f64> {
        let width = self.median_width(points, |at, direction| self.width_across(at, direction))?;
        let length: f64 = points
            .windows(2)
            .map(|pair| match pair {
                &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
                _ => 0.0,
            })
            .sum();
        if length >= width * CONNECTOR_SHARE {
            return Some(width);
        }
        self.median_width(points, |at, _| self.narrowest(at))
    }

    /// The narrowest cross-section through `at`, over [`DIRECTIONS`] directions.
    fn narrowest(&self, at: (f64, f64)) -> Option<f64> {
        (0..DIRECTIONS)
            .filter_map(|k| {
                let angle = std::f64::consts::PI * f64::from(k) / f64::from(DIRECTIONS);
                self.width_across(at, (angle.cos(), angle.sin()))
            })
            .min_by(f64::total_cmp)
    }

    /// The median of the widths `across` reads at the [`CROSS_SECTIONS`] of `points` that lie in the water.
    fn median_width(
        &self,
        points: &[(f64, f64)],
        across: impl Fn((f64, f64), (f64, f64)) -> Option<f64>,
    ) -> Option<f64> {
        let mut widths: Vec<f64> = Vec::new();
        for share in CROSS_SECTIONS {
            let Some((at, direction)) = at_and_direction(points, share) else {
                continue;
            };
            if !self.holds(at) {
                continue;
            }
            if let Some(width) = across(at, direction) {
                widths.push(width);
            }
        }
        if widths.is_empty() {
            return None;
        }
        widths.sort_by(f64::total_cmp);
        let middle = widths.len() / 2;
        let width = if widths.len() % 2 == 1 {
            widths.get(middle).copied()
        } else {
            let (low, high) = (widths.get(middle - 1), widths.get(middle));
            match (low, high) {
                (Some(low), Some(high)) => Some(f64::midpoint(*low, *high)),
                _ => None,
            }
        }?;
        (width.is_finite() && width > 0.0).then(|| width.min(MAX_BED_M))
    }

    /// How wide the water of the areas is across the line at `at` that runs in `direction`, in metres.
    pub(crate) fn width_across(&self, at: (f64, f64), direction: (f64, f64)) -> Option<f64> {
        let across = (-direction.1, direction.0);
        let first = self.side(at, across)?;
        let second = self.side(at, (-across.0, -across.1))?;
        let width = first + second;
        (width.is_finite() && width > 0.0).then(|| width.min(MAX_BED_M))
    }

    /// How far the water of the areas reaches from `at` in `direction`, in metres: the far end of the run of water the
    /// place lies in, with the crossings of the areas' rings the only places it can end.
    fn side(&self, at: (f64, f64), direction: (f64, f64)) -> Option<f64> {
        let far = (at.0 + direction.0 * SEARCH_M, at.1 + direction.1 * SEARCH_M);
        if !far.0.is_finite() || !far.1.is_finite() {
            return None;
        }
        let mut cuts: Vec<f64> = vec![0.0, 1.0];
        for river in self.rivers.iter().filter(|river| river.meets(at, far)) {
            river.crossings(at, far, &mut cuts);
        }
        cuts.sort_by(f64::total_cmp);
        let mut ended: Option<f64> = None;
        for window in cuts.windows(2) {
            let &[from, to] = window else {
                continue;
            };
            if to <= from {
                continue;
            }
            let along = f64::midpoint(from, to);
            let here = (at.0 + (far.0 - at.0) * along, at.1 + (far.1 - at.1) * along);
            if self.holds(here) {
                ended = Some(to);
            } else {
                break;
            }
        }
        let length = ended? * SEARCH_M;
        (length.is_finite() && length > 0.0).then_some(length)
    }
}

/// The shares of a line at which the width of the water along it is read: enough places that one bad place — the corner
/// of a bend, where a cross-section runs off down the river — is outvoted by the others.
const CROSS_SECTIONS: [f64; 7] = [0.05, 0.2, 0.35, 0.5, 0.65, 0.8, 0.95];

/// The share of the width it reads below which a line is too short to say which way the water runs.
const CONNECTOR_SHARE: f64 = 0.25;

/// How many directions the narrowest cross-section through a place is looked for in, over half a turn.
const DIRECTIONS: u32 = 16;

/// How far a cross-section searches for the edge of the water, in metres: twice the widest bed the map builds, so that
/// no cross-section of a channel the map holds is cut short.
const SEARCH_M: f64 = 2.0 * MAX_BED_M;

/// The place at `share` of the length of the line `points` and the unit direction of the line there.
fn at_and_direction(points: &[(f64, f64)], share: f64) -> Option<((f64, f64), (f64, f64))> {
    let total: f64 = points
        .windows(2)
        .map(|pair| match pair {
            &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum();
    if !total.is_finite() || total <= 0.0 || !share.is_finite() {
        return points.first().map(|&p| (p, (1.0, 0.0)));
    }
    let want = share.clamp(0.0, 1.0) * total;
    let mut met = 0.0;
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length > 0.0 && met + length >= want {
            let t = ((want - met) / length).clamp(0.0, 1.0);
            let at = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            return Some((at, ((b.0 - a.0) / length, (b.1 - a.1) / length)));
        }
        met += length;
    }
    points.last().map(|&p| (p, (1.0, 0.0)))
}

/// Whether more than half of the length of `points` lies inside `rivers`.
///
/// Each segment is cut where it crosses an outline or a hole of a river area, and every part counts with its own
/// midpoint and its own length. A part that any of the areas holds counts once, so a line that spans two adjoining
/// river polygons is measured over both and an overlap of two areas is not counted twice. A line that only **ends**
/// in an area is outside it — a tributary ends on the centre line of its river — and so is a line that merely crosses
/// it (review finding I2).
fn mostly_inside(rivers: &[RiverArea<'_>], points: &[(f64, f64)]) -> bool {
    let (mut inside, mut total) = (0.0, 0.0);
    let mut cuts: Vec<f64> = Vec::new();
    for pair in points.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        total += length;
        if length <= 0.0 {
            continue;
        }
        cuts.clear();
        cuts.push(0.0);
        cuts.push(1.0);
        for river in rivers.iter().filter(|river| river.meets(a, b)) {
            river.crossings(a, b, &mut cuts);
        }
        cuts.sort_by(f64::total_cmp);
        for window in cuts.windows(2) {
            let &[from, to] = window else {
                continue;
            };
            if to <= from {
                continue;
            }
            let along = f64::midpoint(from, to);
            let at = (a.0 + (b.0 - a.0) * along, a.1 + (b.1 - a.1) * along);
            if rivers.iter().any(|river| river.holds(at)) {
                inside += length * (to - from);
            }
        }
    }
    total > 0.0 && inside / total > 0.5
}

/// The waterways and the water points of `ways` and `nodes` that lie on the map, in map metres.
///
/// A way is a waterway if its `waterway` tag names one of the six kinds and it is no road ([`water_kind`]). The lines
/// are cut at the map as [`road_features`] cuts roads, so a way that leaves the map and comes back gives several
/// lines, with the id `osm/way/<id>/<part>` (`user/way/<n>/<part>` for a way drawn by the user).
///
/// A node of [`crate::osm::water_nodes_from`] is a [`FeatureKind::WaterPoint`] with the id `osm/node/<id>`: its one
/// point is its place and its one node its id. A point cannot be cut, so a node outside the map, or within
/// [`CLIP_INSET_M`] of its edge where the lines are cut, is left out.
///
/// `areas` are the water areas of the map, in map metres: a waterway that lies in an area of a river along more than
/// half of its length is a [`WaterClass::River`], whatever its own tag says (spec 5.4, `mostly_inside`).
/// `map_size_m` is the side of the square map. The build calls this only with the water stage on.
#[must_use]
pub fn water_features(
    ways: &[OsmWay],
    nodes: &[OsmWaterNode],
    areas: &[WaterArea],
    frame: &MapGeo,
    map_size_m: f64,
) -> Vec<Feature> {
    let (lo, hi) = (CLIP_INSET_M, map_size_m - CLIP_INSET_M);
    if hi <= lo {
        return Vec::new();
    }
    // the areas of rivers with the box of each, read once: the share of every line is measured against them
    let rivers = RiverAreas::of(areas);
    let mut features = Vec::new();
    // in way id order whatever the order of the input, as the roads are read
    let mut ordered: Vec<&OsmWay> = ways.iter().collect();
    ordered.sort_by_key(|way| way.id);
    for way in ordered {
        let Some(kind) = water_kind(&way.tags) else {
            continue;
        };
        let Some(runs) = clipped_runs(way, frame, lo, hi) else {
            continue;
        };
        let (source, prefix) = match ElementId::from_raw(way.id) {
            Some(ElementId::User(n)) => (Source::User, format!("user/way/{n}")),
            _ => (Source::Osm, format!("osm/way/{}", way.id)),
        };
        let intermittent = is_intermittent(&way.tags);
        for (part, (points, nodes)) in runs.into_iter().enumerate() {
            // the areas of rivers carry a river along the run that is in them, whatever the line itself is tagged
            let in_river_area = rivers.mostly_inside(&points);
            features.push(Feature {
                id: format!("{prefix}/{part}"),
                way_id: way.id,
                source,
                kind: FeatureKind::Waterway {
                    class: water_class(kind, intermittent, in_river_area),
                    width_m: width_of(&way.tags),
                    culvert: way.tags.get("tunnel").map(String::as_str) == Some("culvert"),
                    tunnel: flagged(&way.tags, "tunnel"),
                    intermittent,
                },
                points,
                nodes,
            });
        }
    }
    for node in nodes {
        let Some(kind) = WaterStep::of(&node.tags) else {
            continue;
        };
        let Ok((x, y)) = frame.to_map(node.lat, node.lon) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() || !(lo..=hi).contains(&x) || !(lo..=hi).contains(&y) {
            continue;
        }
        features.push(Feature {
            id: format!("osm/node/{}", node.id),
            way_id: node.id,
            source: Source::Osm,
            kind: FeatureKind::WaterPoint {
                kind,
                height_m: WaterStep::waterfall_height(&node.tags),
            },
            points: vec![(x, y)],
            nodes: vec![node.id],
        });
    }
    features
}
