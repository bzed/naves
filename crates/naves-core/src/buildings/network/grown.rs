// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The street net of a village or a town, grown up from its main roads — a study of design 6.6, not a rule of the plan.
//! The maintainer, 2026-12-29: "remove all roads except for the main roads, place houses with distance, add roads again.
//! or plan houses together with their roads, ensuring that the roads are connected to the main roads".
//!
//! Rule 6 of 6.6 takes streets away from the full net and reaches 4 % less street metres per hectare
//! (`docs/research/2026-12-29-buildings-towns.md`), because the protections of the design hold most of what is close: a
//! lot, a main road, a landmark, a place. This module starts the other way round. At a scale under 1:1, for every village
//! and town of the map:
//!
//! 1. **The start net** ([`start_net`]): the roads no rule may touch — a way the user holds, a bridge, a tunnel, a
//!    roundabout, a main road — the roads at a level crossing, and the streets that lead through the place to somewhere
//!    else. Everything else is out, **a lot's roads too**: a lot holds one street, not all of its roads, as Task 21e's
//!    brief learned from rule 6 of 6.6, where the roads at a lot were the reason 166 streets stayed (a lot's surface is
//!    decided from the roads at it, so no rule of the design may take them; a study may, and [`lots`] counts them).
//! 2. **The points of interest** ([`join`]) and **the lots** ([`lots`]): every landmark of the place and every lot of it
//!    is joined to the net by the cheapest way over the real streets that are out — one street for a lot, not all.
//! 3. **The streets, one after the other** ([`grow`]): always the candidate — a real street stretch, or the cheapest
//!    chain of them from the net — with the most value per metre. The value is the ground of the houses along it that no
//!    street of the net serves yet, packed along it as a row of design 6.7 packs them. A candidate that leaves less free
//!    ground to a street already in than [`STREET_APART_M`] — the distance rule 6.1 keeps — is not taken; the houses it
//!    would have brought are the business of the street already in. The work stops when the ground the houses of the net
//!    cover reaches the budget of design 6.4, when the street metres reach [`REALITY_SHARE`] times what reality has, or
//!    when no candidate brings a house at all; [`Ending`] says which of the three.
//! 4. **A loop** ([`close_loops`]): where the way along the net between two of its ends is more than [`LOOP_TIMES`] times
//!    their distance apart and longer than [`LOOP_MIN_M`] map metres, a real street closes it.
//! 5. **The paths** ([`keep_paths`]): only those that join two parts of the net that no street joins, those that lead to
//!    a point of interest and those that leave the place; the metres stay within [`REALITY_SHARE`] times reality's.
//! 6. **The houses** ([`crate::buildings::choose`], design 6.4): all the houses of the place, chosen by the rules of the
//!    design and not by a rule of the study. A house beside a street that is in gets the side of it it stands on; a house
//!    whose street the study left out stands in the yard of its block, as the design keeps a house that stands beside no
//!    street. The study neither adds a house to the choice nor takes one away: what changes the count is the ground the
//!    placement finds, not the choice.
//!
//! Only the lines of real streets are used, so the place stays recognisable; no street is invented. Every street of the
//! net is joined to the start net by construction, since a candidate is the cheapest chain from it — and
//! `every_chain_the_study_adds_begins_at_the_net` in `tests/buildings_street_net.rs` proves it, the property test the
//! brief of Task 21e asks for.
//!
//! Nothing here is called by [`crate::buildings::plan`]: the study is `building-check street-net`, and its figures and its
//! pictures are in `docs/research/2026-12-30-town-street-net.md`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use super::apart::{LANDMARK_REACH_M, STREET_APART_M, parts_of};
use super::narrow::TOUCH_M;
use super::served::{Lines, SERVED_M, StreetClass, at_lot};
use super::{
    Extent, INSIDE_M, Places, RoadChanges, RoadRule, apply, level_crossings, real_rect, sum,
};
use crate::buildings::group::{Group, GroupKind, Role};
use crate::buildings::read::Site;
use crate::buildings::{
    Candidate, GAP_M, built_up_m2, choose, feet, front_m, settle, side_lengths,
};
use crate::catalog::{Family, LineKind};
use crate::features::{Feature, FeatureKind};
use crate::flat::{LIMIT, Point, Rect, segment_distance};
use crate::lot::LotArea;
use crate::project::Scale;
use crate::roadnet::{RoadGraph, Stretch, bounds, polyline_length};

/// A place of the study keeps at most this many times the street metres per hectare of map that it has per hectare in
/// reality, and the same for the paths: the hard limit of Task 21e's brief, and the figure reality answers with.
pub const REALITY_SHARE: f64 = 1.25;

/// The way along the net between two of its ends that is this many times their distance apart, and longer than
/// [`LOOP_MIN_M`] map metres, is closed with a real street.
pub const LOOP_TIMES: f64 = 4.0;

/// A detour shorter than this, in map metres, is no detour of a place and is left alone.
pub const LOOP_MIN_M: f64 = 300.0;

/// Two ends of the net further apart than this, in map metres, are no neighbours to close a loop between: a street that
/// long is less a loop than a new way through the place.
pub const LOOP_LOOK_M: f64 = 400.0;

/// How near a kept street has to come to a lot to count as its access, in map metres.
const LOT_REACH_M: f64 = 10.0;

/// How far a road of a place is taken from the houses when the density of reality is measured: the cell the streets of a
/// place are counted in, in map metres, as `building-check judge` counts them.
pub const HOMES_CELL_M: f64 = 40.0;

/// What ended the growing of the streets of a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ending {
    /// No candidate was left that brought a house.
    NoHouse,
    /// The ground the houses of the net cover reached the budget of design 6.4.
    Ground,
    /// The street metres reached [`REALITY_SHARE`] times what reality has.
    StreetMetres,
    /// Every candidate that brought a house ran closer to a street already in than [`STREET_APART_M`] allows.
    TooClose,
    /// The place had no street that is out at all.
    NothingToAdd,
}

impl Ending {
    /// The name of the reason in a report.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::NoHouse => "no house",
            Self::Ground => "the ground",
            Self::StreetMetres => "the street metres",
            Self::TooClose => "the distance to a street that is in",
            Self::NothingToAdd => "nothing to add",
        }
    }
}

/// What the study grew for one village or town.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceNet {
    /// The group of the place: its index into [`crate::buildings::groups`].
    pub group: usize,
    /// What it is: a village or a town.
    pub kind: GroupKind,
    /// Its built-up ground, in map hectares.
    pub ha: f64,
    /// The same ground in real hectares: what a density per hectare of reality is measured against.
    pub real_ha: f64,
    /// The metres of street of the net near the houses of the place, in map metres.
    pub street_m: f64,
    /// The hard limit of the study: [`REALITY_SHARE`] times the street metres per hectare reality has.
    pub street_budget_m: f64,
    /// The metres of the start net alone, before anything was added.
    pub street_start_m: f64,
    /// The same metres by the reason a stretch stays: the user, a bridge, a roundabout, a main road, a level crossing, a
    /// lot, or a street that leads through the place.
    pub start_by: BTreeMap<&'static str, f64>,
    /// The same for the paths.
    pub path_m: f64,
    /// The hard limit of the paths.
    pub path_budget_m: f64,
    /// The ground the outlines of the houses the choice keeps cover, in map m².
    pub ground_m2: f64,
    /// The budget of design 6.4: the density times the built-up ground of the place, in map m².
    pub ground_budget_m2: f64,
    /// How many of its buildings the choice keeps beside a street of the net.
    pub chosen: usize,
    /// What ended the growing of its streets.
    pub ended: Ending,
    /// How many of its landmarks the net reaches.
    pub landmarks: usize,
    /// How many lots of the place hold a street of the net.
    pub lots: usize,
    /// The metres of street at a lot in the place, in map metres: what the study takes away and the design may not.
    pub lot_roads_m: f64,
    /// The candidates a street already in stood too near to.
    pub too_close: usize,
    /// The loops the study closed with a real street.
    pub loops: usize,
    /// The metres the loops added, in map metres.
    pub loop_m: f64,
    /// How many of its buildings have a street of the net within the reach of a street.
    pub served: usize,
}

