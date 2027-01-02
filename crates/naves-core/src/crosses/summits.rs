// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which summits get a cross, and the wayside crosses and shrines of OpenStreetMap (issue #140).
//!
//! The decision is the data's: a summit says so, a `man_made=cross` is mapped beside it, or crosses are common in
//! the data of this map and the summit is a prominent one with a name. There is no list of countries.

use std::collections::{BTreeMap, BTreeSet};

use naves_formats::osm::{Node, OsmData};

use super::models::{CrossModel, WAYSIDE_MODELS};
use super::{
    COMMON_LEAST, COMMON_SHARE, CROSS_POINT_REAL_M, CROSS_PRESET, CrossInput, EXALTED_REAL_M,
    PROMINENT_REAL_M, RING_REAL_M,
};
use crate::fill::poisson::unit;
use crate::fill::rng::rng_for;
use crate::objects::ObjectId;

/// The directions of the ring that a summit's prominence is taken on.
const RING_STEPS: u32 = 16;
/// Two heights that differ by less than this are the same height, in metres.
const TIE_M: f64 = 1e-9;

type Point = (f64, f64);

/// How a wayside cross is tagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WaysideKind {
    /// `historic=wayside_cross`.
    Cross,
    /// `historic=wayside_shrine`.
    Shrine,
}

/// A cross that the stage places.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Planned {
    /// The OpenStreetMap element, as in `node/1234`.
    pub feature: String,
    /// Its mapped place, in map metres.
    pub at: Point,
    /// Whether the data shows this cross (a tag or a point), not the rule of common crosses.
    pub shown: bool,
    /// Whether it is one of the summits that may get a tall cross.
    pub tall: bool,
    /// Whether it is a cross point that belongs to no summit: it stands where it is mapped, not at the highest place.
    pub own_place: bool,
    /// The `height` tag of the summit, if it has one.
    pub height: Option<String>,
}

impl Planned {
    /// The id of the object of `slot`: 0 the cross, 1 and on the stones at its foot.
    pub(super) fn id(&self, slot: u32) -> ObjectId {
        ObjectId {
            preset: CROSS_PRESET.to_owned(),
            feature: self.feature.clone(),
            slot,
        }
    }
}

/// A wayside cross or shrine that the stage places.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Wayside {
    /// The OpenStreetMap element, as in `node/1234`.
    pub feature: String,
    /// Its mapped place, in map metres.
    pub at: Point,
    /// What it is.
    pub kind: WaysideKind,
    /// The model it gets.
    pub model: &'static CrossModel,
}

impl Wayside {
    /// The id of the object of `slot` (0 the cross or shrine, 1 and on the stones at its foot).
    pub(super) fn id(&self, slot: u32) -> ObjectId {
        ObjectId {
            preset: CROSS_PRESET.to_owned(),
            feature: self.feature.clone(),
            slot,
        }
    }
}

/// What the stage places.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Plan {
    /// The summits' crosses and the cross points of their own, in the order of their elements.
    pub summit: Vec<Planned>,
    /// The wayside crosses and shrines, in the order of their elements.
    pub wayside: Vec<Wayside>,
}

/// A `natural=peak` of the map.
struct Peak {
    id: i64,
    at: Point,
    /// Whether it has a `name`.
    named: bool,
    /// `summit:cross`: `Some(true)` yes, `Some(false)` no, `None` says nothing.
    cross: Option<bool>,
    height: Option<String>,
    /// The height of the built terrain at its place.
    ground_m: f64,
    /// The mean height of the ring around it.
    ring_m: f64,
}

impl Peak {
    /// `Some(true)` for `summit:cross=yes`, `Some(false)` for `no`; a summit that says neither but is a
    /// `man_made=cross` itself has one, and `None` for all others.
    fn cross_tag(tags: &BTreeMap<String, String>) -> Option<bool> {
        match tags.get("summit:cross").map(String::as_str) {
            Some("yes" | "true" | "1") => Some(true),
            Some("no" | "false" | "0") => Some(false),
            _ => (tags.get("man_made").map(String::as_str) == Some("cross")).then_some(true),
        }
    }

