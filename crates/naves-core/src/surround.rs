// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The surroundings as built (design 9.2): the one description of what the build placed, and what has to be kept
//! free of vegetation around it.
//!
//! Vegetation never reads an OpenStreetMap road, rail or waterway line to decide where something is kept free; it
//! reads a [`Surroundings`], which each stage that builds lines or areas fills (roads, lots and rails now; water
//! when its stage is merged). The [`ExclusionMask`] answers "is this place free for a tree, for a bush" quickly.

mod earthwork;
mod follow;
mod mask;
mod power;
mod segments;

use std::collections::{BTreeMap, BTreeSet};

use naves_formats::osm::{MemberType, OsmData};

pub use earthwork::{Earthwork, GROUND_FROM_M, YOUNG_ONLY_FROM_M, earthwork_ground};
pub(crate) use follow::Course;
pub use follow::{
    FOLLOW_ANGLE_DEG, FOLLOW_GAP_M, FOLLOW_REAL_M, FOLLOW_SEARCH_M, Followed, FollowedLine,
    Followers, follow_line, follow_point,
};
pub use mask::ExclusionMask;
pub use power::power_surroundings;

use crate::catalog::{Family, PieceCatalog};
use crate::features::{Feature, FeatureKind};
use crate::fill::Form;
use crate::heightmap::MapGeo;
use crate::lot::{LotArea, Paving};
use crate::osm::OsmLand;
use crate::osmkind::{self, ElementRef, Kind};
use crate::profile::RoadStrip;
use crate::project::Scale;
use crate::roadnet::{Rails, RoadGraph, slot_stretch_ids, stretch_ways};
use crate::roadplace::{PlacedKind, PlacedNetwork, PlacedRoad};
use crate::surface::SurfaceClass;

/// What a built line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LineKind {
    /// A road.
    Road,
    /// A footpath.
    Path,
    /// A railway.
    Rail,
    /// A waterway.
    Water,
}

/// One line of the map: where OpenStreetMap draws it, and where the build put it.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltLine {
    /// The id of the feature or way it comes from.
    pub id: String,
    /// What it is.
    pub kind: LineKind,
    /// The OpenStreetMap line (after the user's way edits), in map metres.
    pub original: Vec<(f64, f64)>,
    /// The runs of the centre line as built; empty when nothing was built.
    pub built: Vec<Vec<(f64, f64)>>,
    /// Half the width of what was built, in map metres.
    pub half_width_m: f64,
    /// A road or track without a paved surface: its `surface` tag says so, or it has no such tag and is of a gravel
    /// or dirt family. Never set for a footpath, a railway or water.
    pub unpaved: bool,
    /// A main road: `motorway`, `trunk`, `primary` or `secondary`, the families [`Family::Asf1`] and
    /// [`Family::Asf2`]. Set by [`road_surroundings`] only; never for a path, a railway or water. Buildings keep
    /// further from it (buildings design 6.7).
    pub main: bool,
}

/// What is kept free of vegetation, by what it is (the rows of the table of design 9.2, rule 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeepKind {
    /// A road piece, junction, cap or an unplaced stretch.
    Road,
    /// A footpath.
    Path,
    /// A rail bed.
    RailBed,
    /// A water bank: a lake, a river area or a waterway.
    WaterBank,
    /// A lot (car park, camp site and the like).
    Lot,
    /// A building.
    Building,
    /// The 2 m in front of an entrance of a building that stands (its `fronts`): nothing grows there, and nothing is
    /// kept free beyond it.
    Entrance,
    /// The deck of a bridge.
    Deck,
    /// A placed model of `edits/objects.toml`.
    PlacedModel,
    /// `power=line`.
    PowerLine,
    /// `power=minor_line`.
    MinorPowerLine,
    /// An aerialway.
    Aerialway,
    /// A ski piste.
    Piste,
    /// `man_made=cutline`.
    Cutline,
    /// A runway, taxiway, apron or helipad.
    Aeroway,
    /// The foot of a power pole ([`power_surroundings`]).
    PowerPole,
    /// The outline of a forest object ([`crate::forestry::space::kept_free`]).
    ForestObject,
    /// What a forest object keeps open beyond its outline: the view of a hunting stand and the strip in front of
    /// the ladder of a feeding shack.
    StandView,
    /// The outline of a big rock ([`crate::rocks`]).
    Rock,
    /// The outline of a summit cross, a wayside cross or a shrine ([`crate::crosses`]).
    Cross,
}

/// The shape of something that is kept free.
#[derive(Debug, Clone, PartialEq)]
pub enum Outline {
    /// A line and the half width of what stands on it.
    Strip {
        /// The centre line, in map metres.
        line: Vec<(f64, f64)>,
        /// Half the width, in map metres.
        half_m: f64,
    },
    /// An area: the outer ring and the holes in it (rings need not repeat their first point).
    Ring {
        /// The outer ring.
        outer: Vec<(f64, f64)>,
        /// The holes.
        holes: Vec<Vec<(f64, f64)>>,
    },
}

/// One shape that is kept free, and by how much: the distances are map metres from its edge (a distance of 0 keeps
/// nothing free for that form).
#[derive(Debug, Clone, PartialEq)]
pub struct KeptShape {
    /// What it is.
    pub kind: KeepKind,
    /// Where it lies.
    pub outline: Outline,
    /// How far from the edge trees are kept.
    pub trees_m: f64,
    /// How far from the edge bushes are kept.
    pub bushes_m: f64,
    /// For a strip of a built power line: the air a tree's crown has to keep from the line, in map metres (see
    /// [`ExclusionMask::crown_blocked`]); `None` for everything else.
    pub crown_air_m: Option<f64>,
    /// The OpenStreetMap way the shape comes from (set for power lines and aerialways, whose scrub is named by it so
    /// that a change anywhere else does not rename it); `None` for the rest.
    pub way: Option<i64>,
}