/// What the study grew for the whole map.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GrownNet {
    /// One entry per village and town, the largest place first.
    pub places: Vec<PlaceNet>,
    /// The streets of the places that go and the paths that go, for [`super::apply`] and [`super::cut_driveways`].
    pub changes: RoadChanges,
    /// The stretches of the net, by index into the graph.
    pub kept: BTreeSet<usize>,
    /// The paths of the net, by index into the features.
    pub kept_paths: BTreeSet<usize>,
    /// The buildings the net was grown for, by index into the sites of the map.
    pub chosen: BTreeSet<usize>,
}

/// What [`grown_net`] reads: the buildings, the roads and the lots, and what design 6.4 spends on the ground.
pub struct NetInput<'a> {
    /// The buildings of OpenStreetMap.
    pub sites: &'a [Site],
    /// Their groups, as [`crate::buildings::groups`] found them.
    pub groups: &'a [Group],
    /// The part each building plays.
    pub roles: &'a [Role],
    /// The class of each way.
    pub classes: &'a BTreeMap<i64, StreetClass>,
    /// The ways and paths the graph is made of.
    pub features: &'a [Feature],
    /// The lots: no rule changes a road at one, and a lot's access is a street.
    pub lots: &'a [LotArea],
    /// The scale of the map.
    pub scale: &'a Scale,
    /// The side of a terrain cell, in map metres.
    pub cell_m: f64,
    /// The share of the built-up ground design 6.4 lets the houses cover.
    pub density: f64,
    /// The outline of the provisional model of each building at its place on the map (design 6.5), by index into
    /// `sites`: what design 6.4 counts against the budget and what a row of 6.7 has to fit. `None` for a building with no
    /// model; the outline of the building itself at its place is used for one that is missing.
    pub outlines: &'a [Option<Rect>],
}

/// The outline a building is counted with: that of its provisional model, or the building's own.
fn outline_of(input: &NetInput<'_>, site: usize) -> Option<Rect> {
    match input.outlines.get(site).copied().flatten() {
        Some(rect) => Some(rect),
        None => input.sites.get(site).map(|one| one.rect),
    }
}

/// Grows the street net of every village and town of `graph` up from its main roads, and fills `out` with what goes:
/// every street of a place that is not in the net, and every path that is not.
///
/// At 1:1 and above nothing changes and the answer is empty: there a place has the streets per hectare it has in reality.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "the whole study of one map, in the order the module doc gives it"
)]
pub fn grown_net(graph: &RoadGraph, input: &NetInput<'_>, out: &mut RoadChanges) -> GrownNet {
    let mut grown = GrownNet::default();
    if input.scale.horizontal >= 1.0 {
        return grown;
    }
    let places = spaces(input);
    if places.is_empty() {
        return grown;
    }
    let owner = owners(graph, &places, input.scale.horizontal);
    let crossings = level_crossings(graph);
    // the roads that stay whatever the study does: what no rule may touch, a level crossing's road, and the ways of no
    // place of the map at all. A road at a lot is not one of them: a lot holds one of its own (Task 21e's brief), and
    // `lots` joins it.
    let mut kept: Vec<bool> = (0..graph.stretches.len()).map(|_| false).collect();
    for (i, s) in graph.stretches.iter().enumerate() {
        let stay = s.family.line_kind() != LineKind::Road
            || owner.get(i).copied().flatten().is_none()
            || must_stay(s)
            || crossings.contains_key(&i);
        if let Some(slot) = kept.get_mut(i) {
            *slot = stay;
        }
    }
    let reach = reach_of(graph, input);
    let streets_of = streets_of(&reach);
    let mut served: BTreeSet<usize> = (0..input.sites.len())
        .filter(|&i| served_by(&reach, &kept, i))
        .collect();
    let (map_homes, real_homes) = homes(input);
    let earth = earth(input, &real_homes);
    let n = input.groups.len();
    let mut grown_places: Vec<PlaceNet> = Vec::new();
    for group in places_by_size(input) {
        let mine: Vec<usize> = (0..graph.stretches.len())
            .filter(|&i| owner.get(i).copied().flatten() == Some(group))
            .collect();
        let mut net = start_of(input, &earth, group);
        let stay = start_net(graph, &kept, &mine);
        for &s in &stay {
            keep(&mut kept, &streets_of, &mut served, s);
        }
        for &i in &mine {
            if kept.get(i) != Some(&true) {
                continue;
            }
            let Some(s) = graph.stretches.get(i) else {
                continue;
            };
            let reason = if must_stay(s) {
                if matches!(s.family, Family::Asf1 | Family::Asf2) {
                    "main road"
                } else if s.held {
                    "user"
                } else if s.bridge || s.tunnel {
                    "bridge"
                } else {
                    "roundabout"
                }
            } else if crossings.contains_key(&i) {
                "level crossing"
            } else if stay.contains(&i) {
                "through"
            } else {
                "left as it is"
            };
            let length = length_of(graph, i);
            net.street_start_m += length;
            *net.start_by.entry(reason).or_default() += length;
        }
        // the streets of the start net as the figures of a place count them: near its houses
        let measure = places
            .iter()
            .find(|one| one.group == group)
            .map(|space| Measure {
                graph,
                homes: &map_homes,
                places: n,
                space,
                group,
            });
        if let Some(measure) = &measure {
            net.street_m = measure.street_m(&kept);
        }
        if !mine.is_empty() {
            net.landmarks = join(
                graph,
                input,
                &reach,
                &mut kept,
                &streets_of,
                &mut served,
                &mine,
                group,
            );
            lots(
                graph,
                input,
                &places,
                &mut kept,
                &streets_of,
                &mut served,
                &mine,
                group,
                &mut net,
            );
            if let Some(measure) = &measure {
                grow(
                    graph,
                    input,
                    &streets_of,
                    &mut served,
                    &mine,
                    &mut kept,
                    &mut net,
                    measure,
                );
            }
            let (loops, loop_m) = close_loops(graph, &mine, &mut kept, &streets_of, &mut served);
            net.loops = loops;
            net.loop_m = loop_m;
        }
        grown_places.push(net);
    }
    // the streets that go, and the network as the rest of the design reads it
    for (i, s) in graph.stretches.iter().enumerate() {
        if kept.get(i) == Some(&true) || owner.get(i).copied().flatten().is_none() {
            continue;
        }
        out.stretches.entry(s.id.clone()).or_default().extent =
            Some((RoadRule::StreetNet, Extent::Remove));
    }
    let net_graph = apply(graph, out);
    let paths = keep_paths(input, &places, &net_graph, &mut grown_places, out);
    // the figures every place is measured by, as `building-check judge` measures them
    let kept_roads: Vec<&[Point]> = graph
        .stretches
        .iter()
        .enumerate()
        .filter(|(i, s)| kept.get(*i) == Some(&true) && s.family.line_kind() == LineKind::Road)
        .map(|(_, s)| s.points.as_slice())
        .collect();
    let kept_lines: Vec<&[Point]> = input
        .features
        .iter()
        .enumerate()
        .filter(|(i, _)| paths.contains(i))
        .map(|(_, f)| f.points.as_slice())
        .collect();
    let street_map = metres_near(&kept_roads, &map_homes, 1.0, n);
    let path_map = metres_near(&kept_lines, &map_homes, 1.0, n);
    for place in &mut grown_places {
        place.street_m = street_map.get(place.group).copied().unwrap_or(0.0);
        place.path_m = path_map.get(place.group).copied().unwrap_or(0.0);
        place.served = members(input, place.group)
            .iter()
            .filter(|&&i| served_by(&reach, &kept, i))
            .count();
        place.lots = lots_of(input, &places, place.group, &kept, graph, &owner);
        place.lot_roads_m = (0..graph.stretches.len())
            .filter(|&i| owner.get(i).copied().flatten() == Some(place.group))
            .filter_map(|i| graph.stretches.get(i))
            .filter(|s| {
                input
                    .lots
                    .iter()
                    .any(|lot| at_lot(lot, &s.points, LOT_REACH_M))
            })
            .map(|s| polyline_length(&s.points))
            .sum();
    }
    let chosen = choose_houses(input, &net_graph, &mut grown_places);
    grown.places = grown_places;
    grown.kept = (0..graph.stretches.len())
        .filter(|&i| kept.get(i) == Some(&true))
        .collect();
    grown.kept_paths = paths;
    grown.chosen = chosen;
    grown.changes = out.clone();
    grown
}

