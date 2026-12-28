// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The numbers of the buildings, the `buildings` section of `build/report.json` (design 6.10): how many buildings
//! OpenStreetMap has on the map and what became of them, by kind of group and in total, the landmarks that were
//! dropped by name, every building that does not stand (the list a user copies an id from to want one back), how far
//! those that stand were moved, the largest step and gap, the models used, the earth moved, the roads the plan changed
//! and what the walls made of the driveways.
//!
//! A pure function of the plan, what stands and the roads as the plan read them: the same input gives the same
//! section, and every number is rounded to two digits so that the JSON holds none of them as NaN or infinity.
//!
//! `read = placed + dropped` holds for every kind of group and in total, because every building of OpenStreetMap is
//! either chosen and placed or dropped. A building that stands by an edit alone, without one in OpenStreetMap, is
//! `user_only` beside those numbers, not among them.

use std::collections::BTreeMap;

use super::ground::{EarthReport, move_max_m};
use super::network::{Extent, RoadRule, WallCuts};
use super::plan::{BuildingPlan, DropReason};
use super::read::{Site, SkippedSites};
use super::stage::PlacedBuilding;
use super::{BuildingId, Group, GroupKind, Role, name_of};
use crate::features::{Feature, FeatureKind};
use crate::roadnet::{RoadGraph, polyline_length};

/// What [`report`] reads: the plan, the buildings that stand, what became of the rest, the earth they moved and the
/// roads as the plan read them. Everything empty, and no plan, gives the section of a build with nothing to build.
pub struct ReportInput<'a> {
    /// What the plan chose; `None` when the stage had nothing to build.
    pub plan: Option<&'a BuildingPlan<'a>>,
    /// The buildings that stand, by id and then by slot: a palace is one building of several parts.
    pub buildings: &'a [PlacedBuilding],
    /// The buildings that do not stand and why, by id.
    pub dropped: &'a [(BuildingId, DropReason)],
    /// What shaping the ground for them moved.
    pub earth: EarthReport,
    /// How far the ground under each building that stands was moved ([`super::ground::pads_moved`]), in metres by
    /// building id: the readings the count of the pads near their limit comes from, the same ones the finding of a pad
    /// at its limit reads.
    pub pads: &'a BTreeMap<BuildingId, f64>,
    /// The buildings of OpenStreetMap, in the order the plan read them.
    pub sites: &'a [Site],
    /// What is none of the buildings at all.
    pub skipped: SkippedSites,
    /// How many buildings stand by an edit alone, without a building in OpenStreetMap.
    pub user_only: usize,
    /// The features as the plan read them, before the driveways are cut: the metres of the driveways come from them.
    pub features: &'a [Feature],
    /// The road graph of those features: the length of a stretch the plan removed.
    pub graph: &'a RoadGraph,
    /// What the walls of the buildings that stand made of the driveways ([`super::network::cut_at_walls`]).
    pub walls: WallCuts,
}

/// The numbers of the stage: the `buildings` section of `build/report.json`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct BuildingReport {
    /// What became of the buildings of OpenStreetMap, by kind of group.
    pub groups: Groups,
    /// The buildings of OpenStreetMap on the map.
    pub read: usize,
    /// Those that stand; a palace counts once.
    pub placed: usize,
    /// Those that do not stand, for every reason including `not_yet`.
    pub dropped: usize,
    /// What is none of the buildings at all.
    pub skipped: Skipped,
    /// The buildings that stand by an edit alone, without a building in OpenStreetMap.
    pub user_only: usize,
    /// The landmarks that were dropped, and the buildings the user wanted back that were.
    pub landmarks_dropped: Vec<Landmark>,
    /// Every building that does not stand and is not `not_yet`, sorted by id.
    pub dropped_buildings: Vec<Dropped>,
    /// How far the buildings that stand were moved from their wish.
    pub moved: Moved,
    /// The widest gap under a foundation.
    pub gap_m: Worst,
    /// The highest step at a door.
    pub step_m: Worst,
    /// The models used, by path.
    pub models: Vec<Model>,
    /// What shaping the ground moved.
    pub earth: Earth,
    /// The metres the plan changed on the roads, by rule.
    pub roads: BTreeMap<String, f64>,
    /// What the plan and the walls made of the driveways.
    pub driveways: Driveways,
}