/// The keep-free distance of design 9.2 rule 5 in map metres from the edge, for trees and for bushes. A cutline
/// keeps trees off half its width; 4 m is the default, a shape made from a `width` tag carries its own distance.
#[must_use]
pub fn keep_free_m(kind: KeepKind, form: Form) -> f64 {
    let (trees, bushes) = match kind {
        KeepKind::Road | KeepKind::Building => (3.0, 1.0),
        // a forest object's own shape brings its distances (forest objects design 5.5)
        KeepKind::Path | KeepKind::ForestObject | KeepKind::Rock => (1.0, 0.5),
        // what a cross of the crosses stage keeps free of its own (see `crate::crosses::KEEP_OFF_M`)
        KeepKind::Cross => (crate::crosses::KEEP_OFF_M, crate::crosses::KEEP_OFF_M),
        KeepKind::RailBed => (4.0, 4.0),
        KeepKind::WaterBank => (2.0, 0.5),
        KeepKind::Lot | KeepKind::PowerPole => (1.0, 1.0),
        KeepKind::Deck => (2.0, 2.0),
        KeepKind::PlacedModel => (2.0, 1.0),
        KeepKind::PowerLine => (15.0, 0.0),
        KeepKind::MinorPowerLine | KeepKind::Cutline => (4.0, 0.0),
        KeepKind::Aerialway => (10.0, 0.0),
        KeepKind::Piste => (15.0, 15.0),
        KeepKind::Aeroway => (10.0, 10.0),
        // the shape itself is what is kept open: any distance above 0 keeps its inside
        KeepKind::StandView => (0.01, 0.0),
        // the 2 m in front of a door: no plant in it, and no distance beyond it
        KeepKind::Entrance => (0.01, 0.01),
    };
    match form {
        Form::Tree => trees,
        Form::Bush => bushes,
    }
}

fn shape(kind: KeepKind, outline: Outline) -> KeptShape {
    KeptShape {
        kind,
        outline,
        trees_m: keep_free_m(kind, Form::Tree),
        bushes_m: keep_free_m(kind, Form::Bush),
        way: None,
        crown_air_m: None,
    }
}

fn strip(kind: KeepKind, line: Vec<(f64, f64)>, half_m: f64) -> KeptShape {
    shape(kind, Outline::Strip { line, half_m })
}

/// A strip of no width that comes from the OpenStreetMap way `way`.
fn way_strip(kind: KeepKind, line: Vec<(f64, f64)>, way: i64) -> KeptShape {
    KeptShape {
        way: Some(way),
        ..strip(kind, line, 0.0)
    }
}

fn ring(kind: KeepKind, outer: Vec<(f64, f64)>, holes: Vec<Vec<(f64, f64)>>) -> KeptShape {
    shape(kind, Outline::Ring { outer, holes })
}

/// Everything the build placed, as the lines it built and the shapes that are kept free.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Surroundings {
    /// The lines, each with its OpenStreetMap course and its course as built.
    pub lines: Vec<BuiltLine>,
    /// The shapes that are kept free.
    pub kept: Vec<KeptShape>,
}

impl Surroundings {
    /// Adds what `other` describes.
    pub fn merge(&mut self, other: Surroundings) {
        self.lines.extend(other.lines);
        self.kept.extend(other.kept);
    }

    /// Forgets every shape of `kind` that this keeps free, and nothing else: the buildings of OpenStreetMap, where the
    /// build places its own and what stands keeps its ground free instead ([`KeepKind::Building`]).
    pub fn drop_kind(&mut self, kind: KeepKind) {
        self.kept.retain(|shape| shape.kind != kind);
    }

    /// Puts the waterways of OpenStreetMap ([`osm_surroundings`]) where the build put them: a water line with a stretch
    /// that a reach of `moved` was drawn on keeps that line as its [`BuiltLine::original`], is built on the moved line
    /// and is as wide as the reach's channel at the top of its banks. Water that did not move keeps the line and the
    /// nominal width it has. A line has one width: a way with one moved reach takes the width of the widest moved reach
    /// along all of it. The nominal strips of water bank are taken away: [`water_surroundings`] has the water as built.
    pub fn move_water(&mut self, moved: &[crate::water::network::MovedReach]) {
        let mut by_id: BTreeMap<String, Vec<&crate::water::network::MovedReach>> = BTreeMap::new();
        for reach in moved {
            by_id
                .entry(format!("osm/way/{}", reach.way))
                .or_default()
                .push(reach);
        }
        self.kept.retain(|shape| {
            shape.kind != KeepKind::WaterBank || !matches!(shape.outline, Outline::Strip { .. })
        });
        for line in &mut self.lines {
            if line.kind != LineKind::Water {
                continue;
            }
            let Some(reaches) = by_id.get(&line.id) else {
                continue;
            };
            let Some(built) = crate::water::network::line_as_built(&line.original, reaches) else {
                continue;
            };
            let half = reaches.iter().map(|reach| reach.top_m).fold(0.0, f64::max) / 2.0;
            line.built = vec![built];
            line.half_width_m = half;
        }
    }
}