    /// Whether it stands `over_m` metres over its ring.
    fn over(&self, over_m: f64) -> bool {
        self.ground_m - self.ring_m >= over_m
    }
}

/// A `man_made=cross` that is no summit itself.
struct CrossPoint {
    feature: String,
    at: Point,
    height: Option<String>,
    /// What it is beside the road, if it also has a `historic` of ours: with no summit near it, it is that.
    wayside: Option<WaysideKind>,
}

/// The tally of what the elements ask for, without a place.
struct Wanted {
    peaks: Vec<Peak>,
    /// The `man_made=cross`.
    points: Vec<CrossPoint>,
    /// The wayside crosses and shrines: their element, their place and what they are.
    wayside: Vec<(String, Point, WaysideKind)>,
}

/// Whether a cross or a shrine of these tags is ours: one drawn as a building is the buildings' stage's.
fn ours(tags: &BTreeMap<String, String>) -> bool {
    !tags.contains_key("building")
}

fn feature(id: i64) -> String {
    format!("node/{id}")
}

/// What a wayside cross or shrine is, by its `historic` tag.
fn wayside_kind(tags: &BTreeMap<String, String>) -> Option<WaysideKind> {
    match tags.get("historic").map(String::as_str) {
        Some("wayside_cross") => Some(WaysideKind::Cross),
        Some("wayside_shrine") => Some(WaysideKind::Shrine),
        _ => None,
    }
}

/// The elements of the map on it, without their heights.
fn wanted(input: &CrossInput<'_>, data: &OsmData) -> Wanted {
    let size = input.project.map_size_m();
    let on_map = |at: Point| (0.0..=size).contains(&at.0) && (0.0..=size).contains(&at.1);
    let place = |node: &Node| {
        input
            .frame
            .to_map(node.lat, node.lon)
            .ok()
            .filter(|at| on_map(*at))
    };
    let mut out = Wanted {
        peaks: Vec::new(),
        points: Vec::new(),
        wayside: Vec::new(),
    };
    for node in data.nodes.values() {
        let tags = &node.tags;
        let Some(at) = place(node) else { continue };
        if tags.get("natural").map(String::as_str) == Some("peak") {
            out.peaks.push(Peak {
                id: node.id,
                at,
                named: tags.get("name").is_some_and(|n| !n.trim().is_empty()),
                cross: Peak::cross_tag(tags),
                height: tags.get("height").cloned(),
                ground_m: 0.0,
                ring_m: 0.0,
            });
            continue;
        }
        if !ours(tags) {
            continue;
        }
        if tags.get("man_made").map(String::as_str) == Some("cross") {
            out.points.push(CrossPoint {
                feature: feature(node.id),
                at,
                height: tags.get("height").cloned(),
                wayside: wayside_kind(tags),
            });
            continue;
        }
        if let Some(kind) = wayside_kind(tags) {
            out.wayside.push((feature(node.id), at, kind));
        }
    }
    out
}

/// The height of the built terrain at the place of `peak` and the mean height of the ring of [`RING_REAL_M`]
/// around it.
fn ring(peak: &mut Peak, input: &CrossInput<'_>) {
    let map = RING_REAL_M * input.project.scale.horizontal;
    peak.ground_m = input.heightmap.sample_game(peak.at.0, peak.at.1);
    let mut sum = 0.0;
    for k in 0..RING_STEPS {
        let turn = f64::from(k) / f64::from(RING_STEPS) * std::f64::consts::TAU;
        let at = (peak.at.0 + map * turn.sin(), peak.at.1 + map * turn.cos());
        sum += input.heightmap.sample_game(at.0, at.1);
    }
    peak.ring_m = sum / f64::from(RING_STEPS);
}