/// The villages and towns of the map, the largest first.
fn places_by_size(input: &NetInput<'_>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..input.groups.len())
        .filter(|&g| {
            input
                .groups
                .get(g)
                .is_some_and(|group| matches!(group.kind, GroupKind::Village | GroupKind::Town))
        })
        .collect();
    order.sort_by(|&a, &b| {
        let size = |g: usize| input.groups.get(g).map_or(0, |group| group.members.len());
        size(b).cmp(&size(a)).then(a.cmp(&b))
    });
    order
}

/// Keeps a street of the net: the houses beside it are served from now on.
fn keep(
    kept: &mut [bool],
    streets_of: &BTreeMap<usize, Vec<(usize, f64)>>,
    served: &mut BTreeSet<usize>,
    s: usize,
) {
    if let Some(slot) = kept.get_mut(s) {
        *slot = true;
    }
    for &(site, _) in streets_of.get(&s).into_iter().flatten() {
        served.insert(site);
    }
}

/// Whether no rule of the study may change a stretch for a reason other than a lot: a way the user holds, a bridge, a
/// tunnel, a roundabout, a main road.
fn must_stay(s: &Stretch) -> bool {
    s.held
        || s.bridge
        || s.tunnel
        || s.roundabout
        || matches!(s.family, Family::Asf1 | Family::Asf2)
}

/// Joins every lot of `group` to the net by the cheapest way over the real streets that are out: a lot holds one street,
/// not all of its roads. Counts the lots it joined into `net`.
#[expect(
    clippy::too_many_arguments,
    reason = "the net of one place, the streets that are in, and the figures it fills"
)]
fn lots(
    graph: &RoadGraph,
    input: &NetInput<'_>,
    places: &[Space],
    kept: &mut [bool],
    streets_of: &BTreeMap<usize, Vec<(usize, f64)>>,
    served: &mut BTreeSet<usize>,
    mine: &[usize],
    group: usize,
    net: &mut PlaceNet,
) {
    let Some(space) = places.iter().find(|one| one.group == group) else {
        return;
    };
    let mut of: Vec<&LotArea> = (input.lots.iter())
        .filter(|lot| {
            lot.outer
                .first()
                .is_some_and(|&p| space.places.near(p, input.scale.horizontal))
        })
        .collect();
    of.sort_by(|a, b| a.id.cmp(&b.id));
    for lot in of {
        let Some(target) = nearest_street(graph, mine, &lot.outer) else {
            continue;
        };
        if kept.get(target) == Some(&true) {
            net.lots += 1;
            continue;
        }
        let ways = Ways::new(graph, kept, mine);
        let Some(chain) = ways.chain(target) else {
            continue;
        };
        for s in chain {
            keep(kept, streets_of, served, s);
        }
        if kept.get(target) == Some(&true) {
            net.lots += 1;
        }
    }
}

/// The street of a place nearest to a ring, by the least distance between their segments.
#[expect(
    clippy::many_single_char_names,
    reason = "the ends of two segments are a, b and c, d"
)]
fn nearest_street(graph: &RoadGraph, mine: &[usize], ring: &[Point]) -> Option<usize> {
    let (low, high) = bounds(ring);
    let mut best: Option<(f64, usize)> = None;
    for &i in mine {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        let (one, two) = bounds(&s.points);
        let apart = two.0 < low.0 - 200.0
            || one.0 > high.0 + 200.0
            || two.1 < low.1 - 200.0
            || one.1 > high.1 + 200.0;
        if apart {
            continue;
        }
        let mut close = f64::INFINITY;
        for pair in ring.windows(2) {
            let &[a, b] = pair else { continue };
            for run in s.points.windows(2) {
                let &[c, d] = run else { continue };
                let met = segment_distance(a, c, d)
                    .min(segment_distance(b, c, d))
                    .min(segment_distance(c, a, b))
                    .min(segment_distance(d, a, b));
                close = close.min(met);
            }
        }
        if best.is_none_or(|(was, _)| close < was) {
            best = Some((close, i));
        }
    }
    best.map(|(_, i)| i)
}

/// The start of one place: its ground and its three budgets.
fn start_of(input: &NetInput<'_>, earth: &Earth, group: usize) -> PlaceNet {
    let one = input.groups.get(group);
    let members = one.map(|group| group.members.clone()).unwrap_or_default();
    let kind = one.map_or(GroupKind::Single, |group| group.kind);
    let ha = built_up_m2(input.sites, &members, &|_| false) / 10_000.0;
    let horizontal = input.scale.horizontal;
    let real_ha = ha / (horizontal * horizontal);
    PlaceNet {
        group,
        kind,
        ha,
        real_ha,
        street_m: 0.0,
        street_budget_m: REALITY_SHARE * earth.street(group, real_ha) * ha,
        street_start_m: 0.0,
        start_by: BTreeMap::new(),
        path_m: 0.0,
        path_budget_m: REALITY_SHARE * earth.path(group, real_ha) * ha,
        ground_m2: 0.0,
        ground_budget_m2: input.density * ha * 10_000.0,
        chosen: 0,
        ended: Ending::NothingToAdd,
        landmarks: 0,
        lots: 0,
        lot_roads_m: 0.0,
        too_close: 0,
        loops: 0,
        loop_m: 0.0,
        served: 0,
    }
}

/// The street metres of a place as its figures count them: the pieces of the roads that stay whose middle lies near one
/// of its houses, set against the same ground the figures of `building-check judge` are set against.
struct Measure<'a> {
    graph: &'a RoadGraph,
    homes: &'a Homes,
    places: usize,
    space: &'a Space,
    group: usize,
}

impl Measure<'_> {
    /// The metres of street of the roads that stay, near the houses of the place.
    fn street_m(&self, kept: &[bool]) -> f64 {
        let lines: Vec<&[Point]> = self
            .graph
            .stretches
            .iter()
            .enumerate()
            .filter(|(i, s)| kept.get(*i) == Some(&true) && s.family.line_kind() == LineKind::Road)
            .filter(|(_, s)| meets(s, self.space))
            .map(|(_, s)| s.points.as_slice())
            .collect();
        metres_near(&lines, self.homes, 1.0, self.places)
            .get(self.group)
            .copied()
            .unwrap_or(0.0)
    }
}

/// Whether a stretch comes near enough to a place to count for its streets: its box meets the box of the place grown
/// by what a road counts a building at.
fn meets(s: &Stretch, space: &Space) -> bool {
    let (low, high) = bounds(&s.points);
    let wide = HOMES_CELL_M;
    !(high.0 < space.low.0 - wide
        || low.0 > space.high.0 + wide
        || high.1 < space.low.1 - wide
        || low.1 > space.high.1 + wide)
}

/// A place of the study: where its houses lie, and the box around them in map metres.
struct Space {
    group: usize,
    places: Places,
    low: Point,
    high: Point,
}

/// The villages and towns of the map, each with the places of its houses.
fn spaces(input: &NetInput<'_>) -> Vec<Space> {
    let horizontal = input.scale.horizontal;
    let mut found: Vec<Space> = Vec::new();
    for group in places_by_size(input) {
        let Some(one) = input.groups.get(group) else {
            continue;
        };
        let rects: Vec<Rect> = one
            .members
            .iter()
            .filter_map(|&i| input.sites.get(i))
            .map(|site| real_rect(site, horizontal))
            .collect();
        if rects.is_empty() {
            continue;
        }
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for rect in &rects {
            for corner in rect.corners() {
                low = (low.0.min(corner.0), low.1.min(corner.1));
                high = (high.0.max(corner.0), high.1.max(corner.1));
            }
        }
        // the corners are at the real places, where `Places` asks; the box is in map metres
        found.push(Space {
            group,
            places: Places::of(rects),
            low: (
                low.0 * horizontal - INSIDE_M * horizontal,
                low.1 * horizontal - INSIDE_M * horizontal,
            ),
            high: (
                high.0 * horizontal + INSIDE_M * horizontal,
                high.1 * horizontal + INSIDE_M * horizontal,
            ),
        });
    }
    found
}