/// How far apart the rows are that a sheet of water is read in, in metres.
const SHEET_ROW_M: f64 = 1.0;
/// How far apart the places of a row are, in metres.
const SHEET_STEP_M: f64 = 0.25;
/// The most rows and the most places of a row that are read of one sheet: far more than the largest piece has.
const SHEET_STEPS_MAX: f64 = 2000.0;
/// The ground up to this much over the water belongs to it, in metres: the wet edge of the shore and the stones of a
/// streambed, which reach out of its water.
const WET_EDGE_M: f64 = 0.1;

/// What the water keeps free as it is built, as [`KeepKind::WaterBank`] strips: the bed of every reach of `network`, dry or
/// not, and the water of `sheets` where it stands over `ground` or no more than a few centimetres under it. What of a sheet
/// lies deeper in the ground, under the bank or beside a lake, keeps nothing free. No input makes it panic.
#[must_use]
pub fn water_surroundings(
    network: &crate::water::network::FlowNetwork,
    sheets: &[crate::water::wet::WaterSheet],
    ground: &crate::heightmap::Heightmap,
) -> Surroundings {
    let _span = tracing::debug_span!("fn.surround.water").entered();
    let mut out = Surroundings::default();
    for reach in &network.reaches {
        out.kept.push(strip(
            KeepKind::WaterBank,
            reach.points.clone(),
            reach.channel.bed_m / 2.0,
        ));
    }
    let steps = |length: f64, step: f64| (length / step).ceil().clamp(1.0, SHEET_STEPS_MAX);
    for sheet in sheets {
        let (length, width) = (2.0 * sheet.half_length_m, 2.0 * sheet.half_width_m);
        let sizes = [length, width, sheet.surface_m];
        if !sizes.iter().all(|v| v.is_finite()) || length <= 0.0 || width <= 0.0 {
            continue;
        }
        let (rows, places) = (steps(length, SHEET_ROW_M), steps(width, SHEET_STEP_M));
        let mut row = 0.0;
        while row < rows {
            let along = ((row + 0.5) / rows - 0.5) * length;
            row += 1.0;
            let at = |across: f64| {
                (
                    sheet.centre.0 + along * sheet.along.0 - across * sheet.along.1,
                    sheet.centre.1 + along * sheet.along.1 + across * sheet.along.0,
                )
            };
            // the first and the last wet place of the run that is open
            let mut run: Option<(f64, f64)> = None;
            let mut place = 0.0;
            while place <= places {
                let across = ((place + 0.5) / places - 0.5) * width;
                let p = at(across);
                let wet = place < places
                    && sheet
                        .surface_at(p)
                        .is_some_and(|surface| surface + WET_EDGE_M > ground.sample_game(p.0, p.1));
                run = match (run, wet) {
                    (Some((from, _)), true) => Some((from, across)),
                    (None, true) => Some((across, across)),
                    (Some((from, to)), false) => {
                        out.kept.push(strip(
                            KeepKind::WaterBank,
                            vec![at(from), at(to)],
                            length / rows / 2.0,
                        ));
                        None
                    }
                    (None, false) => None,
                };
                place += 1.0;
            }
        }
    }
    out
}

/// How close the end of a piece and the start of the next must lie to be one run of the centre line.
const RUN_JOIN_M: f64 = 0.05;

pub(crate) fn segment_distance(at: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length2 = dx * dx + dy * dy;
    let along = if length2 > 0.0 {
        (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (at.0 - a.0 - along * dx).hypot(at.1 - a.1 - along * dy)
}

/// Adds the segment `from`-`to` to the runs: it goes on the last run when that ends where it starts.
fn push_segment(runs: &mut Vec<Vec<(f64, f64)>>, from: (f64, f64), to: (f64, f64)) {
    match runs.last_mut() {
        Some(run)
            if run
                .last()
                .is_some_and(|&(x, y)| (x - from.0).hypot(y - from.1) <= RUN_JOIN_M) =>
        {
            run.push(to);
        }
        _ => runs.push(vec![from, to]),
    }
}

/// Two ways of a through road that meet in a junction have sums of end distances this close.
const JUNCTION_TIE_M: f64 = 0.5;

/// The point of `line` that is nearest to `at`.
fn nearest_on(line: &[(f64, f64)], at: (f64, f64)) -> Option<(f64, f64)> {
    let on = |a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length2 = dx * dx + dy * dy;
        let t = if length2 > 0.0 {
            (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (a.0 + t * dx, a.1 + t * dy)
    };
    let dist = |p: (f64, f64)| (p.0 - at.0).hypot(p.1 - at.1);
    match line {
        [only] => Some(*only),
        _ => line
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(on(*a, *b)),
                _ => None,
            })
            .min_by(|p, q| dist(*p).total_cmp(&dist(*q))),
    }
}

fn line_distance(line: &[(f64, f64)], at: (f64, f64)) -> f64 {
    match line {
        [only] => (at.0 - only.0).hypot(at.1 - only.1),
        _ => line
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(segment_distance(at, *a, *b)),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min),
    }
}

/// The width of the first piece of a family in the catalog, else the family's nominal width.
fn family_width(catalog: Option<&PieceCatalog>, family: Family) -> f64 {
    catalog
        .and_then(|c| c.pieces(family).first())
        .map_or(family.width_m(), |p| p.width)
}

/// A feature (by index) and the segment of the centre line that lies on it.
type Part = (usize, (f64, f64), (f64, f64));

type Courses = (BTreeMap<usize, Vec<Vec<(f64, f64)>>>, BTreeMap<usize, f64>);