/// The buildings of each kind of group.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct Groups {
    /// A building on its own.
    pub single: GroupCounts,
    /// A farm or a hamlet.
    pub farm: GroupCounts,
    /// A village.
    pub village: GroupCounts,
    /// A town.
    pub town: GroupCounts,
}

/// What became of the buildings of one kind of group.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GroupCounts {
    /// The groups of this kind.
    pub groups: usize,
    /// The buildings of OpenStreetMap in them.
    pub read: usize,
    /// Those the plan chose.
    pub chosen: usize,
    /// Those that stand.
    pub placed: usize,
    /// Those that do not stand, by reason; every reason of [`DropReason::ALL`], also those with 0.
    pub dropped: BTreeMap<String, usize>,
}

impl Default for GroupCounts {
    /// Zeros, with every reason of [`DropReason::ALL`] in the list: the numbers of a kind of group that has nothing.
    fn default() -> Self {
        GroupCounts {
            groups: 0,
            read: 0,
            chosen: 0,
            placed: 0,
            dropped: DropReason::ALL
                .iter()
                .map(|reason| (reason.id().to_string(), 0))
                .collect(),
        }
    }
}

/// What is none of the buildings at all, by reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Skipped {
    /// Under 12 m².
    pub small: usize,
    /// A roof, a carport, a ruin and the like.
    pub kind: usize,
    /// No ring can be made of it.
    pub broken: usize,
    /// Its centre is not on the map.
    pub outside: usize,
    /// The same building as another one.
    pub double: usize,
}

/// A landmark that was dropped.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct Landmark {
    /// `way/7` or `relation/7`.
    pub id: String,
    /// Its `name` tag, if it has one.
    pub name: Option<String>,
    /// Why it does not stand, as [`DropReason::id`].
    pub reason: String,
}

/// A building that does not stand.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct Dropped {
    /// `way/7` or `relation/7`: the id a user copies to want the building back.
    pub id: String,
    /// The kind of group it is in.
    pub kind: String,
    /// Why it does not stand, as [`DropReason::id`].
    pub reason: String,
}

/// How far the buildings that stand were moved from their wish.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
pub struct Moved {
    /// Those that stand more than a metre from their wish.
    pub over_1_m: usize,
    /// The median of all of them, in metres.
    pub median_m: f64,
    /// The 95th percentile, in metres.
    pub p95_m: f64,
    /// The largest, in metres.
    pub largest_m: f64,
}

/// The largest of something, with the building it was at.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct Worst {
    /// The building, `way/7` or `relation/7`; `None` when nothing was measured.
    pub id: Option<String>,
    /// The metres, to two digits.
    pub m: f64,
}

/// A model of the catalogue and how often it is used.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct Model {
    /// The path of the model.
    pub path: String,
    /// How many parts of the buildings that stand are of it.
    pub count: usize,
}

/// What shaping the ground for the buildings moved.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
pub struct Earth {
    /// Buildings the ground was changed for.
    pub pads: usize,
    /// Those whose ground was moved by more than their limit less 0.5 m: the ones the finding of a pad at its limit
    /// (0.1 m below the limit) is for, and the many beside them that are shaped up to their limit on a slope.
    pub near_limit: usize,
    /// Earth taken away, in cubic metres of the map.
    pub cut_m3: f64,
    /// Earth brought.
    pub fill_m3: f64,
    /// The largest change of a height, in metres.
    pub worst_m: f64,
}

/// How near to its limit a pad is when the report counts it as shaped up to it, in metres: the finding of a pad at its
/// limit is for the ones with less than 0.1 m left.
const NEAR_LIMIT_M: f64 = 0.5;

/// How many buildings stand whose ground was moved by more than their limit less 0.5 m: the pads shaped up to their
/// limit, told as a finding only where less than 0.1 m is left.
fn near_their_limit(input: &ReportInput<'_>, index: &BTreeMap<BuildingId, usize>) -> usize {
    let mut by_user: BTreeMap<BuildingId, bool> = BTreeMap::new();
    for building in input.buildings {
        *by_user.entry(building.id).or_default() |= building.by_user;
    }
    input
        .pads
        .iter()
        .filter(|(id, moved)| {
            let landmark = input
                .plan
                .and_then(|plan| index.get(*id).map(|&i| plan.roles.get(i).copied()))
                .flatten()
                == Some(Role::Landmark);
            let limit = move_max_m(landmark, by_user.get(*id).copied().unwrap_or(false));
            **moved > limit - NEAR_LIMIT_M
        })
        .count()
}