/// Which `man_made=cross` is a summit's cross: the nearest one within [`CROSS_POINT_REAL_M`] real metres of a summit
/// that does not say it has none. Returns, per summit index, the index of its point.
fn pointed(wanted: &Wanted, horizontal: f64) -> BTreeMap<usize, usize> {
    let reach = CROSS_POINT_REAL_M * horizontal;
    let mut found = BTreeMap::new();
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    for (index, peak) in wanted.peaks.iter().enumerate() {
        if peak.cross == Some(false) {
            continue;
        }
        let near = wanted
            .points
            .iter()
            .enumerate()
            .filter(|(point, _)| !taken.contains(point))
            .map(|(point, cross)| {
                let away = (cross.at.0 - peak.at.0).hypot(cross.at.1 - peak.at.1);
                (away, point)
            })
            .filter(|&(away, _)| away <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, point)) = near {
            taken.insert(point);
            found.insert(index, point);
        }
    }
    found
}

/// The summits whose cross the data shows, in the order of the elements.
fn shown(wanted: &Wanted, pointed: &BTreeMap<usize, usize>) -> Vec<usize> {
    wanted
        .peaks
        .iter()
        .enumerate()
        .filter(|(index, peak)| peak.cross == Some(true) || pointed.contains_key(index))
        .map(|(index, _)| index)
        .collect()
}

/// Whether crosses are common in the data of this map: at least [`COMMON_LEAST`] summits show one, and they are at
/// least [`COMMON_SHARE`] of the named summits.
fn common(wanted: &Wanted, shown: &[usize]) -> bool {
    let named = wanted.peaks.iter().filter(|p| p.named).count();
    if named == 0 || shown.len() < COMMON_LEAST {
        return false;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "the summits of a map are far below 2^53"
    )]
    let share = shown.len() as f64 / named as f64;
    share >= COMMON_SHARE
}

/// The summits that may get a cross the data does not show, in the order of the elements: named and prominent, and
/// of two nearer than the ring only the higher one (of two of the same height the lower id). None beside a summit whose
/// cross the data shows (`shown`), whichever of them is higher.
fn assumed(wanted: &Wanted, shown: &[usize], height_scale: f64, horizontal: f64) -> Vec<usize> {
    let candidates: Vec<usize> = wanted
        .peaks
        .iter()
        .enumerate()
        .filter(|(_, peak)| {
            peak.cross.is_none() && peak.named && peak.over(PROMINENT_REAL_M * height_scale)
        })
        .map(|(index, _)| index)
        .collect();
    let spacing = RING_REAL_M * horizontal;
    let beside_a_shown_one = |mine: usize| {
        let at = |index: usize| wanted.peaks.get(index).map(|peak| peak.at);
        at(mine).is_some_and(|mine| {
            (shown.iter().filter_map(|&other| at(other)))
                .any(|other| (other.0 - mine.0).hypot(other.1 - mine.1) < spacing)
        })
    };
    let heights: Vec<(f64, i64, usize)> = candidates
        .iter()
        .filter_map(|&index| {
            wanted
                .peaks
                .get(index)
                .map(|peak| (peak.ground_m, peak.id, index))
        })
        .collect();
    candidates
        .into_iter()
        .filter(|&mine| {
            if beside_a_shown_one(mine) {
                return false;
            }
            let Some(&(my_height, my_id, _)) = heights.iter().find(|(_, _, i)| *i == mine) else {
                return false;
            };
            !heights.iter().any(|&(their_height, their_id, other)| {
                if other == mine {
                    return false;
                }
                let (Some(theirs), Some(mine_at)) =
                    (wanted.peaks.get(other), wanted.peaks.get(mine))
                else {
                    return false;
                };
                let away = (theirs.at.0 - mine_at.at.0).hypot(theirs.at.1 - mine_at.at.1);
                let higher = their_height > my_height + TIE_M
                    || ((their_height - my_height).abs() <= TIE_M && their_id < my_id);
                higher && away < spacing
            })
        })
        .collect()
}