/// The runs of the centre line as built and the largest half width, per road feature (by index).
fn built_courses(
    graph: &RoadGraph,
    net: &PlacedNetwork,
    features: &[Feature],
    catalog: Option<&PieceCatalog>,
    unplaced: &[&crate::roadnet::Stretch],
) -> Courses {
    // the road features by way id (a way that leaves the map and comes back has several parts)
    let mut by_way: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, f) in features.iter().enumerate() {
        if matches!(f.kind, FeatureKind::Road { .. }) {
            by_way.entry(f.way_id).or_default().push(i);
        }
    }
    let by_id: BTreeMap<&str, &crate::roadnet::Stretch> =
        graph.stretches.iter().map(|s| (s.id.as_str(), s)).collect();
    // the features that a stretch (or the stretches of a slot) was made of
    let candidates = |ids: &mut dyn Iterator<Item = &str>| -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        for id in ids {
            let ways = match by_id.get(id) {
                Some(s) if !s.ways.is_empty() => s.ways.clone(),
                _ => stretch_ways(id),
            };
            for way in ways {
                found.extend(by_way.get(&way).into_iter().flatten().copied());
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    };
    let nearest = |of: &[usize], at: (f64, f64)| -> Option<usize> {
        of.iter().copied().min_by(|&a, &b| {
            let d = |i: usize| {
                features
                    .get(i)
                    .map_or(f64::INFINITY, |f| line_distance(&f.points, at))
            };
            d(a).total_cmp(&d(b))
        })
    };
    let mut built: BTreeMap<usize, Vec<Vec<(f64, f64)>>> = BTreeMap::new();
    let mut half: BTreeMap<usize, f64> = BTreeMap::new();
    for road in &net.roads {
        let (from, to) = ((road.start.x, road.start.y), (road.end.x, road.end.y));
        let of = candidates(&mut slot_stretch_ids(&road.slot.stretch));
        // a junction belongs to the way it runs along, not to the side ways that end in it; where two ways of a
        // through road meet in it (a tie), each gets its half, cut where the first way ends
        let parts: Vec<Part> = if road.kind == PlacedKind::Junction {
            let along = |i: usize| {
                features.get(i).map_or(f64::INFINITY, |f| {
                    line_distance(&f.points, from) + line_distance(&f.points, to)
                })
            };
            let best = of.iter().map(|&i| along(i)).fold(f64::INFINITY, f64::min);
            let mut tied: Vec<usize> = of
                .iter()
                .copied()
                .filter(|&i| along(i) <= best + JUNCTION_TIE_M)
                .collect();
            tied.sort_by(|&a, &b| {
                let d = |i: usize| {
                    features
                        .get(i)
                        .map_or(f64::INFINITY, |f| line_distance(&f.points, from))
                };
                d(a).total_cmp(&d(b))
            });
            match tied.as_slice() {
                [first, second] => {
                    let cut = features
                        .get(*first)
                        .and_then(|f| nearest_on(&f.points, to))
                        .and_then(|p| nearest_on(&[from, to], p))
                        .unwrap_or(from);
                    vec![(*first, from, cut), (*second, cut, to)]
                }
                many => many.iter().map(|&i| (i, from, to)).collect(),
            }
        } else {
            nearest(&of, (from.0.midpoint(to.0), from.1.midpoint(to.1)))
                .map(|i| vec![(i, from, to)])
                .unwrap_or_default()
        };
        for (i, a, b) in parts {
            push_segment(built.entry(i).or_default(), a, b);
            let h = half.entry(i).or_insert(0.0);
            *h = h.max(road.width / 2.0);
        }
    }
    for stretch in unplaced {
        let of = candidates(&mut std::iter::once(stretch.id.as_str()));
        for w in stretch.points.windows(2) {
            let [a, b] = w else { continue };
            let Some(i) = nearest(&of, (a.0.midpoint(b.0), a.1.midpoint(b.1))) else {
                continue;
            };
            push_segment(built.entry(i).or_default(), *a, *b);
            let h = half.entry(i).or_insert(0.0);
            *h = h.max(family_width(catalog, stretch.family) / 2.0);
        }
    }
    (built, half)
}