/// What the plan and the walls made of the driveways.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
pub struct Driveways {
    /// The driveways the plan keeps whole.
    pub kept: usize,
    /// Their metres.
    pub kept_m: f64,
    /// The driveways the plan takes away.
    pub removed: usize,
    /// The driveways the plan cuts.
    pub cut: usize,
    /// The metres that stay of them.
    pub cut_m: f64,
    /// The driveways a wall of a building cut.
    pub at_wall: usize,
    /// The driveways a wall took away altogether.
    pub gone_at_wall: usize,
}

/// `value` to two digits, and 0 for a value that is no number.
fn two(value: f64) -> f64 {
    if value.is_finite() {
        (value * 100.0).round() / 100.0
    } else {
        0.0
    }
}

/// The names of what is none of the buildings, from the count of each reason.
fn skipped_of(skipped: SkippedSites) -> Skipped {
    Skipped {
        small: skipped.small,
        kind: skipped.kind,
        broken: skipped.broken,
        outside: skipped.outside,
        double: skipped.double,
    }
}

/// The kind of group each site is in, in the order of the sites: a site of no group counts as a single one.
fn kinds_of(sites: &[Site], groups: &[Group]) -> Vec<GroupKind> {
    let mut found = vec![GroupKind::Single; sites.len()];
    for group in groups {
        for &member in &group.members {
            if let Some(slot) = found.get_mut(member) {
                *slot = group.kind;
            }
        }
    }
    found
}

/// The numbers of one kind of group.
fn counts_of(counts: &mut GroupCounts, dropped: &BTreeMap<String, usize>) {
    counts.dropped = DropReason::ALL
        .iter()
        .map(|reason| {
            (
                reason.id().to_string(),
                dropped.get(reason.id()).copied().unwrap_or(0),
            )
        })
        .collect();
}

/// The value at `share` of a sorted list, by nearest rank — the first one that at least that share of the list is at or
/// below — and 0 for an empty list.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "a rank from 1 to the length of the list"
)]
fn rank(sorted: &[f64], share: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let length = sorted.len() as f64;
    let up = (share.clamp(0.0, 1.0) * length).ceil().max(1.0);
    let index = (up as usize).saturating_sub(1).min(sorted.len() - 1);
    sorted.get(index).copied().unwrap_or(0.0)
}

/// The buildings that stand, by id, with the largest of each measure over their parts: a palace is one building.
struct Standing {
    moved_m: Vec<(BuildingId, f64)>,
    gap_m: Option<(BuildingId, f64)>,
    step_m: Option<(BuildingId, f64)>,
    models: BTreeMap<String, usize>,
}

/// What the buildings that stand came to.
fn standing_of(buildings: &[PlacedBuilding]) -> Standing {
    let mut moved: BTreeMap<BuildingId, f64> = BTreeMap::new();
    let mut gap: Option<(BuildingId, f64)> = None;
    let mut step: Option<(BuildingId, f64)> = None;
    let mut models: BTreeMap<String, usize> = BTreeMap::new();
    for building in buildings {
        let entry = moved.entry(building.id).or_insert(building.moved_m);
        *entry = entry.max(building.moved_m);
        // only a building that stands with a gap or a step at all is the one of a largest one
        if gap.is_none_or(|(_, widest)| building.gap_m > widest) {
            gap = Some((building.id, building.gap_m.max(0.0)));
        }
        if step.is_none_or(|(_, highest)| building.step_m > highest) {
            step = Some((building.id, building.step_m.max(0.0)));
        }
        *models.entry(building.model.clone()).or_default() += 1;
    }
    Standing {
        moved_m: moved.into_iter().collect(),
        gap_m: gap,
        step_m: step,
        models,
    }
}

/// The building that stands `m` metres up or down, and 0 without one.
fn worst(value: Option<(BuildingId, f64)>) -> Worst {
    match value.filter(|(_, m)| *m > 0.0) {
        Some((id, m)) => Worst {
            id: Some(name_of(id)),
            m: two(m),
        },
        None => Worst::default(),
    }
}