/// The place of each stretch, by the longest part of it that lies in one. A stretch that lies less than half in any
/// place is of no place and is left as it is.
fn owners(graph: &RoadGraph, places: &[Space], horizontal: f64) -> Vec<Option<usize>> {
    graph
        .stretches
        .iter()
        .map(|s| {
            if s.family.line_kind() != LineKind::Road {
                return None;
            }
            let total = polyline_length(&s.points);
            if total <= 0.0 {
                return None;
            }
            let (low, high) = bounds(&s.points);
            let mut best: Option<(f64, usize)> = None;
            for space in places {
                let apart = high.0 < space.low.0
                    || low.0 > space.high.0
                    || high.1 < space.low.1
                    || low.1 > space.high.1;
                if apart {
                    continue;
                }
                let inside = sum(&space.places.along(&s.points, horizontal));
                if 2.0 * inside < total {
                    continue;
                }
                if best.is_none_or(|(was, _)| inside > was) {
                    best = Some((inside, space.group));
                }
            }
            best.map(|(_, group)| group)
        })
        .collect()
}

/// The road stretches within [`SERVED_M`] real metres of each building, with how far they are and where along them the
/// building stands.
fn reach_of(graph: &RoadGraph, input: &NetInput<'_>) -> Vec<Vec<(usize, f64)>> {
    let lines = Lines::new(
        graph
            .stretches
            .iter()
            .enumerate()
            .filter(|(_, s)| s.drivable && !s.bridge && !s.tunnel)
            .map(|(i, s)| (i, &s.points[..], (0.0, polyline_length(&s.points)))),
        input.scale.horizontal,
    );
    input
        .sites
        .iter()
        .map(|site| {
            lines
                .near(&real_rect(site, input.scale.horizontal), SERVED_M)
                .into_iter()
                .map(|(road, foot)| (road, foot.at))
                .collect()
        })
        .collect()
}

/// The buildings each stretch serves, in the order they stand along it.
fn streets_of(reach: &[Vec<(usize, f64)>]) -> BTreeMap<usize, Vec<(usize, f64)>> {
    let mut of: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
    for (site, near) in reach.iter().enumerate() {
        for &(road, at) in near {
            of.entry(road).or_default().push((site, at));
        }
    }
    for list in of.values_mut() {
        list.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        list.dedup_by_key(|one| one.0);
    }
    of
}

/// The members of a group, ascending.
fn members(input: &NetInput<'_>, group: usize) -> Vec<usize> {
    let mut list: Vec<usize> = input
        .groups
        .get(group)
        .map(|one| one.members.clone())
        .unwrap_or_default();
    list.sort_unstable();
    list
}

/// Whether a street of the net stands within [`SERVED_M`] of a building.
fn served_by(reach: &[Vec<(usize, f64)>], kept: &[bool], site: usize) -> bool {
    reach
        .get(site)
        .into_iter()
        .flatten()
        .any(|&(road, _)| kept.get(road) == Some(&true))
}

/// The streets of a place that stay before anything is added: those that lead through the place to somewhere else, that
/// is a street whose removal separates two parts of the network that both hold a road that stays.
#[expect(
    clippy::many_single_char_names,
    reason = "the ends of a stretch are u and v, the ones of the stretch that goes a and b"
)]
fn start_net(graph: &RoadGraph, kept: &[bool], mine: &[usize]) -> BTreeSet<usize> {
    let mut stay: BTreeSet<usize> = BTreeSet::new();
    if mine.len() < 2 {
        return stay;
    }
    let mut index: BTreeMap<i64, usize> = BTreeMap::new();
    for &i in mine {
        if let Some(s) = graph.stretches.get(i) {
            for node in [s.start, s.end] {
                let next = index.len();
                index.entry(node).or_insert(next);
            }
        }
    }
    // whether the part of the place a node is in holds a road that stays
    let mut stays_at: Vec<bool> = vec![false; index.len()];
    for &i in mine {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        if kept.get(i) != Some(&true) {
            continue;
        }
        for node in [s.start, s.end] {
            if let Some(&at) = index.get(&node)
                && let Some(slot) = stays_at.get_mut(at)
            {
                *slot = true;
            }
        }
    }
    for &out in mine {
        if kept.get(out) == Some(&true) {
            continue;
        }
        let Some(one) = graph.stretches.get(out) else {
            continue;
        };
        let (Some(&a), Some(&b)) = (index.get(&one.start), index.get(&one.end)) else {
            continue;
        };
        let mut roots = Roots::new(index.len());
        for &i in mine {
            if i == out {
                continue;
            }
            let Some(s) = graph.stretches.get(i) else {
                continue;
            };
            let (Some(&u), Some(&v)) = (index.get(&s.start), index.get(&s.end)) else {
                continue;
            };
            roots.join(u, v);
        }
        if roots.find(a) == roots.find(b) {
            // a way round: the place is reached by another street
            continue;
        }
        let mut holds: Vec<bool> = vec![false; index.len()];
        for (at, &stays) in stays_at.iter().enumerate() {
            if stays && let Some(slot) = holds.get_mut(roots.find(at)) {
                *slot = true;
            }
        }
        if holds.get(roots.find(a)).copied().unwrap_or(false)
            && holds.get(roots.find(b)).copied().unwrap_or(false)
        {
            stay.insert(out);
        }
    }
    stay
}

/// A union of nodes, by the root of each.
struct Roots {
    parent: Vec<usize>,
}

impl Roots {
    fn new(n: usize) -> Roots {
        Roots {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut at: usize) -> usize {
        loop {
            let up = self.parent.get(at).copied().unwrap_or(at);
            if up == at {
                return at;
            }
            at = up;
        }
    }

    fn join(&mut self, a: usize, b: usize) {
        let (one, other) = (self.find(a), self.find(b));
        if let Some(slot) = self.parent.get_mut(one.max(other)) {
            *slot = one.min(other);
        }
    }
}

/// Joins every landmark of `group` to the net by the cheapest way over the real streets that are out. Answers how many
/// of its landmarks the net reaches afterwards.
#[expect(
    clippy::too_many_arguments,
    reason = "the place, its landmarks, its streets and the houses they serve"
)]
fn join(
    graph: &RoadGraph,
    input: &NetInput<'_>,
    reach: &[Vec<(usize, f64)>],
    kept: &mut [bool],
    streets_of: &BTreeMap<usize, Vec<(usize, f64)>>,
    served: &mut BTreeSet<usize>,
    mine: &[usize],
    group: usize,
) -> usize {
    let mut count = 0;
    for i in members(input, group) {
        if input.roles.get(i).copied() != Some(Role::Landmark) {
            continue;
        }
        if served_by(reach, kept, i) {
            count += 1;
            continue;
        }
        // the street it stands nearest to, when that one is out, and the cheapest way to it from the net
        let target = reach.get(i).and_then(|near| {
            near.iter()
                .filter(|(road, _)| kept.get(*road) == Some(&false))
                .min_by(|a, b| {
                    length_of(graph, a.0)
                        .total_cmp(&length_of(graph, b.0))
                        .then(a.1.total_cmp(&b.1))
                })
                .map(|&(road, _)| road)
        });
        let Some(target) = target else {
            continue;
        };
        let ways = Ways::new(graph, kept, mine);
        let Some(chain) = ways.chain(target) else {
            continue;
        };
        for s in chain {
            keep(kept, streets_of, served, s);
        }
        if served_by(reach, kept, i) {
            count += 1;
        }
    }
    count
}

/// The length of a stretch, or zero for one that is not there.
fn length_of(graph: &RoadGraph, i: usize) -> f64 {
    graph
        .stretches
        .get(i)
        .map_or(0.0, |s| polyline_length(&s.points))
}