/// The roads and paths as built: a strip under every placed piece, junction and cap, the line of a stretch that got
/// nothing placed (neither a bridge nor a tunnel) at its family's width, and every path at its width. This keeps free
/// what `generate::paint_roads` paints, without its 2 m margin. A bridge is no road strip (its deck comes from
/// [`area_surroundings`]), a tunnel keeps nothing, a line that is not in the graph keeps nothing.
///
/// One [`BuiltLine`] is made per feature: a road's `built` holds the runs of the pieces that lie on it. A stretch may be
/// made of several ways ([`crate::roadnet::Stretch::ways`]); each piece goes to the nearest of them, and a junction to the
/// way it runs along (split between the two ways of a through road that meet in it). A path's `built` is its own line.
#[must_use]
pub fn road_surroundings(
    graph: &RoadGraph,
    net: &PlacedNetwork,
    features: &[Feature],
    catalog: Option<&PieceCatalog>,
) -> Surroundings {
    let mut out = Surroundings::default();
    let slots: BTreeSet<&str> = net.roads.iter().map(|r| r.slot.stretch.as_str()).collect();
    let unplaced: Vec<&crate::roadnet::Stretch> = graph
        .stretches
        .iter()
        .filter(|s| !s.tunnel && !s.bridge && !slots.contains(s.id.as_str()))
        .collect();

    for road in &net.roads {
        if road.kind != PlacedKind::Bridge {
            out.kept.push(strip(
                KeepKind::Road,
                vec![(road.start.x, road.start.y), (road.end.x, road.end.y)],
                road.width / 2.0,
            ));
        }
    }
    for stretch in &unplaced {
        out.kept.push(strip(
            KeepKind::Road,
            stretch.points.clone(),
            family_width(catalog, stretch.family) / 2.0,
        ));
    }
    out.merge(path_surroundings(features));

    let (mut built, half) = built_courses(graph, net, features, catalog, &unplaced);
    for (i, feature) in features.iter().enumerate() {
        match feature.kind {
            FeatureKind::Road { family, paving, .. } => out.lines.push(BuiltLine {
                id: feature.id.clone(),
                kind: LineKind::Road,
                original: feature.points.clone(),
                built: built.remove(&i).unwrap_or_default(),
                half_width_m: half
                    .get(&i)
                    .copied()
                    .unwrap_or_else(|| family_width(catalog, family) / 2.0),
                unpaved: paving.map_or(matches!(family, Family::Grav | Family::Mud), |p| {
                    p == Paving::Unpaved
                }),
                main: matches!(family, Family::Asf1 | Family::Asf2),
            }),
            FeatureKind::Path { width_m, .. } => out.lines.push(BuiltLine {
                id: feature.id.clone(),
                kind: LineKind::Path,
                original: feature.points.clone(),
                built: vec![feature.points.clone()],
                half_width_m: width_m / 2.0,
                unpaved: false,
                main: false,
            }),
            // railways and waterways are no lines of the road graph: what they keep free comes from elsewhere
            FeatureKind::Rail { .. }
            | FeatureKind::Waterway { .. }
            | FeatureKind::WaterPoint { .. } => {}
        }
    }
    out
}

/// The railways as built: one [`BuiltLine`] of [`LineKind::Rail`] for every railway feature that carries track (not an
/// abandoned line, whose trackbed is a path, and not a tunnel), made like a road's: its `built` holds the runs of the
/// pieces of track (`chains`, the build's rail chains) that lie on it, each piece on the nearest of the ways of its
/// stretch (`rails`), and its half width is `half_of` the stretch's bed. Hedges, tree rows and single trees beside a line
/// that the build moved follow it, and the forest closes over the old line.
#[must_use]
pub fn rail_lines(
    chains: &[Vec<PlacedRoad>],
    rails: &Rails,
    features: &[Feature],
    half_of: &dyn Fn(&str) -> f64,
) -> Vec<BuiltLine> {
    let mut by_way: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, f) in features.iter().enumerate() {
        if matches!(
            f.kind,
            FeatureKind::Rail {
                trackbed_only: false,
                tunnel: false,
                ..
            }
        ) {
            by_way.entry(f.way_id).or_default().push(i);
        }
    }
    let by_id: BTreeMap<&str, &crate::roadnet::Stretch> =
        rails.stretches.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut built: BTreeMap<usize, Vec<Vec<(f64, f64)>>> = BTreeMap::new();
    let mut half: BTreeMap<usize, f64> = BTreeMap::new();
    for piece in chains.iter().flatten() {
        let id = piece.slot.stretch.as_str();
        let ways = match by_id.get(id) {
            Some(s) if !s.ways.is_empty() => s.ways.clone(),
            _ => stretch_ways(id),
        };
        let (from, to) = ((piece.start.x, piece.start.y), (piece.end.x, piece.end.y));
        let at = (from.0.midpoint(to.0), from.1.midpoint(to.1));
        let nearest = ways
            .iter()
            .flat_map(|way| by_way.get(way).into_iter().flatten().copied())
            .min_by(|&a, &b| {
                let d = |i: usize| {
                    features
                        .get(i)
                        .map_or(f64::INFINITY, |f| line_distance(&f.points, at))
                };
                d(a).total_cmp(&d(b))
            });
        let Some(i) = nearest else { continue };
        push_segment(built.entry(i).or_default(), from, to);
        let h = half.entry(i).or_insert(0.0);
        *h = h.max(half_of(id));
    }
    let mut lines = Vec::new();
    for (i, feature) in features.iter().enumerate() {
        if let Some(runs) = built.remove(&i) {
            lines.push(BuiltLine {
                id: feature.id.clone(),
                kind: LineKind::Rail,
                original: feature.points.clone(),
                built: runs,
                half_width_m: half.get(&i).copied().unwrap_or(0.0),
                unpaved: false,
                main: false,
            });
        }
    }
    lines
}

/// The areas as built: every lot (outer ring and holes), the deck of every bridge and the outline of every placed
/// model (rings, which need not repeat their first point).
#[must_use]
pub fn area_surroundings(
    lots: &[LotArea],
    decks: &[Vec<(f64, f64)>],
    placed: &[Vec<(f64, f64)>],
) -> Surroundings {
    let mut out = Surroundings::default();
    for lot in lots {
        out.kept
            .push(ring(KeepKind::Lot, lot.outer.clone(), lot.holes.clone()));
    }
    for deck in decks {
        out.kept
            .push(ring(KeepKind::Deck, deck.clone(), Vec::new()));
    }
    for outline in placed {
        out.kept
            .push(ring(KeepKind::PlacedModel, outline.clone(), Vec::new()));
    }
    out
}

/// The paths as built, as [`road_surroundings`] keeps them free: a [`KeepKind::Path`] strip under each at its own
/// width, in the order of `features`. A stage that cuts a path after the map as built was made (a driveway at the wall
/// of a building that stands, [`crate::buildings::network::cut_at_walls`]) gives the paths as they are then with
/// [`paths_as_built`].
#[must_use]
pub fn path_surroundings(features: &[Feature]) -> Surroundings {
    let mut out = Surroundings::default();
    for feature in features {
        if let FeatureKind::Path { width_m, .. } = feature.kind {
            out.kept
                .push(strip(KeepKind::Path, feature.points.clone(), width_m / 2.0));
        }
    }
    out
}

