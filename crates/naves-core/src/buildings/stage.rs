// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the chosen buildings stand and how high they stand (design 6.7 to 6.9): the second of the two steps of the
//! stage, on the roads, rails, water and lots as built.
//!
//! The buildings the user put come first, by id: they stand exactly where the user put them, the ground under them is
//! shaped up to a landmark's earth, and they are obstacles for all that follows. Then the groups are placed in the
//! order of their lowest building id, each with [`place_group`]: what one group takes is an obstacle for the next.
//! What no group finds a place for is tried once more over all of them, [`last_resort`] across a small road, after the
//! last group: so a house of an early group takes no ground that a building of a later group needs for its own place.
//!
//! A building the user put with a model that is not in the catalogue is no building of ours: it stands as the game's
//! own object, at the height of the terrain there, and nothing of the ground changes under it.

use std::collections::BTreeMap;

use super::face::{best_yaw, centre_at, footprint, fronts};
use super::ground::{
    EarthReport, Ground, GroundFault, MOVE_MAX_LANDMARK_M, MOVE_MAX_M, Placed, check,
};
use super::group::is_landmark;
use super::models::ModelSet;
use super::place::{Build, Built, GroupItem, NoPlace, last_resort, place_group};
use super::plan::{BuildingPlan, DropReason, Put};
use super::read::ReadSites;
use super::space::{Obstacle, Space};
use super::spread::{Item, LEFT_M, worth};
use super::{BuildingId, BuildingModel, Category, GroupKind, Role, Site};
use crate::flat::{Point, Rect, overlap_area};
use crate::heightmap::Heightmap;
use crate::stop::{Stop, Stopped};
use crate::surround::{LineKind, Surroundings};

/// How far from its place a single building or one of a farm may be spread, in map metres (Ruling 66). The maintainer
/// was shown the figures: at 60 m 81 % of the farm buildings stand, at 30 m 67 % (Task 12b).
pub const REACH_M: f64 = 60.0;
/// How far from its place a landmark may be placed, in map metres (design 6.7, rule 1). A building that is no landmark
/// of its own keeps the reach of a single one ([`REACH_M`]) also when the user asks for it again: a wish is not there
/// to make a building harder to place.
pub const LANDMARK_REACH_M: f64 = 40.0;
/// Roads further than this, in map metres, do not say which way a building faces.
const FACE_ROAD_M: f64 = 60.0;
/// A square of this side stands for a model of the game that is no building of the catalogue: as an obstacle, and as
/// its outline.
const FOREIGN_SIDE_M: f64 = 2.0;
/// Two outlines that share less than this are no overlap, in square metres.
const OVERLAP_M2: f64 = 0.01;

/// What [`place`] needs: the plan, the ground as it is, and where the buildings may go.
pub struct PlaceInput<'a> {
    /// What [`super::plan`] chose.
    pub plan: &'a BuildingPlan<'a>,
    /// The buildings of OpenStreetMap, by id.
    pub sites: &'a ReadSites,
    /// The models of the catalogue, for the sizes of the buildings and of what may stand in for them.
    pub models: &'a [BuildingModel],
    /// The roads, rails, water and lots as built, and the models the user placed.
    pub around: &'a Surroundings,
    /// The terrain as built, before any building.
    pub base: &'a Heightmap,
    /// For each terrain vertex whether it is fixed: held by a road, a rail, water, a lot or the user, or shaped by a
    /// stage before this one. Its ground never changes.
    pub fixed: &'a [bool],
    /// The side of the map, in map metres.
    pub map_m: f64,
    /// The wish that this ends early, asked between two groups.
    pub stop: &'a Stop,
}

/// One building where it stands: one model, or one part of a palace.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedBuilding {
    /// The building it belongs to.
    pub id: BuildingId,
    /// The slot of its object: 0 for a building of one model, and for a palace the number of its part, the first one 0
    /// (design 6.5).
    pub slot: u32,
    /// The path of the model.
    pub model: String,
    /// Where the zero of the model stands, in map metres: not the middle of its rectangle.
    pub at: Point,
    /// Its turn in radians clockwise from north.
    pub yaw: f64,
    /// The height of the zero. The parts of a palace share one.
    pub zero_m: f64,
    /// How far the building was moved from its wish, in map metres.
    pub moved_m: f64,
    /// The widest gap between its foundation and the ground under it.
    pub gap_m: f64,
    /// The highest step left at one of its entrances.
    pub step_m: f64,
    /// Whether the user put it there (design 6.9).
    pub by_user: bool,
    /// The rectangle around it, turned as it stands, in map metres, as its four corners.
    pub outline: Vec<Point>,
    /// The ground kept free in front of its entrances, in map metres.
    pub fronts: Vec<Rect>,
    /// The height of the model.
    pub height_m: f64,
}