/// The numbers of the buildings, for `build/report.json` (design 6.10).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "the section is made in one pass, so that its numbers add up in one place"
)]
pub fn report(input: &ReportInput<'_>) -> BuildingReport {
    let sites = input.sites;
    let groups = input.plan.map_or(&[][..], |plan| &plan.groups[..]);
    let kinds = kinds_of(sites, groups);
    let dropped = input.dropped;
    let index: BTreeMap<BuildingId, usize> = sites
        .iter()
        .enumerate()
        .map(|(i, site)| (site.id, i))
        .collect();
    let kind_of = |id: BuildingId| {
        index
            .get(&id)
            .and_then(|&i| kinds.get(i).copied())
            .unwrap_or(GroupKind::Single)
    };

    // what became of the buildings of each kind of group
    let mut counts: [GroupCounts; 4] = Default::default();
    let mut dropped_of_kind: [BTreeMap<String, usize>; 4] = Default::default();
    for group in groups {
        if let Some(slot) = counts.get_mut(kind_index(group.kind)) {
            slot.groups += 1;
        }
    }
    for kind in &kinds {
        if let Some(slot) = counts.get_mut(kind_index(*kind)) {
            slot.read += 1;
        }
    }
    if let Some(plan) = input.plan {
        for (i, chosen) in plan.chosen.iter().enumerate() {
            if chosen.is_none() {
                continue;
            }
            if let Some(kind) = kinds.get(i)
                && let Some(slot) = counts.get_mut(kind_index(*kind))
            {
                slot.chosen += 1;
            }
        }
    }
    let mut dropped_by_id: BTreeMap<BuildingId, DropReason> = BTreeMap::new();
    for (id, reason) in dropped {
        dropped_by_id.insert(*id, *reason);
        let kind = kind_of(*id);
        if let Some(reasons) = dropped_of_kind.get_mut(kind_index(kind)) {
            *reasons.entry(reason.id().to_string()).or_default() += 1;
        }
    }
    let standing = standing_of(input.buildings);
    for (id, _) in &standing.moved_m {
        if let Some(slot) = counts.get_mut(kind_index(kind_of(*id))) {
            slot.placed += 1;
        }
    }
    for (i, reasons) in dropped_of_kind.iter().enumerate() {
        if let Some(counts) = counts.get_mut(i) {
            counts_of(counts, reasons);
        }
    }
    let mut groups_of = Groups::default();
    for (kind, counts) in KINDS.into_iter().zip(counts) {
        match kind {
            GroupKind::Single => groups_of.single = counts,
            GroupKind::Farm => groups_of.farm = counts,
            GroupKind::Village => groups_of.village = counts,
            GroupKind::Town => groups_of.town = counts,
        }
    }

    // the landmarks that were dropped, and every building that does not stand
    let mut landmarks_dropped: Vec<Landmark> = Vec::new();
    let mut dropped_buildings: Vec<Dropped> = Vec::new();
    for (id, reason) in &dropped_by_id {
        let kind = kind_of(*id);
        let site = index.get(id).and_then(|&i| sites.get(i));
        if *reason != DropReason::NotYet {
            dropped_buildings.push(Dropped {
                id: name_of(*id),
                kind: kind_name(kind).to_string(),
                reason: reason.id().to_string(),
            });
        }
        // the parts of a palace are one building, and a building the user wants back counts like a landmark
        let landmark = input
            .plan
            .and_then(|plan| index.get(id).map(|&i| plan.roles.get(i).copied()))
            .flatten()
            == Some(Role::Landmark);
        if landmark
            && matches!(
                reason,
                DropReason::NoRoom | DropReason::NoHeight | DropReason::NoModel
            )
        {
            landmarks_dropped.push(Landmark {
                id: name_of(*id),
                name: site.and_then(|site| site.tags.get("name")).cloned(),
                reason: reason.id().to_string(),
            });
        }
    }

    // how far they were moved, and the worst step and gap
    let placed = standing.moved_m.len();
    let mut moved_m: Vec<f64> = standing
        .moved_m
        .iter()
        .map(|(_, moved)| two(*moved))
        .collect();
    moved_m.sort_by(f64::total_cmp);
    let moved = Moved {
        over_1_m: standing
            .moved_m
            .iter()
            .filter(|(_, moved)| *moved > 1.0)
            .count(),
        median_m: two(rank(&moved_m, 0.5)),
        p95_m: two(rank(&moved_m, 0.95)),
        largest_m: two(moved_m.last().copied().unwrap_or(0.0)),
    };

    // the earth, and the models
    let earth = Earth {
        pads: input.earth.pads,
        near_limit: near_their_limit(input, &index),
        cut_m3: two(input.earth.cut_m3),
        fill_m3: two(input.earth.fill_m3),
        worst_m: two(input.earth.worst_m),
    };

    // the roads the plan changed, in metres by rule
    let mut roads: BTreeMap<String, f64> = BTreeMap::new();
    let length_of = |id: &str| {
        input
            .graph
            .stretches
            .iter()
            .find(|stretch| stretch.id == id)
            .map_or(0.0, |stretch| polyline_length(&stretch.points))
    };
    if let Some(plan) = input.plan {
        for (id, change) in &plan.changes.stretches {
            let length = length_of(id);
            if let Some(rule) = change.gravel {
                // gravel is laid on what stays of a stretch: a cut keeps the part from `from_m` to `to_m`
                // ([`super::network::apply`]), a removed one keeps nothing, so its whole length is no gravel
                let stays = match change.extent {
                    None => length,
                    Some((_, Extent::Remove)) => 0.0,
                    Some((_, Extent::Cut { from_m, to_m })) => (to_m - from_m).max(0.0),
                };
                if stays > 0.0 {
                    *roads.entry(rule.id().to_string()).or_default() += stays;
                }
            }
            if let Some((rule, extent)) = change.extent {
                let metres = match extent {
                    Extent::Remove => length,
                    Extent::Cut { from_m, to_m } => (to_m - from_m).max(0.0),
                };
                *roads.entry(rule.id().to_string()).or_default() += metres;
            }
            let grey: f64 = change
                .grey
                .iter()
                .map(|(from, to)| (to - from).max(0.0))
                .sum();
            if grey > 0.0 {
                *roads
                    .entry(RoadRule::GreyRoad.id().to_string())
                    .or_default() += grey;
            }
        }
    }
    for metres in roads.values_mut() {
        *metres = two(*metres);
    }

    // the driveways: what the plan keeps, removes and cuts, and what a wall made of them
    let mut driveways = Driveways {
        at_wall: input.walls.cut,
        gone_at_wall: input.walls.gone,
        ..Driveways::default()
    };
    if let Some(plan) = input.plan {
        for feature in input.features {
            if !matches!(feature.kind, FeatureKind::Path { street: true, .. }) {
                continue;
            }
            match plan.changes.driveways.get(&feature.id) {
                None => {
                    driveways.kept += 1;
                    driveways.kept_m += polyline_length(&feature.points);
                }
                Some(Extent::Remove) => driveways.removed += 1,
                Some(Extent::Cut { from_m, to_m }) => {
                    driveways.cut += 1;
                    driveways.cut_m += (to_m - from_m).max(0.0);
                }
            }
        }
    }
    driveways.kept_m = two(driveways.kept_m);
    driveways.cut_m = two(driveways.cut_m);

    let total_dropped = dropped_by_id.len();
    BuildingReport {
        read: sites.len(),
        placed,
        dropped: total_dropped,
        skipped: skipped_of(input.skipped),
        user_only: input.user_only,
        groups: groups_of,
        landmarks_dropped,
        dropped_buildings,
        moved,
        gap_m: worst(standing.gap_m),
        step_m: worst(standing.step_m),
        models: standing
            .models
            .into_iter()
            .map(|(path, count)| Model { path, count })
            .collect(),
        earth,
        roads,
        driveways,
    }
}

/// The kinds of group, in the order of the report's arrays.
const KINDS: [GroupKind; 4] = [
    GroupKind::Single,
    GroupKind::Farm,
    GroupKind::Village,
    GroupKind::Town,
];

/// Where the numbers of a kind of group are kept.
fn kind_index(kind: GroupKind) -> usize {
    KINDS.iter().position(|known| *known == kind).unwrap_or(0)
}

/// The name of a kind of group in the report.
fn kind_name(kind: GroupKind) -> &'static str {
    match kind {
        GroupKind::Single => "single",
        GroupKind::Farm => "farm",
        GroupKind::Village => "village",
        GroupKind::Town => "town",
    }
}