/// The paths of `surroundings` as `features` hold them now, after a stage cut one
/// ([`crate::buildings::network::cut_at_walls`]): the strips that keep a plant free of a path ([`KeepKind::Path`]) are
/// made again from the cut paths, and every [`LineKind::Path`] line keeps its OpenStreetMap course as
/// [`BuiltLine::original`] and gets the path as it is now as its `built` — no run for one that went — so that the
/// forest closes over the ground the cut took away
/// ([`crate::vegetation::forest::close_line_gaps`]).
pub fn paths_as_built(surroundings: &mut Surroundings, features: &[Feature]) {
    surroundings
        .kept
        .retain(|shape| shape.kind != KeepKind::Path);
    surroundings.merge(path_surroundings(features));
    let now: BTreeMap<&str, &[(f64, f64)]> = features
        .iter()
        .filter(|feature| matches!(feature.kind, FeatureKind::Path { .. }))
        .map(|feature| (feature.id.as_str(), feature.points.as_slice()))
        .collect();
    for line in &mut surroundings.lines {
        if line.kind == LineKind::Path {
            line.built = now
                .get(line.id.as_str())
                .map(|points| vec![points.to_vec()])
                .unwrap_or_default();
        }
    }
}

/// The line of a rail bed that has no strip and its half width in map metres (see [`rail_bed_surroundings`]).
pub type BedLine = (Vec<(f64, f64)>, f64);

/// What the rail stage keeps free: the beds of the railways as the terrain was shaped to them (`beds`, each strip as wide
/// as its bed), the decks of its bridges (`decks`, strips of the same kind where the terrain is not shaped; kept free
/// like the deck of a road bridge) and the lines of the beds that have no strip because no piece of track was laid on
/// them (`lines`: the line and the half width of the bed), which are painted as bed all the same.
///
/// The strips of an abandoned line ([`crate::railbed::PATH_RANK`]) are left out: it is a path on the old line, kept
/// free as every path is (see [`road_surroundings`]).
#[must_use]
pub fn rail_bed_surroundings(
    beds: &[RoadStrip],
    decks: &[RoadStrip],
    lines: &[BedLine],
) -> Surroundings {
    let mut out = Surroundings::default();
    let strip_of =
        |s: &RoadStrip| -> Vec<(f64, f64)> { s.joints.iter().map(|&(x, y, _)| (x, y)).collect() };
    for (strips, kind) in [(beds, KeepKind::RailBed), (decks, KeepKind::Deck)] {
        for s in strips.iter().filter(|s| s.rank > crate::railbed::PATH_RANK) {
            let line = strip_of(s);
            if line.len() >= 2 {
                out.kept.push(strip(kind, line, s.half_width));
            }
        }
    }
    for (line, half) in lines {
        if line.len() >= 2 {
            out.kept.push(strip(KeepKind::RailBed, line.clone(), *half));
        }
    }
    out
}

/// Nominal widths in real metres where the tags have none.
const RUNWAY_WIDTH_M: f64 = 30.0;
const TAXIWAY_WIDTH_M: f64 = 15.0;
/// Half width of a cutline's keep-free distance where the tags give no width, map metres.
const CUTLINE_TREES_M: f64 = 4.0;
/// Nominal half widths of waterway lines, map metres (design 9.3).
const RIVER_HALF_M: f64 = 3.0;
const CANAL_HALF_M: f64 = 3.0;
const STREAM_HALF_M: f64 = 1.0;
const DITCH_HALF_M: f64 = 0.5;

/// The number at the start of a `width` tag ("12", "12.5 m"), when it is positive and finite.
fn width_tag(tags: &BTreeMap<String, String>) -> Option<f64> {
    let text = tags.get("width")?.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let value: f64 = text.get(..end)?.parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// The rings and holes of an element that is an area: a closed way, or the closed member ways of a multipolygon.
pub(crate) type Rings = Vec<(Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>)>;

/// Whether `p` lies in the ring `outer` and in none of its `holes`: the area the ring keeps, not the rings it is made
/// of.
pub(crate) fn ring_holds(outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>], p: (f64, f64)) -> bool {
    ring_contains(outer, p) && !holes.iter().any(|hole| ring_contains(hole, p))
}