/// Why a placed building is wrong: a bug of ours, which the build reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    /// It overlaps the building of that id, which was placed before it.
    Overlap(BuildingId),
    /// Its outline is nearer to a road, a rail bed, water or a lot than that keeps free, by more than the placement
    /// itself may leave ([`super::spread::LEFT_M`]).
    On(Obstacle),
    /// The ground under it: ground above a floor, or a foundation in the air.
    Ground(GroundFault),
}

/// What [`place`] gives: the buildings, the terrain with their pads, and what became of the rest.
#[derive(Debug, Clone)]
pub struct BuildingsBuilt {
    /// The buildings that stand, by id and then by slot.
    pub buildings: Vec<PlacedBuilding>,
    /// The terrain as the buildings shaped it.
    pub heightmap: Heightmap,
    /// The buildings that do not stand and why, by id: those of the plan too.
    pub dropped: Vec<(BuildingId, DropReason)>,
    /// What shaping the ground moved.
    pub earth: EarthReport,
}

/// The unit way from `from` to the nearest point of a road as built, within 60 map metres.
#[must_use]
pub fn way_to_road(around: &Surroundings, from: Point) -> Option<Point> {
    let mut best: Option<(f64, Point)> = None;
    for line in around
        .lines
        .iter()
        .filter(|line| line.kind == LineKind::Road)
    {
        for run in &line.built {
            for pair in run.windows(2) {
                let [a, b] = pair else {
                    continue;
                };
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let square = dx * dx + dy * dy;
                let t = if square > 0.0 {
                    (((from.0 - a.0) * dx + (from.1 - a.1) * dy) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let on = (a.0 + t * dx, a.1 + t * dy);
                let away = (on.0 - from.0).hypot(on.1 - from.1);
                if away < FACE_ROAD_M && best.is_none_or(|(nearest, _)| away < nearest) {
                    best = Some((away, (on.0 - from.0, on.1 - from.1)));
                }
            }
        }
    }
    best.map(|found| found.1)
}

/// The buildings of `plan` the user put, by id.
fn put_buildings(
    input: &PlaceInput<'_>,
    space: &mut Space,
    ground: &mut Ground<'_>,
) -> Vec<PlacedBuilding> {
    let sites = &input.sites.sites;
    let mut found = Vec::new();
    // by id: the order of the sites in the input must not count, and the ground one of them takes is what the next
    // one finds
    let mut order: Vec<usize> = (0..sites.len()).collect();
    order.sort_by_key(|&i| sites.get(i).map(|site| site.id));
    for i in order {
        let Some(Some(chosen)) = input.plan.chosen.get(i) else {
            continue;
        };
        let Some(site) = sites.get(i) else {
            continue;
        };
        let Some(put) = &chosen.put else {
            continue;
        };
        match chosen.built.as_ref() {
            Some(Built::Model(model)) => {
                let shape = &model.shape;
                let centre = centre_at(shape, put.at, put.yaw);
                let parts = [Placed {
                    model,
                    at: put.at,
                    yaw: put.yaw,
                }];
                // it is never dropped: where no height satisfies the bounds, it stands just high enough that no ground
                // shows inside (design 6.9)
                let seat = ground
                    .seat(&parts, MOVE_MAX_LANDMARK_M)
                    .unwrap_or_else(|_| ground.seat_anyway(&parts));
                let outline = footprint(shape, centre, put.yaw);
                space.take(outline, &fronts(shape, centre, put.yaw), false);
                ground.take(&seat);
                found.push(PlacedBuilding {
                    id: site.id,
                    slot: 0,
                    model: model.path.clone(),
                    at: put.at,
                    yaw: put.yaw,
                    zero_m: seat.zero_m,
                    moved_m: 0.0,
                    gap_m: seat.gap_m,
                    step_m: seat.step_m,
                    by_user: true,
                    outline: outline.corners().to_vec(),
                    fronts: fronts(shape, centre, put.yaw),
                    height_m: shape.height,
                });
            }
            // no model of ours: an edit names one model, so a palace is none of them. A square of
            // [`FOREIGN_SIDE_M`] is its obstacle, with no entrance to keep free
            Some(Built::Palace(_)) | None => {
                space.take(foreign_square(put), &[], false);
                found.push(foreign_building(site.id, put, input.base));
            }
        }
    }
    found
}

/// The square of a model of the game that is no building of the catalogue: its obstacle and its outline.
fn foreign_square(put: &Put) -> Rect {
    let half = FOREIGN_SIDE_M / 2.0;
    Rect {
        centre: put.at,
        along: (1.0, 0.0),
        half: (half, half),
    }
}

/// A model of the game that is no building of the catalogue: the zero is the terrain there, nothing of the ground
/// changes, and a square of [`FOREIGN_SIDE_M`] is its obstacle and its outline.
fn foreign_building(id: BuildingId, put: &Put, base: &Heightmap) -> PlacedBuilding {
    let outline = foreign_square(put);
    PlacedBuilding {
        id,
        slot: 0,
        model: put.model.clone(),
        at: put.at,
        yaw: put.yaw,
        zero_m: base.sample_game(put.at.0, put.at.1),
        moved_m: 0.0,
        gap_m: 0.0,
        step_m: 0.0,
        by_user: true,
        outline: outline.corners().to_vec(),
        fronts: Vec::new(),
        height_m: 0.0,
    }
}

/// Where the middle of a group of sites is, summed in the order of their ids so that the order of the input does not
/// count.
fn middle_of(sites: &[Site], members: &[usize]) -> Point {
    let mut by_id: Vec<usize> = members.to_vec();
    by_id.sort_by_key(|&i| sites.get(i).map(|site| site.id));
    let mut sum = (0.0, 0.0);
    let mut count = 0.0;
    for i in by_id {
        if let Some(site) = sites.get(i) {
            sum = (sum.0 + site.rect.centre.0, sum.1 + site.rect.centre.1);
            count += 1.0;
        }
    }
    if count > 0.0 {
        (sum.0 / count, sum.1 / count)
    } else {
        (0.0, 0.0)
    }
}

/// Whether a building of this group is the dwelling of its farm.
fn is_farm_house(kind: GroupKind, category: Category) -> bool {
    kind == GroupKind::Farm && category == Category::House
}

/// What became of one building of a group, where it stands.
fn standing_of(
    site: BuildingId,
    moved_m: f64,
    standing: &Built<'_>,
    centre: Point,
    yaw: f64,
    seat: &super::ground::Seat,
) -> Vec<PlacedBuilding> {
    let mut found = Vec::new();
    for (slot, placed) in standing.placed(centre, yaw).iter().enumerate() {
        let shape = &placed.model.shape;
        let part_centre = centre_at(shape, placed.at, placed.yaw);
        let outline = footprint(shape, part_centre, placed.yaw);
        found.push(PlacedBuilding {
            id: site,
            slot: u32::try_from(slot).unwrap_or(0),
            model: placed.model.path.clone(),
            at: placed.at,
            yaw: placed.yaw,
            zero_m: seat.zero_m,
            moved_m,
            gap_m: seat.gap_m,
            step_m: seat.step_m,
            by_user: false,
            outline: outline.corners().to_vec(),
            fronts: fronts(shape, part_centre, placed.yaw),
            height_m: shape.height,
        });
    }
    found
}

/// What became of one building: its parts where they stand, with how far they were moved from `wish`, or why it does
/// not stand.
fn took_place(
    site: BuildingId,
    wish: Point,
    what: &Build<'_>,
) -> Result<Vec<PlacedBuilding>, NoPlace> {
    match what {
        Build::Stands {
            standing,
            centre,
            yaw,
            seat,
        } => {
            let moved_m = (centre.0 - wish.0).hypot(centre.1 - wish.1);
            Ok(standing_of(site, moved_m, standing, *centre, *yaw, seat))
        }
        Build::Dropped(why) => Err(*why),
    }
}

/// The reason the report gives for a building without a place.
const fn reason_of(why: NoPlace) -> DropReason {
    match why {
        NoPlace::Room => DropReason::NoRoom,
        NoPlace::Ground => DropReason::NoHeight,
    }
}

/// A building that found no place in its group, for the last resort over all groups.
struct Left<'a> {
    /// What it wants and what it may stand as, as its group began it: its first model and its turn.
    item: GroupItem<'a>,
    /// Its place among the sites.
    site: usize,
    /// Why its group said it does not stand.
    why: NoPlace,
}

/// Places the chosen buildings on the ground as it is (design 6.7 to 6.9): the user's first, then the groups in the
/// order of their lowest id.
///
/// # Errors
///
/// [`Stopped`] once `input.stop` was asked, between two groups; what is built then is thrown away by the caller.
#[expect(
    clippy::too_many_lines,
    reason = "the user's buildings, then the groups, then the ground"
)]
pub fn place(input: &PlaceInput<'_>) -> Result<BuildingsBuilt, Stopped> {
    let sites = &input.sites.sites;
    // the place of each site among all of them by id, which is what orders the spreading: the order the sites come in
    // must not count
    let mut by_id: Vec<usize> = (0..sites.len()).collect();
    by_id.sort_by_key(|&i| sites.get(i).map(|site| site.id));
    let mut rank = vec![0_usize; sites.len()];
    for (at, &i) in by_id.iter().enumerate() {
        if let Some(slot) = rank.get_mut(i) {
            *slot = at;
        }
    }
    let mut space = Space::new(input.around, input.map_m);
    let mut ground = Ground::new(input.base, input.fixed);
    let set = ModelSet::new(input.models);
    let mut buildings = put_buildings(input, &mut space, &mut ground);
    let mut dropped: Vec<(BuildingId, DropReason)> = input.plan.dropped.clone();
    // the groups that have buildings of ours, in the order of their lowest building id
    let mut order: Vec<usize> = (0..input.plan.groups.len()).collect();
    order.sort_by_key(|&g| {
        input.plan.groups.get(g).and_then(|group| {
            group
                .members
                .iter()
                .filter_map(|&i| sites.get(i).map(|s| s.id))
                .min()
        })
    });
    let mut left: Vec<Left<'_>> = Vec::new();
    for number in order {
        input.stop.check()?;
        let Some(group) = input.plan.groups.get(number) else {
            continue;
        };
        let kind = group.kind;
        let middle = middle_of(sites, &group.members);
        let mut items: Vec<GroupItem<'_>> = Vec::new();
        // the site of each item, in the order of the items: `Item::site` is the rank by id, not the index
        let mut of_site: Vec<usize> = Vec::new();
        for &i in &group.members {
            let Some(Some(chosen)) = input.plan.chosen.get(i) else {
                continue;
            };
            // a building the user put stands already, and is no part of the group's spreading
            if chosen.put.is_some() {
                continue;
            }
            let (Some(site), Some(built)) = (sites.get(i), chosen.built.as_ref()) else {
                continue;
            };
            let Some(shape) = built.shape() else {
                dropped.push((site.id, DropReason::NoModel));
                continue;
            };
            let landmark = chosen.role == Role::Landmark;
            let centre = site.rect.centre;
            let road = way_to_road(input.around, centre);
            let yard = (kind == GroupKind::Farm)
                .then_some((middle.0 - centre.0, middle.1 - centre.1))
                .filter(|way| way.0.hypot(way.1) > 1.0);
            let yaw = best_yaw(&shape, centre, &site.rect, road, yard, &space);
            let item = Item {
                site: rank.get(i).copied().unwrap_or(i),
                wish: footprint(&shape, centre, yaw),
                // the reach of the building as the rules see it, not of the wish: a building that is a landmark only
                // because the user asked for it keeps the 60 m of a single one, so that a wish cannot make it harder
                // to place than it was before
                reach_m: if is_landmark(site) {
                    LANDMARK_REACH_M
                } else {
                    REACH_M
                },
                worth: worth(site.area_m2, landmark, is_farm_house(kind, chosen.category)),
                row_house: chosen.category == Category::RowHouse,
            };
            of_site.push(i);
            items.push(GroupItem {
                item,
                wall: site.rect,
                road,
                yard,
                built: built.clone(),
                max_move_m: if landmark {
                    MOVE_MAX_LANDMARK_M
                } else {
                    MOVE_MAX_M
                },
                landmark,
                yaw,
            });
        }
        if items.is_empty() {
            continue;
        }
        let found = place_group(&items, &mut space, &mut ground, &set);
        for ((item, &i), what) in items.iter().zip(&of_site).zip(found) {
            let Some(site) = sites.get(i) else {
                continue;
            };
            match took_place(site.id, item.item.wish.centre, &what) {
                Ok(parts) => buildings.extend(parts),
                // a building without a place is tried once more, over all the groups of the map, before it is dropped
                Err(why) => left.push(Left {
                    item: item.clone(),
                    site: i,
                    why,
                }),
            }
        }
    }
    // the last resort over all groups at once, so that a house of an early group does not take the ground a building
    // of a later group needs for its own place (design 6.7, rule 3)
    if !left.is_empty() {
        input.stop.check()?;
        let wishes: Vec<GroupItem<'_>> = left.iter().map(|one| one.item.clone()).collect();
        let placed = last_resort(&wishes, &mut space, &mut ground, &set, input.stop)?;
        for (one, what) in left.iter().zip(placed) {
            let Some(site) = sites.get(one.site) else {
                continue;
            };
            match took_place(site.id, one.item.item.wish.centre, &what) {
                Ok(parts) => buildings.extend(parts),
                // the reason its own group gave it: the last resort does not change it
                Err(_) => dropped.push((site.id, reason_of(one.why))),
            }
        }
    }
    let (heightmap, earth) = ground.finish();
    buildings.sort_by_key(|building| (building.id, building.slot));
    dropped.sort_by_key(|(id, _)| *id);
    Ok(BuildingsBuilt {
        buildings,
        heightmap,
        dropped,
        earth,
    })
}