/// The ways from the net over the streets of a place that are out, by a search that starts at the nodes of the net.
struct Ways {
    /// How far from the net each node is, in map metres.
    dist: BTreeMap<i64, f64>,
    /// The stretch one comes along to a node, and the node before it.
    came: BTreeMap<i64, (usize, i64)>,
    /// The two ends of each stretch.
    ends: Vec<(i64, i64)>,
}

impl Ways {
    /// The ways from the nodes of the streets that are in, over `mine` — the streets of the place.
    fn new(graph: &RoadGraph, kept: &[bool], mine: &[usize]) -> Ways {
        let sources: Vec<i64> = (mine.iter())
            .filter(|&&i| kept.get(i) == Some(&true))
            .filter_map(|&i| graph.stretches.get(i))
            .flat_map(|s| [s.start, s.end])
            .collect();
        Ways::from(graph, mine, &sources)
    }

    /// The ways from `sources`, over `mine`.
    fn from(graph: &RoadGraph, mine: &[usize], sources: &[i64]) -> Ways {
        let mut at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        let ends: Vec<(i64, i64)> = graph.stretches.iter().map(|s| (s.start, s.end)).collect();
        let mut dist: BTreeMap<i64, f64> = BTreeMap::new();
        let mut waiting: BinaryHeap<Reverse<(u64, i64)>> = BinaryHeap::new();
        for &i in mine {
            let Some(s) = graph.stretches.get(i) else {
                continue;
            };
            for node in [s.start, s.end] {
                at.entry(node).or_default().push(i);
            }
        }
        for &node in sources {
            dist.insert(node, 0.0);
            waiting.push(Reverse((0.0_f64.to_bits(), node)));
        }
        let mut came: BTreeMap<i64, (usize, i64)> = BTreeMap::new();
        let mut done: BTreeSet<i64> = BTreeSet::new();
        while let Some(Reverse((_, node))) = waiting.pop() {
            if !done.insert(node) {
                continue;
            }
            let Some(&so_far) = dist.get(&node) else {
                continue;
            };
            for &i in at.get(&node).into_iter().flatten() {
                let Some(s) = graph.stretches.get(i) else {
                    continue;
                };
                let next = if s.start == node { s.end } else { s.start };
                let length = so_far + polyline_length(&s.points);
                if dist.get(&next).is_none_or(|&was| length < was) && !done.contains(&next) {
                    dist.insert(next, length);
                    came.insert(next, (i, node));
                    waiting.push(Reverse((length.to_bits(), next)));
                }
            }
        }
        Ways { dist, came, ends }
    }

    /// The chain of the streets that are out from where the search started to a node, the street of the node last.
    fn to_node(&self, node: i64) -> Vec<usize> {
        let mut chain: Vec<usize> = Vec::new();
        let mut at = node;
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        while let Some(&(stretch, prev)) = self.came.get(&at) {
            if !seen.insert(stretch) {
                break;
            }
            chain.push(stretch);
            at = prev;
        }
        chain.reverse();
        chain
    }

    /// The cheapest chain to a stretch, in the order from the net, the stretch last. `None` when the net cannot be
    /// reached from it.
    fn chain(&self, target: usize) -> Option<Vec<usize>> {
        let &(a, b) = self.ends.get(target)?;
        let start = match (self.dist.get(&a), self.dist.get(&b)) {
            (Some(&one), Some(&other)) => {
                if one <= other {
                    a
                } else {
                    b
                }
            }
            (Some(_), None) => a,
            (None, Some(_)) => b,
            (None, None) => return None,
        };
        let mut chain = self.to_node(start);
        if chain.contains(&target) {
            chain.retain(|&s| s != target);
        }
        chain.push(target);
        Some(chain)
    }
}

/// Grows the streets of a place: always the candidate with the most value per metre, until no candidate brings a house,
/// the ground reaches the budget of design 6.4, or the street metres reach the hard limit.
#[expect(
    clippy::too_many_arguments,
    reason = "the place, its streets, the houses they serve and what measures them"
)]
fn grow(
    graph: &RoadGraph,
    input: &NetInput<'_>,
    streets_of: &BTreeMap<usize, Vec<(usize, f64)>>,
    served: &mut BTreeSet<usize>,
    mine: &[usize],
    kept: &mut [bool],
    net: &mut PlaceNet,
    measure: &Measure<'_>,
) {
    let mut open: BTreeSet<usize> = mine
        .iter()
        .copied()
        .filter(|&i| kept.get(i) == Some(&false))
        .collect();
    let mut length = net.street_m;
    loop {
        if open.is_empty() {
            net.ended = Ending::NothingToAdd;
            return;
        }
        let ways = Ways::new(graph, kept, mine);
        let near = Close::of(graph, kept, mine);
        let (offers, with_houses, refused) =
            offers(graph, input, streets_of, served, kept, &ways, &near, &open);
        net.too_close = net.too_close.max(refused);
        let Some(best) = offers.into_iter().next() else {
            net.ended = if with_houses > 0 {
                Ending::TooClose
            } else {
                Ending::NoHouse
            };
            return;
        };
        // the hard limit of the streets: what the place has in reality, a quarter more
        if length > 0.0 && length + best.length_m > net.street_budget_m {
            net.ended = Ending::StreetMetres;
            return;
        }
        for &s in &best.chain {
            keep(kept, streets_of, served, s);
            open.remove(&s);
        }
        length = measure.street_m(kept);
        // the ground of design 6.4 is not a stopper: the choice of 6.4 keeps it at its budget whatever the net is, so
        // the growing ends at the street metres or at the houses, and the ground is a figure (`PlaceNet::ground_m2`).
        if length >= net.street_budget_m {
            net.ended = Ending::StreetMetres;
            return;
        }
    }
}

/// A street of the study while it is judged: what it costs and what it brings.
struct Offer {
    /// The chain from the net, the candidate itself last.
    chain: Vec<usize>,
    /// The ground the houses it brings cover, in map m².
    worth_m2: f64,
    /// The metres of the chain.
    length_m: f64,
}

impl Offer {
    /// The ground it brings per metre of street: what the study takes the most of.
    fn value(&self) -> f64 {
        if self.length_m > 0.0 {
            self.worth_m2 / self.length_m
        } else {
            0.0
        }
    }
}

/// The offers of the streets that are out, the best value per metre first, with how many candidates brought a house at
/// all and how many a street already in stood too near to.
#[expect(
    clippy::too_many_arguments,
    reason = "what a candidate of one place is judged by: the net, the streets, and what is still open"
)]
fn offers(
    graph: &RoadGraph,
    input: &NetInput<'_>,
    streets_of: &BTreeMap<usize, Vec<(usize, f64)>>,
    served: &BTreeSet<usize>,
    kept: &[bool],
    ways: &Ways,
    near: &Close,
    open: &BTreeSet<usize>,
) -> (Vec<Offer>, usize, usize) {
    let mut offers: Vec<Offer> = Vec::new();
    let mut with_houses = 0;
    let mut refused = 0;
    for &s in open {
        let Some(chain) = ways.chain(s) else {
            continue;
        };
        let worth = worth_m2(graph, input, streets_of, served, &chain);
        if worth <= 0.0 {
            continue;
        }
        with_houses += 1;
        if near.too_close(graph, &chain, &junctions_of(graph, kept, &chain)) {
            refused += 1;
            continue;
        }
        let length_m: f64 = chain.iter().map(|&i| length_of(graph, i)).sum();
        offers.push(Offer {
            chain,
            worth_m2: worth,
            length_m,
        });
    }
    offers.sort_by(|a, b| {
        b.value().total_cmp(&a.value()).then_with(|| {
            let id = |one: &Offer| {
                one.chain
                    .last()
                    .copied()
                    .map_or("", |i| graph.stretches.get(i).map_or("", |s| s.id.as_str()))
            };
            id(a).cmp(id(b))
        })
    });
    (offers, with_houses, refused)
}