pub(crate) fn ring_contains(ring: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut inside = false;
    let mut j = ring.len().saturating_sub(1);
    for (i, a) in ring.iter().enumerate() {
        let Some(b) = ring.get(j) else { break };
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// The closed rings (as node ids, ending at the first node) that the ways `ways` make: a way that is closed is a
/// ring; open ways are joined at their end nodes (the first of those left that continues the chain, reversed when
/// it must be) until the chain closes. A chain that cannot be closed makes no ring.
fn join_rings(ways: Vec<Vec<i64>>) -> Vec<Vec<i64>> {
    let mut rings = Vec::new();
    let mut open: Vec<Vec<i64>> = Vec::new();
    for way in ways {
        if way.len() >= 4 && way.first() == way.last() {
            rings.push(way);
        } else if way.len() >= 2 {
            open.push(way);
        }
    }
    while !open.is_empty() {
        let mut chain = open.remove(0);
        while chain.first() != chain.last() {
            let Some(end) = chain.last().copied() else {
                break;
            };
            let next = open
                .iter()
                .position(|w| w.first() == Some(&end) || w.last() == Some(&end));
            let Some(mut next) = next.map(|i| open.remove(i)) else {
                break;
            };
            if next.first() != Some(&end) {
                next.reverse();
            }
            chain.extend(next.into_iter().skip(1));
        }
        if chain.len() >= 4 && chain.first() == chain.last() {
            rings.push(chain);
        }
    }
    rings
}

/// OpenStreetMap elements projected onto the map.
pub(crate) struct Projected<'a> {
    pub(crate) data: &'a OsmData,
    pub(crate) frame: &'a MapGeo,
}

impl Projected<'_> {
    /// The nodes of a way as map positions; `None` if one of them is missing or cannot be projected.
    pub(crate) fn line(&self, way: i64) -> Option<Vec<(f64, f64)>> {
        let way = self.data.ways.get(&way)?;
        way.nodes
            .iter()
            .map(|id| {
                let node = self.data.nodes.get(id)?;
                self.frame.to_map(node.lat, node.lon).ok()
            })
            .collect()
    }

    /// The map positions of the nodes `ids`; `None` if one is missing or cannot be projected.
    fn nodes_at(&self, ids: &[i64]) -> Option<Vec<(f64, f64)>> {
        ids.iter()
            .map(|id| {
                let node = self.data.nodes.get(id)?;
                self.frame.to_map(node.lat, node.lon).ok()
            })
            .collect()
    }

    pub(crate) fn closed_ring(&self, way: i64) -> Option<Vec<(f64, f64)>> {
        let w = self.data.ways.get(&way)?;
        if w.nodes.len() < 4 || w.nodes.first() != w.nodes.last() {
            return None;
        }
        self.line(way)
    }

    /// The outer rings (with their holes) of an element that is an area.
    pub(crate) fn rings(&self, element: ElementRef) -> Rings {
        match element {
            ElementRef::Way(id) => self
                .closed_ring(id)
                .map(|r| vec![(r, Vec::new())])
                .unwrap_or_default(),
            ElementRef::Relation(id) => {
                let Some(relation) = self.data.relations.get(&id) else {
                    return Vec::new();
                };
                let members = |inner: bool| {
                    relation
                        .members
                        .iter()
                        .filter(|m| m.kind == MemberType::Way && (m.role == "inner") == inner)
                        .filter_map(|m| self.data.ways.get(&m.id))
                        .map(|w| w.nodes.clone())
                        .collect::<Vec<_>>()
                };
                let mut outers: Rings = join_rings(members(false))
                    .iter()
                    .filter_map(|ring| self.nodes_at(ring))
                    .map(|r| (r, Vec::new()))
                    .collect();
                for hole in join_rings(members(true))
                    .iter()
                    .filter_map(|ring| self.nodes_at(ring))
                {
                    let at = hole.first().copied().unwrap_or((0.0, 0.0));
                    if let Some((_, holes)) = outers.iter_mut().find(|(o, _)| ring_contains(o, at))
                    {
                        holes.push(hole);
                    }
                }
                outers
            }
            ElementRef::Node(_) => Vec::new(),
        }
    }
}

/// Cutlines and aeroways, which `osmkind` has no kind for.
fn way_surroundings(out: &mut Surroundings, projected: &Projected<'_>, scale: &Scale) {
    for (&id, way) in &projected.data.ways {
        let tag = |key: &str| way.tags.get(key).map(String::as_str);
        if tag("man_made") == Some("cutline") {
            if let Some(line) = projected.line(id) {
                let mut kept = strip(KeepKind::Cutline, line, 0.0);
                kept.trees_m =
                    width_tag(&way.tags).map_or(CUTLINE_TREES_M, |w| w * scale.horizontal / 2.0);
                out.kept.push(kept);
            }
            continue;
        }
        match tag("aeroway") {
            Some(kind @ ("runway" | "taxiway")) => {
                let nominal = if kind == "runway" {
                    RUNWAY_WIDTH_M
                } else {
                    TAXIWAY_WIDTH_M
                };
                let half = width_tag(&way.tags).unwrap_or(nominal) * scale.horizontal / 2.0;
                if let Some(line) = projected.line(id) {
                    out.kept.push(strip(KeepKind::Aeroway, line, half));
                }
            }
            Some("apron" | "helipad") => {
                if let Some(outer) = projected.closed_ring(id) {
                    out.kept.push(ring(KeepKind::Aeroway, outer, Vec::new()));
                }
            }
            _ => {}
        }
    }
}

/// The waterway lines of OpenStreetMap, as strips of water bank and lines of [`LineKind::Water`].
fn waterway_lines(
    out: &mut Surroundings,
    projected: &Projected<'_>,
    elements: &[ElementRef],
    scale: &Scale,
) {
    for &element in elements {
        let ElementRef::Way(id) = element else {
            continue;
        };
        let Some(way) = projected.data.ways.get(&id) else {
            continue;
        };
        let half = match way.tags.get("waterway").map(String::as_str) {
            Some("river") => {
                width_tag(&way.tags).map_or(RIVER_HALF_M, |w| w * scale.horizontal / 2.0)
            }
            Some("canal") => CANAL_HALF_M,
            Some("stream" | "brook") => STREAM_HALF_M,
            Some("ditch" | "drain") => DITCH_HALF_M,
            _ => continue,
        };
        let Some(line) = projected.line(id) else {
            continue;
        };
        out.lines.push(BuiltLine {
            id: format!("osm/way/{id}"),
            kind: LineKind::Water,
            original: line.clone(),
            built: vec![line.clone()],
            half_width_m: half,
            unpaved: false,
            main: false,
        });
        out.kept.push(strip(KeepKind::WaterBank, line, half));
    }
}