/// The highest tenth of the named summits of the map (at least one), by their height.
fn tallest(wanted: &Wanted) -> BTreeSet<usize> {
    let mut named: Vec<(f64, i64, usize)> = wanted
        .peaks
        .iter()
        .enumerate()
        .filter(|(_, peak)| peak.named)
        .map(|(index, peak)| (peak.ground_m, peak.id, index))
        .collect();
    named.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let tenth = named.len().div_ceil(10).max(1);
    named.into_iter().take(tenth).map(|(_, _, i)| i).collect()
}

/// One of the calvaries, by the seed of `element`.
fn wayside_model(seed: u64, element: &str) -> &'static CrossModel {
    let mut rng = rng_for(seed, &["cross-wayside", element], (0, 0));
    let count = WAYSIDE_MODELS.len();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "the calvaries are three"
    )]
    let pick = (unit(&mut rng) * count as f64) as usize;
    WAYSIDE_MODELS
        .get(pick.min(count.saturating_sub(1)))
        .or_else(|| WAYSIDE_MODELS.first())
        .unwrap_or(&WAYSIDE_MODELS[0])
}

/// The plan of a map: the summits' crosses and the wayside crosses and shrines; `None` without OpenStreetMap data.
pub(super) fn plan(input: &CrossInput<'_>) -> Option<Plan> {
    let data = input.osm?;
    let mut wanted = wanted(input, data);
    if wanted.peaks.is_empty() && wanted.points.is_empty() && wanted.wayside.is_empty() {
        return Some(Plan::default());
    }
    let horizontal = input.project.scale.horizontal;
    let height_scale = input.project.scale.height;
    for peak in &mut wanted.peaks {
        ring(peak, input);
    }
    let pointed = pointed(&wanted, horizontal);
    let shown_at = shown(&wanted, &pointed);
    let tall_at = tallest(&wanted);
    let assumed_at = if common(&wanted, &shown_at) {
        assumed(&wanted, &shown_at, height_scale, horizontal)
    } else {
        Vec::new()
    };
    let mut plan = Plan::default();
    for (index, peak) in wanted.peaks.iter().enumerate() {
        let is_shown = shown_at.contains(&index);
        if !is_shown && !assumed_at.contains(&index) {
            continue;
        }
        // the height of the cross point of a summit comes first: usually it is the one a mapper measured
        let height = pointed
            .get(&index)
            .and_then(|point| wanted.points.get(*point))
            .and_then(|cross| cross.height.clone())
            .or_else(|| peak.height.clone());
        plan.summit.push(Planned {
            feature: feature(peak.id),
            at: peak.at,
            shown: is_shown,
            tall: tall_at.contains(&index) && peak.over(EXALTED_REAL_M * height_scale),
            own_place: false,
            height,
        });
    }
    // the cross points that belong to no summit stand at their own place, or beside their road
    let mut wayside = wanted.wayside;
    for (point, cross) in wanted.points.iter().enumerate() {
        if pointed.values().any(|p| *p == point) {
            continue;
        }
        if let Some(kind) = cross.wayside {
            wayside.push((cross.feature.clone(), cross.at, kind));
            continue;
        }
        plan.summit.push(Planned {
            feature: cross.feature.clone(),
            at: cross.at,
            shown: true,
            tall: false,
            own_place: true,
            height: cross.height.clone(),
        });
    }
    plan.summit.sort_by(|a, b| a.feature.cmp(&b.feature));
    let seed = input.project.vegetation.seed;
    for (element, at, kind) in &wayside {
        plan.wayside.push(Wayside {
            feature: element.clone(),
            at: *at,
            kind: *kind,
            model: wayside_model(seed, element),
        });
    }
    plan.wayside.sort_by(|a, b| a.feature.cmp(&b.feature));
    Some(plan)
}