/// The ground the houses of a chain cover, packed along it as a row packs them: a house that no street of the net serves
/// takes its front and the gap beside it, until the chain is full.
fn worth_m2(
    graph: &RoadGraph,
    input: &NetInput<'_>,
    streets_of: &BTreeMap<usize, Vec<(usize, f64)>>,
    served: &BTreeSet<usize>,
    chain: &[usize],
) -> f64 {
    let mut room: f64 = chain.iter().map(|&i| length_of(graph, i)).sum();
    let mut worth = 0.0;
    let mut done: BTreeSet<usize> = BTreeSet::new();
    for &s in chain {
        let here: Vec<(usize, f64)> = streets_of.get(&s).cloned().unwrap_or_default();
        for (site, _) in here {
            if served.contains(&site) || !done.insert(site) {
                continue;
            }
            let Some(rect) = outline_of(input, site) else {
                continue;
            };
            let front = front_m(&rect) + GAP_M;
            if front > room {
                continue;
            }
            room -= front;
            worth += 4.0 * rect.half.0.max(0.0) * rect.half.1.max(0.0);
        }
    }
    worth
}

/// The streets that are in, to ask whether a street that is out stands too near to one of them.
struct Close {
    tree: RTree<GeomWithData<Rectangle<[f64; 2]>, Sector>>,
}

/// A piece of a street that is in: where it runs and how wide it is built.
#[derive(Clone, Copy)]
struct Sector {
    a: Point,
    b: Point,
    half: f64,
}

impl Close {
    /// The streets of a place that are in, as the pieces a street that is out is measured against.
    fn of(graph: &RoadGraph, kept: &[bool], mine: &[usize]) -> Close {
        let mut pieces: Vec<GeomWithData<Rectangle<[f64; 2]>, Sector>> = Vec::new();
        for &i in mine {
            if kept.get(i) != Some(&true) {
                continue;
            }
            let Some(s) = graph.stretches.get(i) else {
                continue;
            };
            let half = half_width(s);
            for pair in s.points.windows(2) {
                let &[a, b] = pair else { continue };
                let low = (a.0.min(b.0), a.1.min(b.1));
                let high = (a.0.max(b.0), a.1.max(b.1));
                if [low.0, high.0, low.1, high.1]
                    .iter()
                    .any(|v| !v.is_finite() || v.abs() > LIMIT)
                {
                    continue;
                }
                pieces.push(GeomWithData::new(
                    Rectangle::from_corners([low.0, low.1], [high.0, high.1]),
                    Sector { a, b, half },
                ));
            }
        }
        Close {
            tree: RTree::bulk_load(pieces),
        }
    }

    /// Whether `chain` leaves less free ground to a street that is in than design 6.1 keeps between two streets — away
    /// from the junction it hangs on, where every street stands close to the one it joins.
    fn too_close(&self, graph: &RoadGraph, chain: &[usize], junctions: &[Point]) -> bool {
        for &i in chain {
            let Some(s) = graph.stretches.get(i) else {
                continue;
            };
            let half = half_width(s);
            for pair in s.points.windows(2) {
                let &[a, b] = pair else { continue };
                let length = (b.0 - a.0).hypot(b.1 - a.1);
                if length <= 0.0 {
                    continue;
                }
                let by = SAMPLE_M / length;
                let mut along = 0.0;
                loop {
                    let at = (a.0 + (b.0 - a.0) * along, a.1 + (b.1 - a.1) * along);
                    let at_a_junction = junctions
                        .iter()
                        .any(|&p| (at.0 - p.0).hypot(at.1 - p.1) <= STREET_APART_M + half);
                    // a street is no nearer to the one it hangs on than the junction it shares with it allows
                    if !at_a_junction {
                        let reach = STREET_APART_M + half;
                        let around = AABB::from_corners(
                            [at.0 - reach, at.1 - reach],
                            [at.0 + reach, at.1 + reach],
                        );
                        for piece in self.tree.locate_in_envelope_intersecting(around) {
                            let other = piece.data;
                            let met = segment_distance(at, other.a, other.b) - half - other.half;
                            if 2.0 * met < STREET_APART_M {
                                return true;
                            }
                        }
                    }
                    if along >= 1.0 {
                        break;
                    }
                    along = (along + by).min(1.0);
                }
            }
        }
        false
    }
}

/// How far apart a street that is out is sampled when its free ground to a street that is in is measured, in map metres.
const SAMPLE_M: f64 = 4.0;

/// Where `chain` hangs on the net: the ends of its stretches that a street which is in ends at too.
fn junctions_of(graph: &RoadGraph, kept: &[bool], chain: &[usize]) -> Vec<Point> {
    let mut ends: BTreeMap<i64, Point> = BTreeMap::new();
    for (i, s) in graph.stretches.iter().enumerate() {
        if kept.get(i) != Some(&true) {
            continue;
        }
        for (node, at) in [
            (s.start, s.points.first().copied()),
            (s.end, s.points.last().copied()),
        ] {
            if let Some(at) = at {
                ends.insert(node, at);
            }
        }
    }
    let mut found: Vec<Point> = Vec::new();
    for &i in chain {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        for node in [s.start, s.end] {
            if let Some(&at) = ends.get(&node)
                && !found.contains(&at)
            {
                found.push(at);
            }
        }
    }
    found
}

/// Half the width a stretch is built with.
fn half_width(s: &Stretch) -> f64 {
    let family = if s.small_street {
        Family::Asf3
    } else {
        s.family
    };
    family.width_m() / 2.0
}

/// Closes a loop where the way along the net between two of its ends is a detour of the place: answers how many loops
/// it closed and how many metres they are.
fn close_loops(
    graph: &RoadGraph,
    mine: &[usize],
    kept: &mut [bool],
    streets_of: &BTreeMap<usize, Vec<(usize, f64)>>,
    served: &mut BTreeSet<usize>,
) -> (usize, f64) {
    let kept_here: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|&i| kept.get(i) == Some(&true))
        .collect();
    if kept_here.len() < 2 {
        return (0, 0.0);
    }
    // how many of the streets that are in meet at each node
    let mut arms: BTreeMap<i64, usize> = BTreeMap::new();
    for &i in &kept_here {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        for node in [s.start, s.end] {
            *arms.entry(node).or_default() += 1;
        }
    }
    let ends: Vec<(i64, Point)> = (kept_here.iter())
        .filter_map(|&i| graph.stretches.get(i))
        .flat_map(|s| {
            [
                (s.start, s.points.first().copied()),
                (s.end, s.points.last().copied()),
            ]
        })
        .filter(|(node, _)| arms.get(node) == Some(&1))
        .filter_map(|(node, at)| at.map(|at| (node, at)))
        .collect();
    let out: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|&i| kept.get(i) == Some(&false))
        .collect();
    if out.is_empty() || ends.len() < 2 {
        return (0, 0.0);
    }
    let mut closed = 0;
    let mut metres = 0.0;
    let mut taken: BTreeSet<(i64, i64)> = BTreeSet::new();
    for (n, &(one, a)) in ends.iter().enumerate() {
        for &(other, b) in ends.iter().skip(n + 1) {
            if one == other || taken.contains(&(one.min(other), one.max(other))) {
                continue;
            }
            let apart = (a.0 - b.0).hypot(a.1 - b.1);
            if apart > LOOP_LOOK_M || apart <= 0.0 {
                continue;
            }
            let Some(way) = along_the_net(graph, &kept_here, one, other) else {
                continue;
            };
            if way < (LOOP_TIMES * apart).max(LOOP_MIN_M) {
                continue;
            }
            let ways = Ways::from(graph, &out, &[one]);
            if !ways.dist.contains_key(&other) {
                continue;
            }
            let chain = ways.to_node(other);
            if chain.iter().any(|&s| kept.get(s) != Some(&false)) {
                continue;
            }
            let added: f64 = chain.iter().map(|&i| length_of(graph, i)).sum();
            for s in chain {
                keep(kept, streets_of, served, s);
            }
            closed += 1;
            metres += added;
            taken.insert((one.min(other), one.max(other)));
        }
    }
    (closed, metres)
}