/// What OpenStreetMap adds that the build does not place itself: buildings (rings), power lines (`power=line`,
/// `minor_line`), aerialways, pistes (areas, and ways), `man_made=cutline` (trees kept off half its `width` tag times the
/// scale, default 4 m), `aeroway=runway`, `taxiway`, `apron` and `helipad` (closed ways; a runway and a taxiway are
/// strips of their `width` tag, else 30 and 15 m real), and the lakes and river areas (the water beds of `land`) as
/// [`KeepKind::WaterBank`] rings.
///
/// Only with `water_lines` the waterway lines are added too: as
/// [`KeepKind::WaterBank`] strips and as [`BuiltLine`]s of [`LineKind::Water`] with `built` equal to `original`, at the
/// nominal half widths of design 9.3 (a river half its `width` tag times the scale, else 3 m; a canal 3 m; a stream or brook
/// 1 m; a ditch or drain 0.5 m, in map metres). A way with a node that cannot be projected is left out.
#[must_use]
pub fn osm_surroundings(
    data: &OsmData,
    land: &OsmLand,
    frame: &MapGeo,
    scale: &Scale,
    water_lines: bool,
) -> Surroundings {
    let mut out = Surroundings::default();
    let projected = Projected { data, frame };
    let index = osmkind::index(data);
    let elements = |kind: Kind| index.get(&kind).map_or(&[][..], Vec::as_slice);

    for &element in elements(Kind::Building) {
        for (outer, holes) in projected.rings(element) {
            out.kept.push(ring(KeepKind::Building, outer, holes));
        }
    }
    for &element in elements(Kind::Power) {
        let ElementRef::Way(id) = element else {
            continue;
        };
        let kind = match data
            .ways
            .get(&id)
            .and_then(|w| w.tags.get("power"))
            .map(String::as_str)
        {
            Some("line") => KeepKind::PowerLine,
            Some("minor_line") => KeepKind::MinorPowerLine,
            _ => continue,
        };
        if let Some(line) = projected.line(id) {
            out.kept.push(way_strip(kind, line, id));
        }
    }
    for &element in elements(Kind::Aerialway) {
        if let ElementRef::Way(id) = element
            && let Some(line) = projected.line(id)
        {
            out.kept.push(way_strip(KeepKind::Aerialway, line, id));
        }
    }
    for &element in elements(Kind::Piste) {
        let area = match element {
            ElementRef::Way(id) => data
                .ways
                .get(&id)
                .is_some_and(|w| w.tags.get("area").map(String::as_str) == Some("yes")),
            _ => true,
        };
        if area {
            for (outer, holes) in projected.rings(element) {
                out.kept.push(ring(KeepKind::Piste, outer, holes));
            }
        } else if let ElementRef::Way(id) = element
            && let Some(line) = projected.line(id)
        {
            out.kept.push(strip(KeepKind::Piste, line, 0.0));
        }
    }
    way_surroundings(&mut out, &projected, scale);
    // the water beds: the areas that osm.rs paints as water (`natural=water`, `landuse=reservoir`)
    let to_map = |ring: &[(f64, f64)]| -> Option<Vec<(f64, f64)>> {
        ring.iter()
            .map(|&(lat, lon)| frame.to_map(lat, lon).ok())
            .collect()
    };
    for polygon in land
        .polygons
        .iter()
        .filter(|p| p.class == SurfaceClass::WaterBed)
    {
        if let Some(outer) = to_map(&polygon.outer) {
            let holes = polygon.holes.iter().filter_map(|h| to_map(h)).collect();
            out.kept.push(ring(KeepKind::WaterBank, outer, holes));
        }
    }
    if water_lines {
        waterway_lines(&mut out, &projected, elements(Kind::Waterway), scale);
    }
    out
}

#[cfg(test)]
mod move_water_tests {
    use super::*;
    use crate::water::network::MovedReach;

    fn water(id: &str, y: f64) -> (BuiltLine, KeptShape) {
        let line = vec![(0.0, y), (100.0, y)];
        let built = BuiltLine {
            id: id.to_owned(),
            kind: LineKind::Water,
            original: line.clone(),
            built: vec![line.clone()],
            half_width_m: 1.0,
            unpaved: false,
            main: false,
        };
        (built, strip(KeepKind::WaterBank, line, 1.0))
    }

    #[test]
    fn moved_water_is_followed_where_it_was_built() {
        let (first, first_strip) = water("osm/way/60", 0.0);
        let (second, second_strip) = water("osm/way/61", 50.0);
        let mut around = Surroundings {
            lines: vec![first.clone(), second.clone()],
            kept: vec![first_strip, second_strip],
        };
        let to = vec![(0.0, 0.0), (50.0, 4.0), (100.0, 0.0)];
        around.move_water(&[MovedReach {
            id: "60#0".to_owned(),
            way: 60,
            from: first.original.clone(),
            to: to.clone(),
            top_m: 4.2,
        }]);
        assert_eq!(around.lines[0].original, first.original);
        assert_eq!(around.lines[0].built, std::slice::from_ref(&to));
        assert!((around.lines[0].half_width_m - 2.1).abs() < 1e-9);
        assert_eq!(around.lines[1], second);
        // what is kept free comes from the water as it is laid
        assert!(around.kept.is_empty(), "{:?}", around.kept);
    }
}