/// What is wrong with the placed buildings (design 6.10): two that overlap, one nearer to a road, a rail bed, water or
/// a lot than that keeps free, and the ground under one. A bug of ours when nothing is wrong.
///
/// "Nearer than it keeps free" is [`super::spread::LEFT_M`], the room the placement may leave itself: what stands
/// within it is no fault, what stands deeper is.
///
/// The buildings the user put are checked too; what the build reports of them is its own decision (design 6.9). A
/// building whose model is not in `models` cannot be checked and is left out. The check looks at roads, rails, water and
/// lots only, and passes `row_house = false` for every building: that flag only changes the room a row house keeps from
/// another building ([`super::space::Space::bumps`]), which this check does not look at.
#[must_use]
pub fn check_built(
    built: &BuildingsBuilt,
    around: &Surroundings,
    models: &[BuildingModel],
    map_m: f64,
) -> Vec<(BuildingId, Fault)> {
    let by_path: BTreeMap<&str, &BuildingModel> = models
        .iter()
        .map(|model| (model.path.as_str(), model))
        .collect();
    let space = Space::new(around, map_m);
    let mut found: Vec<(BuildingId, Fault)> = Vec::new();
    // the ones placed before it, with the box around them to skip a pair that cannot meet
    let mut placed: Vec<(BuildingId, Rect, (f64, f64, f64))> = Vec::new();
    for building in &built.buildings {
        let Some(model) = by_path.get(building.model.as_str()) else {
            continue;
        };
        let centre = centre_at(&model.shape, building.at, building.yaw);
        let rect = footprint(&model.shape, centre, building.yaw);
        let reach = rect.half.0.hypot(rect.half.1);
        for (earlier, other, (x, y, r)) in &placed {
            let near = (centre.0 - x).hypot(centre.1 - y) <= reach + r;
            if near && overlap_area(&rect, other) > OVERLAP_M2 {
                found.push((building.id, Fault::Overlap(*earlier)));
            }
        }
        placed.push((building.id, rect, (centre.0, centre.1, reach)));
        // the tolerance the placement leaves itself is no fault of the rules
        if let Some((_, obstacle)) = space
            .bumps(&rect, false)
            .into_iter()
            .filter(|(amount, kind)| {
                *amount > LEFT_M
                    && matches!(
                        kind,
                        Obstacle::SmallRoad
                            | Obstacle::MainRoad
                            | Obstacle::RailBed
                            | Obstacle::Water
                            | Obstacle::Lot
                    )
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
        {
            found.push((building.id, Fault::On(obstacle)));
        }
        let parts = [Placed {
            model,
            at: building.at,
            yaw: building.yaw,
        }];
        if let Some(fault) = check(&built.heightmap, &parts, building.zero_m) {
            found.push((building.id, Fault::Ground(fault)));
        }
    }
    found
}