/// The way along the streets that are in from one node to another, in map metres.
fn along_the_net(graph: &RoadGraph, kept_here: &[usize], from: i64, to: i64) -> Option<f64> {
    let mut by_node: BTreeMap<i64, Vec<(i64, f64)>> = BTreeMap::new();
    for &i in kept_here {
        let Some(s) = graph.stretches.get(i) else {
            continue;
        };
        let length = polyline_length(&s.points);
        by_node.entry(s.start).or_default().push((s.end, length));
        by_node.entry(s.end).or_default().push((s.start, length));
    }
    let mut best: BTreeMap<i64, f64> = BTreeMap::from([(from, 0.0)]);
    let mut waiting: BinaryHeap<Reverse<(u64, i64)>> =
        BinaryHeap::from([Reverse((0.0_f64.to_bits(), from))]);
    let mut done: BTreeSet<i64> = BTreeSet::new();
    while let Some(Reverse((_, node))) = waiting.pop() {
        if !done.insert(node) {
            continue;
        }
        let Some(&so_far) = best.get(&node) else {
            continue;
        };
        if node == to {
            return Some(so_far);
        }
        for &(next, length) in by_node.get(&node).into_iter().flatten() {
            let length = so_far + length;
            if done.contains(&next) {
                continue;
            }
            if best.get(&next).is_none_or(|&was| length < was) {
                best.insert(next, length);
                waiting.push(Reverse((length.to_bits(), next)));
            }
        }
    }
    None
}

/// The paths of each place that stay; fills `out` with those that go and answers the ones that stay.
#[expect(
    clippy::too_many_lines,
    reason = "the three tests of the brief and the budget, for every path of the map in one place"
)]
fn keep_paths(
    input: &NetInput<'_>,
    places: &[Space],
    net_graph: &RoadGraph,
    grown: &mut [PlaceNet],
    out: &mut RoadChanges,
) -> BTreeSet<usize> {
    let roads = Lines::new(
        net_graph
            .stretches
            .iter()
            .enumerate()
            .filter(|(_, s)| s.family.line_kind() == LineKind::Road)
            .map(|(i, s)| (i, &s.points[..], (0.0, polyline_length(&s.points)))),
        1.0,
    );
    let parts = parts_of(net_graph);
    let landmarks: Vec<Rect> = (0..input.sites.len())
        .filter(|&i| input.roles.get(i).copied() == Some(Role::Landmark))
        .filter_map(|i| input.sites.get(i))
        .map(|site| real_rect(site, input.scale.horizontal))
        .collect();
    let mut stays: BTreeSet<usize> = BTreeSet::new();
    let mut joined: BTreeSet<usize> = BTreeSet::new();
    for (i, f) in input.features.iter().enumerate() {
        let FeatureKind::Path { width_m: width, .. } = f.kind else {
            continue;
        };
        // a driveway is rule 4's of design 6.6 and is left alone here, as in rule 6.4; and a path that no rule may cut
        // stays whole
        if input.classes.get(&f.way_id) != Some(&StreetClass::Path)
            || !path_can_change(input, f, width)
        {
            stays.insert(i);
            continue;
        }
        let Some(group) = path_owner(input, places, f) else {
            continue;
        };
        let total = polyline_length(&f.points);
        let Some(space) = places.iter().find(|one| one.group == group) else {
            continue;
        };
        // a path that leaves the place stays
        let inside = sum(&space.places.along(&f.points, input.scale.horizontal));
        if 2.0 * inside < total {
            stays.insert(i);
            continue;
        }
        let ends: Vec<Point> = [f.points.first(), f.points.last()]
            .into_iter()
            .flatten()
            .copied()
            .collect();
        let at_ends: Vec<BTreeSet<usize>> = ends
            .iter()
            .map(|&p| {
                roads
                    .near(&at_point(p), TOUCH_M)
                    .into_keys()
                    .filter_map(|road| parts.get(road).copied().flatten())
                    .collect()
            })
            .collect();
        // the only way between two parts of the net
        if let [one, other] = at_ends.as_slice()
            && !one.is_empty()
            && !other.is_empty()
            && one.is_disjoint(other)
        {
            stays.insert(i);
            joined.insert(i);
            continue;
        }
        // a dead end that leads to a point of interest
        if at_ends.iter().filter(|roads| !roads.is_empty()).count() <= 1 {
            let far = if at_ends.first().is_some_and(BTreeSet::is_empty) {
                ends.first()
            } else {
                ends.last()
            };
            // the landmarks are at their real places and the ends of the path at their places on the map
            let horizontal = input.scale.horizontal;
            if far.is_some_and(|&p| {
                let real = (p.0 / horizontal, p.1 / horizontal);
                landmarks
                    .iter()
                    .any(|rect| rect.distance(real) <= LANDMARK_REACH_M)
            }) {
                stays.insert(i);
            }
        }
    }
    // the metres of a place stay within its hard limit: the longest path that is no way between two parts goes first
    let (map_homes, _) = homes(input);
    let n = input.groups.len();
    for place in grown.iter_mut() {
        let mut order: Vec<usize> = stays
            .iter()
            .copied()
            .filter(|&i| !joined.contains(&i))
            .filter(|&i| {
                input
                    .features
                    .get(i)
                    .and_then(|f| path_owner(input, places, f))
                    == Some(place.group)
            })
            .collect();
        order.sort_by(|&a, &b| {
            let length = |i: usize| {
                input
                    .features
                    .get(i)
                    .map_or(0.0, |f| polyline_length(&f.points))
            };
            length(b).total_cmp(&length(a)).then(a.cmp(&b))
        });
        for i in order {
            let measured: Vec<&[Point]> = stays
                .iter()
                .filter_map(|&k| input.features.get(k))
                .filter(|f| path_owner(input, places, f) == Some(place.group))
                .map(|f| f.points.as_slice())
                .collect();
            let metres = metres_near(&measured, &map_homes, 1.0, n)
                .get(place.group)
                .copied()
                .unwrap_or(0.0);
            if metres <= place.path_budget_m {
                break;
            }
            stays.remove(&i);
        }
    }
    for (i, f) in input.features.iter().enumerate() {
        let FeatureKind::Path { width_m: width, .. } = f.kind else {
            continue;
        };
        if input.classes.get(&f.way_id) != Some(&StreetClass::Path) || stays.contains(&i) {
            continue;
        }
        if !path_can_change(input, f, width) || path_owner(input, places, f).is_none() {
            continue;
        }
        out.driveways.insert(f.id.clone(), Extent::Remove);
    }
    stays
}

/// Whether a path is one a rule may change: not a way the user holds, none of a lot, none at the edge of the map.
fn path_can_change(input: &NetInput<'_>, f: &Feature, width: f64) -> bool {
    let finite = f.points.iter().all(|p| p.0.is_finite() && p.1.is_finite());
    finite
        && !f.nodes.iter().any(|node| *node < 0)
        && !input.lots.iter().any(|lot| at_lot(lot, &f.points, width))
}

/// The place a path belongs to: the one the longest part of it lies in.
fn path_owner(input: &NetInput<'_>, places: &[Space], f: &Feature) -> Option<usize> {
    let total = polyline_length(&f.points);
    if total <= 0.0 {
        return None;
    }
    let mut best: Option<(f64, usize)> = None;
    for space in places {
        let inside = sum(&space.places.along(&f.points, input.scale.horizontal));
        if 2.0 * inside < total {
            continue;
        }
        if best.is_none_or(|(was, _)| inside > was) {
            best = Some((inside, space.group));
        }
    }
    best.map(|(_, group)| group)
}

/// A place, as the search for the lines near a point wants it.
fn at_point(p: Point) -> Rect {
    Rect {
        centre: p,
        along: (1.0, 0.0),
        half: (0.0, 0.0),
    }
}

/// The houses of the net, chosen by design 6.4 among all the houses of the place: those beside a street that is in get
/// the side of it they stand on, and those whose street the study left out stand in the yard of their block, as design
/// 6.4 keeps a house that stands beside no street. No house of the place is left out of the choice for the net's sake:
/// the rules of 6.4 alone decide, so that the choice is the design's and not the study's.
fn choose_houses(
    input: &NetInput<'_>,
    net_graph: &RoadGraph,
    places: &mut [PlaceNet],
) -> BTreeSet<usize> {
    let feet = feet(
        input.sites,
        input.groups,
        input.roles,
        net_graph,
        input.scale,
    );
    let side_len = side_lengths(net_graph);
    let mut chosen: BTreeSet<usize> = BTreeSet::new();
    for place in places.iter_mut() {
        let ones = members(input, place.group);
        let budget = input.density * built_up_m2(input.sites, &ones, &|_| false);
        let mut cands: Vec<Candidate> = Vec::new();
        for i in ones {
            let role = input.roles.get(i).copied().unwrap_or(Role::Main);
            // the side of a street that is in, or none at all: the yard of the block
            let foot = feet.get(i).cloned().flatten();
            let Some(rect) = outline_of(input, i) else {
                continue;
            };
            cands.push(Candidate {
                site: i,
                role,
                wanted: false,
                outline: rect,
                front_m: front_m(&rect),
                foot,
            });
        }
        if cands.is_empty() {
            continue;
        }
        let mut keeps = choose(&cands, input.sites, budget, &side_len, GAP_M);
        settle(&mut keeps, &cands, input.sites, budget, &side_len, GAP_M);
        let mut ground = 0.0;
        for (at, cand) in cands.iter().enumerate() {
            if keeps.get(at) != Some(&true) {
                continue;
            }
            chosen.insert(cand.site);
            ground += 4.0 * cand.outline.half.0.max(0.0) * cand.outline.half.1.max(0.0);
        }
        place.chosen = cands
            .iter()
            .enumerate()
            .filter(|(at, _)| keeps.get(*at) == Some(&true))
            .count();
        place.ground_m2 = ground;
    }
    chosen
}

/// How many lots of a place hold a street of the net that is its access.
fn lots_of(
    input: &NetInput<'_>,
    places: &[Space],
    group: usize,
    kept: &[bool],
    graph: &RoadGraph,
    owner: &[Option<usize>],
) -> usize {
    let Some(space) = places.iter().find(|one| one.group == group) else {
        return 0;
    };
    let mine: Vec<&Stretch> = (0..graph.stretches.len())
        .filter(|&i| kept.get(i) == Some(&true) && owner.get(i).copied().flatten() == Some(group))
        .filter_map(|i| graph.stretches.get(i))
        .collect();
    input
        .lots
        .iter()
        .filter(|lot| {
            lot.outer
                .first()
                .is_some_and(|&p| space.places.near(p, input.scale.horizontal))
        })
        .filter(|lot| mine.iter().any(|s| at_lot(lot, &s.points, LOT_REACH_M)))
        .count()
}

/// The buildings of the places, bucketed, so that the pieces of a road near one are found fast.
pub struct Homes {
    cells: BTreeMap<(i64, i64), Vec<(usize, Rect)>>,
}

impl Homes {
    /// `places` pairs a place with the outline of one of its buildings, in the metres the question is asked in.
    #[must_use]
    pub fn new(places: &[(usize, Rect)]) -> Homes {
        let mut cells: BTreeMap<(i64, i64), Vec<(usize, Rect)>> = BTreeMap::new();
        for &(place, rect) in places {
            let (x, y) = rect.centre;
            if x.abs() <= LIMIT && y.abs() <= LIMIT {
                cells
                    .entry((homes_cell(x), homes_cell(y)))
                    .or_default()
                    .push((place, rect));
            }
        }
        Homes { cells }
    }

    /// The place whose building is nearest to `p`, if one is no further than [`HOMES_CELL_M`].
    #[must_use]
    pub fn near(&self, p: Point) -> Option<usize> {
        self.near_with(p, HOMES_CELL_M)
    }

    /// The same within `reach`: the metres the map and reality are measured in are not the same, and a reach that is the
    /// same on the map and in reality has to say which of them it means.
    #[must_use]
    pub fn near_with(&self, p: Point, reach: f64) -> Option<usize> {
        let (x, y) = (homes_cell(p.0), homes_cell(p.1));
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(place, rect) in self.cells.get(&(x + dx, y + dy)).into_iter().flatten() {
                    let away = rect.distance(p);
                    if away <= reach && best.is_none_or(|(own, _)| away < own) {
                        best = Some((away, place));
                    }
                }
            }
        }
        best.map(|(_, place)| place)
    }
}

/// The cell of a place, [`HOMES_CELL_M`] a side.
fn homes_cell(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a cell of a map of at most 1e9 metres"
    )]
    let at = (v / HOMES_CELL_M).floor() as i64;
    at
}

/// The metres of `lines` near the buildings of each place, counted for every piece of a line whose middle lies no further
/// than [`HOMES_CELL_M`] from a building. `scale` takes the lines from the map to reality, where a map metre is `scale`
/// real metres.
#[must_use]
pub fn metres_near(lines: &[&[Point]], homes: &Homes, scale: f64, places: usize) -> Vec<f64> {
    metres_near_with(lines, homes, scale, places, HOMES_CELL_M)
}

/// The same with a reach of its own: how near a house a piece of a line has to be to count as its street, in the metres
/// `homes` is in.
///
/// The reach is a distance of the map, so it is [`HOMES_CELL_M`] there and [`HOMES_CELL_M`] over the scale in reality,
/// where the same metres are more metres. With one number for both, reality's street metres come out half of what they
/// are at 1:2, and the hard limit of the study with them.
#[must_use]
pub fn metres_near_with(
    lines: &[&[Point]],
    homes: &Homes,
    scale: f64,
    places: usize,
    reach: f64,
) -> Vec<f64> {
    let mut metres = vec![0.0; places];
    for line in lines {
        for pair in line.windows(2) {
            let &[a, b] = pair else { continue };
            let (a, b) = ((a.0 / scale, a.1 / scale), (b.0 / scale, b.1 / scale));
            let middle = (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1));
            if let Some(place) = homes.near_with(middle, reach)
                && let Some(slot) = metres.get_mut(place)
            {
                *slot += (b.0 - a.0).hypot(b.1 - a.1);
            }
        }
    }
    metres
}

/// The houses of the places at their places on the map and in reality, for [`metres_near`].
fn homes(input: &NetInput<'_>) -> (Homes, Homes) {
    let horizontal = input.scale.horizontal;
    let mut on_map: Vec<(usize, Rect)> = Vec::new();
    let mut in_reality: Vec<(usize, Rect)> = Vec::new();
    for (group, one) in input.groups.iter().enumerate() {
        if !matches!(one.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        for &i in &one.members {
            let Some(site) = input.sites.get(i) else {
                continue;
            };
            on_map.push((group, site.rect));
            in_reality.push((group, real_rect(site, horizontal)));
        }
    }
    (Homes::new(&on_map), Homes::new(&in_reality))
}

/// Reality's metres of street and of path per hectare of each place, as `building-check judge` measures them.
struct Earth {
    street_real: Vec<f64>,
    path_real: Vec<f64>,
}

impl Earth {
    /// Reality's street metres per hectare of `real_ha` for a place.
    fn street(&self, group: usize, real_ha: f64) -> f64 {
        if real_ha > 0.0 {
            self.street_real.get(group).copied().unwrap_or(0.0) / real_ha
        } else {
            0.0
        }
    }

    /// The same for the paths.
    fn path(&self, group: usize, real_ha: f64) -> f64 {
        if real_ha > 0.0 {
            self.path_real.get(group).copied().unwrap_or(0.0) / real_ha
        } else {
            0.0
        }
    }
}

/// Reality's metres of street and of path of every place, from the map's own lines taken back to their real places.
fn earth(input: &NetInput<'_>, real_homes: &Homes) -> Earth {
    let roads: Vec<&[Point]> = input
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Road { .. }))
        .map(|f| f.points.as_slice())
        .collect();
    let paths: Vec<&[Point]> = input
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { .. }))
        .map(|f| f.points.as_slice())
        .collect();
    let n = input.groups.len();
    // the reach of the map, taken into the metres of reality: the same ground on the map and in reality, so that the
    // hard limit of a place is the limit of the same measurement
    let reach = HOMES_CELL_M / input.scale.horizontal;
    Earth {
        street_real: metres_near_with(&roads, real_homes, input.scale.horizontal, n, reach),
        path_real: metres_near_with(&paths, real_homes, input.scale.horizontal, n, reach),
    }
}
