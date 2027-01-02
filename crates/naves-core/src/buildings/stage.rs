// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the chosen buildings stand and how high they stand (design 6.7 to 6.9): the second of the two steps of the
//! stage, on the roads, rails, water and lots as built.
//!
//! The buildings the user put come first, by id: they stand exactly where the user put them, the ground under them is
//! shaped up to a landmark's earth, and they are obstacles for all that follows. Then the **points of interest** of every
//! village and town, group by group in the order of the lowest id, each wish moved with its road: a house of an early
//! group must not take the ground a church of a later one needs. Then the groups in that order: a single building along
//! the road it stands at in reality ([`place_one`]) and, where it stands at none or finds no place there, with
//! [`place_group`]; a farm the other way round, as its yard keeps its shape; and a village or a town in three steps — [`place_side`] for the houses beside its
//! streets, [`place_group`] for what stands in its yard, and [`place_group`] once more for its outbuildings, each behind
//! the main building it belongs to (design 6.7, rules 2 and 4). What one group takes is an obstacle for the next.
//!
//! What no group finds a place for is tried once more over all of them, [`last_resort`] across a small road, after the
//! last group: so a house of an early group takes no ground that a building of a later group needs for its own place. An
//! outbuilding is the exception: one without a main building that stands, or that finds no place behind it, is dropped.
//!
//! A building the user put with a model that is not in the catalogue is no building of ours: it stands as the game's
//! own object, at the height of the terrain there, and nothing of the ground changes under it.

use std::collections::BTreeMap;

use super::face::{best_yaw, centre_at, footprint, fronts};
use super::ground::{
    EarthReport, Ground, GroundFault, MOVE_MAX_LANDMARK_M, MOVE_MAX_M, Placed, check,
};
use super::models::ModelSet;
use super::place::{Behind, Build, Built, GroupItem, NoPlace, last_resort, place_group};
use super::plan::{BuildingPlan, Chosen, DropReason, Put};
use super::read::ReadSites;
use super::rows::{AWAY_MAX_M, Front, front, front_of_one};
use super::sides::{Foot, SideId, Streets, away_as_built};
use super::space::{Obstacle, Space, radius};
use super::spread::{Item, LEFT_M, NearRoad, OVERLAP_M2, worth};
use super::street::{HouseWish, SideHouse, place_one, place_side};
use super::suit::Suits;
use super::{BuildingId, BuildingModel, Category, GroupKind, Role, Shape, Site};
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use crate::catalog::Family;
use crate::climate::Climate;
use crate::flat::{Point, Rect, dot, overlap_area};
use crate::heightmap::Heightmap;
use crate::project::Scale;
use crate::roadnet::{RoadGraph, Stretch};
use crate::stop::{Stop, Stopped};
use crate::surround::{Followers, LineKind, Surroundings};

use std::time::Instant;

/// How far from its place a building may be spread or placed, in map metres: a single one, one of a farm and a landmark
/// alike (Ruling 66 for the farms, design 6.7 rules 1 and 2 for the rest). The maintainer was shown the figures: at 60 m
/// 81 % of the farm buildings stand, at 30 m 67 % (Task 12b). A landmark had 40 m of its own until Task 19b, fix round
/// 1: one reach for every building is simpler, and spreading is what the maintainer wants.
pub const REACH_M: f64 = 60.0;
/// A single building or one of a farm that stands at a road in reality is dropped rather than placed more than this much
/// further from every road than in reality, in map metres (design 6.7, rule 3). The limit is what keeps houses out of the
/// fields, more than any preference does: without it nearly three times as many stand that far off. It costs about 2 %
/// of the standing buildings (Task 22a).
const OFF_ROAD_MAX_M: f64 = 10.0;
/// Roads further than this, in map metres, do not say which way a building faces.
const FACE_ROAD_M: f64 = 60.0;
/// A square of this side stands for a model of the game that is no building of the catalogue: as an obstacle, and as
/// its outline.
pub(super) const FOREIGN_SIDE_M: f64 = 2.0;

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
    /// The roads as the plan leaves them: the graph [`BuildingPlan::feet`] names the sides of a street by.
    pub graph: &'a RoadGraph,
    /// The ways as built, so that a foot of the plan is carried over to the road that was built (design 6.7).
    pub followers: &'a Followers,
    /// The scale of the map: a distance that the rules give in real metres is a map distance divided by its horizontal
    /// one (as [`super::sides::feet`] does).
    pub scale: &'a Scale,
    /// The terrain as built, before any building.
    pub base: &'a Heightmap,
    /// For each terrain vertex whether it is fixed: held by a road, a rail, water, a lot or the user, or shaped by a
    /// stage before this one. Its ground never changes.
    pub fixed: &'a [bool],
    /// The side of the map, in map metres.
    pub map_m: f64,
    /// The climate of the map: no model made for another stands in for a house.
    pub climate: Climate,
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
    /// How many buildings stand only because of the last resort across a small road (design 6.7, rule 3).
    pub saved: usize,
    /// How long each step of [`place`] took, for the report and the tool.
    pub took_s: StepTimes,
}

/// A box in the tree over the pieces of the roads.
type Indexed = GeomWithData<Rectangle<[f64; 2]>, usize>;

/// The roads as built, in the order of the map, with a tree over the pieces: the roads of a map are thousands of pieces,
/// and the nearest one to a building is asked of the few around it.
struct RoadNear {
    /// The pieces of every road run, one after the other, in the order of the roads and of their runs.
    pieces: Vec<(Point, Point)>,
    /// The box of each piece, for the tree.
    tree: RTree<Indexed>,
}

impl RoadNear {
    /// The roads of `around` as built, ready to be asked.
    fn new(around: &Surroundings) -> RoadNear {
        let mut pieces: Vec<(Point, Point)> = Vec::new();
        for line in around
            .lines
            .iter()
            .filter(|line| line.kind == LineKind::Road)
        {
            for run in &line.built {
                pieces.extend(run.windows(2).filter_map(|pair| match pair {
                    [a, b] => Some((*a, *b)),
                    _ => None,
                }));
            }
        }
        let tree = RTree::bulk_load(
            pieces
                .iter()
                .enumerate()
                .map(|(n, &(a, b))| {
                    GeomWithData::new(
                        Rectangle::from_corners(
                            [a.0.min(b.0), a.1.min(b.1)],
                            [a.0.max(b.0), a.1.max(b.1)],
                        ),
                        n,
                    )
                })
                .collect(),
        );
        RoadNear { pieces, tree }
    }

    /// The pieces that may be the nearest one to `from`, in the order of [`RoadNear::pieces`].
    fn near(&self, from: Point) -> Vec<(Point, Point)> {
        let area = AABB::from_corners(
            [from.0 - FACE_ROAD_M, from.1 - FACE_ROAD_M],
            [from.0 + FACE_ROAD_M, from.1 + FACE_ROAD_M],
        );
        let mut found: Vec<usize> = self
            .tree
            .locate_in_envelope_intersecting(area)
            .map(|hit| hit.data)
            .collect();
        found.sort_unstable();
        found
            .into_iter()
            .filter_map(|n| self.pieces.get(n).copied())
            .collect()
    }

    /// The way from `from` to the nearest point of a road as built, within [`FACE_ROAD_M`] map metres: of the pieces
    /// that are that near, the first of the nearest ones.
    fn way_to(&self, from: Point) -> Option<Point> {
        nearest_road(self.near(from), from)
    }
}

/// The way from `from` to the nearest of `pieces`, in their order, within [`FACE_ROAD_M`] map metres.
fn nearest_road(pieces: Vec<(Point, Point)>, from: Point) -> Option<Point> {
    let mut best: Option<(f64, Point)> = None;
    for (a, b) in pieces {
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
                let seat = ground.seat_anyway(&parts);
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
    /// What it wants and what it may stand as, with its wish at the place the road moved it to.
    item: GroupItem<'a>,
    /// Its place among the sites.
    site: usize,
    /// Why its group said it does not stand.
    why: NoPlace,
}

/// How long the steps of [`place`] took, in seconds: for the tool that reports them, not for a build.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StepTimes {
    /// The buildings the user put.
    pub user: f64,
    /// The points of interest of every village and town.
    pub marks: f64,
    /// The single buildings and the farms.
    pub farms: f64,
    /// The houses beside the streets.
    pub sides: f64,
    /// The main buildings of the yards.
    pub yards: f64,
    /// The outbuildings.
    pub outbuildings: f64,
    /// The last resort over all groups.
    pub last_resort: f64,
}

/// How far from the place of its main building an outbuilding may stand, centre to centre in **real** metres (design
/// 6.7, rule 4).
const YARD_LINK_M: f64 = 40.0;
/// How far from its wish an outbuilding of a yard is spread, in map metres (design 6.7, rule 4).
pub const YARD_REACH_M: f64 = 15.0;
/// A road family this wide is a main one, whose sides are placed first (design 6.7, rule 2).
const MAIN_WIDE_M: f64 = 8.0;

/// What one group of the map is, as [`place`] goes through it: its buildings, in the order of their ids.
struct GroupPlan<'a> {
    /// What it is.
    kind: GroupKind,
    /// Its buildings.
    parts: Vec<Part<'a>>,
    /// The houses that may stand where one of its houses finds no place ([`BuildingPlan::reserve`]).
    reserve: Vec<Part<'a>>,
    /// The main buildings that stand already, put by the user: the outbuildings of the group belong to them too.
    hosts: Vec<Standing>,
}

/// One building of a group, with what the placing needs of it.
struct Part<'a> {
    /// Its place among the sites.
    site: usize,
    /// What it wants and what it may stand as.
    item: GroupItem<'a>,
    /// The side of its street, as [`BuildingPlan::feet`] gives it.
    foot: Option<Foot>,
    /// The part it plays in its group.
    role: Role,
}

impl<'a> Part<'a> {
    /// The model it stands as; `None` for a palace, which no side of a street takes.
    fn model(&self) -> Option<&'a BuildingModel> {
        match &self.item.built {
            Built::Model(model) => Some(*model),
            Built::Palace(_) => None,
        }
    }

    /// What it wants at its own place, turned by what stands there by now: the groups before it may have taken the
    /// ground before one of its doors.
    fn item_now(&self, space: &Space, roads: &RoadNear) -> GroupItem<'a> {
        let at = self.item.item.wish.centre;
        wished_at(&self.item, at, self.item.yard, space, roads)
    }

    /// The ground of its model, in square metres.
    fn ground_m2(&self) -> f64 {
        let half = self
            .item
            .built
            .shape()
            .map_or((0.0, 0.0), |shape| shape.rect.half);
        4.0 * half.0 * half.1
    }

    /// Whether it is at least as large as `other` both ways and wants to stand near it on the same side of a street.
    fn no_smaller(&self, other: &Part<'_>) -> bool {
        let half = |part: &Part<'_>| {
            let (a, b) = part
                .item
                .built
                .shape()
                .map_or((0.0, 0.0), |shape| shape.rect.half);
            (a.max(b), a.min(b))
        };
        let (own, its) = (half(self), half(other));
        let near = match (&self.foot, &other.foot) {
            (Some(a), Some(b)) => (a.along_m - b.along_m).abs() <= 0.75 * REACH_M,
            _ => false,
        };
        near && own.0 >= its.0 && own.1 >= its.1
    }

    /// Whether it may be placed along its road: an ordinary building of one model.
    fn goes_along(&self) -> bool {
        !self.point_of_interest() && self.model().is_some()
    }

    /// Whether it is a point of interest: a landmark, or a palace (design 6.7, rules 1 and 4).
    fn point_of_interest(&self) -> bool {
        self.item.landmark || matches!(self.item.built, Built::Palace(_))
    }
}

/// A main building of a group that stands, as the outbuildings of the group need it.
#[derive(Clone)]
struct Standing {
    /// Its building, for the ties.
    id: BuildingId,
    /// Its rectangle where it stands.
    rect: Rect,
    /// The unit direction square to its front wall, the one of its walls that looks most towards the nearest road.
    front: Option<Point>,
    /// Where its real building is on the map, which says where around it an outbuilding stood.
    real: Point,
}

/// The unit vector of `v`, or `None` where it has no direction.
fn unit(v: Point) -> Option<Point> {
    let length = v.0.hypot(v.1);
    (length > 0.0 && length.is_finite()).then(|| (v.0 / length, v.1 / length))
}

/// The stretches of the graph the plan's feet are named by, by id.
type Stretches<'a> = BTreeMap<&'a str, &'a Stretch>;

/// The stretch of `side` in `stretches`.
fn stretch_of<'a>(stretches: &Stretches<'a>, side: &SideId) -> Option<&'a Stretch> {
    stretches.get(side.stretch.as_str()).copied()
}

/// By how much the road of `side` was moved at the foot `along_m`, in map metres: `Front::moved` of that side, or
/// nothing where nothing of its street was built.
fn moved_by(
    stretches: &Stretches<'_>,
    side: &SideId,
    along_m: f64,
    input: &PlaceInput<'_>,
    space: &Space,
) -> Option<Point> {
    let stretch = stretch_of(stretches, side)?;
    let front = front(side, stretch, input.followers, space)?;
    front.moved(along_m)
}

/// The place of a building whose foot on the road as planned was moved with the road as built: its own place less the
/// move at its foot, and its own place where it has no foot or its side has no front (design 6.7).
fn moved_place(
    stretches: &Stretches<'_>,
    foot: Option<&Foot>,
    centre: Point,
    input: &PlaceInput<'_>,
    space: &Space,
) -> Point {
    let Some(foot) = foot else {
        return centre;
    };
    let Some(moved) = moved_by(stretches, &foot.side, foot.along_m, input, space) else {
        return centre;
    };
    (centre.0 + moved.0, centre.1 + moved.1)
}

/// `item` with its wish at `at`, facing afresh: the nearest road towards it, the yard `yard` counting before the road.
fn wished_at<'a>(
    item: &GroupItem<'a>,
    at: Point,
    yard: Option<Point>,
    space: &Space,
    roads: &RoadNear,
) -> GroupItem<'a> {
    let mut out = item.clone();
    let Some(shape) = out.built.shape() else {
        return out;
    };
    let road = roads.way_to(at);
    let yaw = best_yaw(&shape, at, &out.wall, road, yard, space);
    out.item.wish = footprint(&shape, at, yaw);
    out.yaw = yaw;
    out.road = road;
    out.yard = yard;
    out
}

/// The main building of a group whose own scaled place is nearest to `at`, of those that stand, within
/// [`YARD_LINK_M`] real metres of it, ties going to the lower id (design 6.7, rule 4).
fn nearest_standing<'s>(stands: &'s [Standing], at: Point, scale: &Scale) -> Option<&'s Standing> {
    let most = YARD_LINK_M * scale.horizontal;
    stands
        .iter()
        .map(|one| ((one.real.0 - at.0).hypot(one.real.1 - at.1), one))
        .filter(|(apart, _)| *apart <= most)
        .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)))
        .map(|(_, one)| one)
}

/// What an outbuilding wants: behind the back wall of `main`, on the side away from the road it faces, as far sideways as
/// it really stands and held to the width of that building, its walls along its walls (design 6.7, rule 4). A main
/// building without a road leaves it at its own scaled place.
fn outbuilding_item<'a>(
    part: &Part<'a>,
    site: &Site,
    main: &Standing,
    shape: &Shape,
    space: &Space,
    roads: &RoadNear,
) -> GroupItem<'a> {
    let mut out = part.item.clone();
    out.item.reach_m = YARD_REACH_M;
    out.behind = None;
    let Some(front) = main.front else {
        return wished_at(&out, site.rect.centre, None, space, roads);
    };
    let away = (-front.0, -front.1);
    let beside = square_to(away);
    let middle = main.rect.centre;
    out.wall = Rect {
        along: unit(main.rect.along).unwrap_or((1.0, 0.0)),
        ..site.rect
    };
    out.behind = Some(Behind {
        at: along_way(middle, front, radius(&main.rect, front)),
        away,
        room_m: 0.0,
    });
    // behind the back wall as far as two buildings keep from each other, and as far sideways as it really stands, held to
    // the width of the main building
    let off = (
        site.rect.centre.0 - main.real.0,
        site.rect.centre.1 - main.real.1,
    );
    let place = |yaw: f64| {
        let own = footprint(shape, middle, yaw);
        let most = (radius(&main.rect, beside) - radius(&own, beside)).max(0.0);
        let back = radius(&main.rect, away) + Obstacle::Building.distance_m() + radius(&own, away);
        along_way(
            along_way(middle, away, back),
            beside,
            cropped(dot(off, beside), most),
        )
    };
    // how deep it is there depends on its turn, and its turn on what is around its place: turned at the place of the
    // first turn, and put where that turn wants it
    let first = wished_at(&out, place(out.yaw), Some(front), space, roads);
    let centre = place(first.yaw);
    GroupItem {
        item: Item {
            wish: footprint(shape, centre, first.yaw),
            ..first.item
        },
        ..first
    }
}

/// The point `far_m` from `at` along the unit direction `way`.
fn along_way(at: Point, way: Point, far_m: f64) -> Point {
    (at.0 + way.0 * far_m, at.1 + way.1 * far_m)
}

/// The unit direction square to the wall of `rect` that looks most towards `way`.
fn wall_towards(rect: &Rect, way: Point) -> Point {
    let along = unit(rect.along).unwrap_or((1.0, 0.0));
    let (of_along, of_across) = (dot(way, along), dot(way, square_to(along)));
    if of_along.abs() > of_across.abs() {
        (along.0 * of_along.signum(), along.1 * of_along.signum())
    } else {
        let across = square_to(along);
        (across.0 * of_across.signum(), across.1 * of_across.signum())
    }
}

/// `way` turned by a quarter.
const fn square_to(way: Point) -> Point {
    (-way.1, way.0)
}

/// `value` held to `-most..=most`: how far sideways an outbuilding may stand beside its main building.
fn cropped(value: f64, most: f64) -> f64 {
    if value.is_finite() {
        value.clamp(-most, most)
    } else {
        0.0
    }
}

/// The sides of the streets of a group in the order they are placed: those of the main roads first, then by their side
/// (design 6.7, rule 2).
fn sides_in_order(
    by_side: &BTreeMap<SideId, Vec<usize>>,
    stretches: &Stretches<'_>,
) -> Vec<SideId> {
    let main = |side: &SideId| {
        stretch_of(stretches, side).is_some_and(|stretch| {
            matches!(stretch.family, Family::Asf1 | Family::Asf2)
                || stretch.family.width_m() >= MAIN_WIDE_M
        })
    };
    let mut found: Vec<SideId> = by_side.keys().cloned().collect();
    found.sort_by(|a, b| main(b).cmp(&main(a)).then_with(|| a.cmp(b)));
    found
}

/// The main building that stands, as the outbuildings of its group need it, from what [`place_group`] made of it.
fn as_standing(site: &Site, what: &Build<'_>, roads: &RoadNear) -> Option<Standing> {
    let Build::Stands {
        standing,
        centre,
        yaw,
        ..
    } = what
    else {
        return None;
    };
    let rect = footprint(&standing.shape()?, *centre, *yaw);
    Some(Standing {
        id: site.id,
        rect,
        front: roads.way_to(*centre).map(|road| wall_towards(&rect, road)),
        real: site.rect.centre,
    })
}

/// The buildings of one group as [`place`] places them: the model, the wish and the side of the street of each.
#[expect(
    clippy::too_many_arguments,
    reason = "what the group is, and the ground, the room and the roads as they are now"
)]
fn group_plan<'a>(
    input: &PlaceInput<'a>,
    kind: GroupKind,
    chosen_here: &[&Chosen<'a>],
    middle: Point,
    rank: &[usize],
    space: &Space,
    roads: &RoadNear,
    dropped: &mut Vec<(BuildingId, DropReason)>,
) -> GroupPlan<'a> {
    let sites = &input.sites.sites;
    let mut parts: Vec<Part<'a>> = Vec::new();
    for &chosen in chosen_here {
        let i = chosen.site;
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
        let road = roads.way_to(centre);
        let yard = (kind == GroupKind::Farm)
            .then_some((middle.0 - centre.0, middle.1 - centre.1))
            .filter(|way| way.0.hypot(way.1) > 1.0);
        let yaw = best_yaw(&shape, centre, &site.rect, road, yard, space);
        parts.push(Part {
            site: i,
            item: GroupItem {
                item: Item {
                    site: rank.get(i).copied().unwrap_or(i),
                    wish: footprint(&shape, centre, yaw),
                    // one reach for every building, landmark or not
                    reach_m: REACH_M,
                    worth: worth(site.area_m2, landmark, is_farm_house(kind, chosen.category)),
                    row_house: chosen.category == Category::RowHouse,
                    road: None,
                },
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
                look: input.plan.suits.get(i).and_then(Suits::look),
                yaw,
                behind: None,
            },
            foot: input.plan.feet.get(i).cloned().flatten(),
            role: chosen.role,
        });
    }
    let hosts = chosen_here
        .iter()
        .filter(|chosen| chosen.role == Role::Main)
        .filter_map(|chosen| {
            let site = sites.get(chosen.site)?;
            stood_put(site, chosen, roads)
        })
        .collect();
    GroupPlan {
        kind,
        parts,
        reserve: Vec::new(),
        hosts,
    }
}

/// A main building that the user put, as the outbuildings of its group need it: it stands where the user said, and the
/// place of its site says where around it an outbuilding stood.
fn stood_put(site: &Site, chosen: &Chosen<'_>, roads: &RoadNear) -> Option<Standing> {
    let put = chosen.put.as_ref()?;
    let Some(Built::Model(model)) = chosen.built.as_ref() else {
        return None;
    };
    let shape = &model.shape;
    let centre = centre_at(shape, put.at, put.yaw);
    let rect = footprint(shape, centre, put.yaw);
    Some(Standing {
        id: site.id,
        rect,
        front: roads.way_to(centre).map(|road| wall_towards(&rect, road)),
        real: site.rect.centre,
    })
}

/// The roads that single buildings and the buildings of farms stand at in reality, as they were built.
struct Roadside<'s, 'a> {
    input: &'s PlaceInput<'a>,
    streets: Streets<'s>,
    stretches: &'s Stretches<'a>,
    /// How many roads meet at each node: at one of a single road that road ends.
    at_node: BTreeMap<i64, usize>,
    /// The sides asked for so far: many buildings stand at one road.
    fronts: BTreeMap<SideId, Option<Front>>,
}

/// A building of a group at the road it stands at in reality.
struct AtRoad {
    foot: Foot,
    /// Its place on the map, which its reach is measured from: that of a single building is moved with its road.
    wish: Point,
}

impl<'s, 'a> Roadside<'s, 'a> {
    fn new(input: &'s PlaceInput<'a>, stretches: &'s Stretches<'a>) -> Roadside<'s, 'a> {
        let mut at_node: BTreeMap<i64, usize> = BTreeMap::new();
        for stretch in &input.graph.stretches {
            for node in [stretch.start, stretch.end] {
                *at_node.entry(node).or_default() += 1;
            }
        }
        Roadside {
            input,
            streets: Streets::new(input.graph, input.scale),
            stretches,
            at_node,
            fronts: BTreeMap::new(),
        }
    }

    /// The front of `side` as built, `None` where nothing of its road was built.
    fn front(&mut self, side: &SideId) -> Option<&Front> {
        if !self.fronts.contains_key(side) {
            let front = stretch_of(self.stretches, side).and_then(|stretch| {
                let ends = |node: i64| self.at_node.get(&node) == Some(&1);
                let free = (ends(stretch.start), ends(stretch.end));
                front_of_one(side, stretch, self.input.followers, free)
            });
            self.fronts.insert(side.clone(), front);
        }
        self.fronts.get(side).and_then(Option::as_ref)
    }

    /// The side of the road that `part` stands at, as the plan says, or of the nearest one that was built where nothing was
    /// built of that: nearest as built, as only a part of a road may have been.
    fn foot(&mut self, part: &Part<'a>) -> Option<Foot> {
        let own = part.foot.as_ref()?;
        if self.front(&own.side).is_some() {
            return Some(own.clone());
        }
        let site = self.input.sites.sites.get(part.site)?;
        let horizontal = self.input.scale.horizontal;
        let reach_m = REACH_M / horizontal;
        let mut best: Option<(f64, Foot)> = None;
        for foot in self.streets.feet_of(own, site, reach_m) {
            let away_m = self.front(&foot.side).and_then(|front| {
                away_as_built(site, front.runs(), front.half_m(), horizontal, reach_m)
            });
            // of two as near the one that is nearer on the plan
            if let Some(away_m) = away_m
                && best.as_ref().is_none_or(|(least, _)| away_m < *least)
            {
                best = Some((away_m, foot));
            }
        }
        best.map(|(_, foot)| foot)
    }

    /// Where `part` stands at a road in reality, with what its item says of that road; `None` for one that stands at none,
    /// or where no road was built near it. `kind` is that of its group: a farm keeps the shape of its yard, so that its
    /// buildings are not moved with the road.
    fn of(&mut self, part: &Part<'a>, kind: GroupKind) -> Option<(AtRoad, NearRoad)> {
        let foot = self.foot(part)?;
        let front = self.front(&foot.side)?;
        let own = part.item.item.wish.centre;
        let moved = (front.moved(foot.along_m))
            .filter(|_| kind == GroupKind::Single)
            .unwrap_or((0.0, 0.0));
        let road = NearRoad {
            wall_m: front.half_m() + foot.away_m.clamp(front.away_min_m(), AWAY_MAX_M),
            most_m: if part.item.landmark {
                f64::INFINITY
            } else {
                OFF_ROAD_MAX_M
            },
        };
        let wish = (own.0 + moved.0, own.1 + moved.1);
        Some((AtRoad { foot, wish }, road))
    }

    /// Places an ordinary building of one model along the road it stands at ([`place_one`]); a point of interest keeps
    /// the rules it has, and has no place here.
    fn place(
        &mut self,
        part: &Part<'a>,
        at: &AtRoad,
        space: &mut Space,
        ground: &mut Ground<'_>,
        set: &ModelSet<'a>,
    ) -> Option<Build<'a>> {
        let model = part.model().filter(|_| part.goes_along())?;
        let front = self.front(&at.foot.side)?;
        let house = SideHouse {
            house: HouseWish {
                along_m: at.foot.along_m,
                away_m: at.foot.away_m,
                wall: part.item.wall,
                worth: part.item.item.worth,
                row_house: part.item.item.row_house,
            },
            model,
            look: part.item.look,
            max_move_m: part.item.max_move_m,
        };
        let build = place_one(&house, at.wish, front, space, ground, set);
        matches!(build, Build::Stands { .. }).then_some(build)
    }
}

/// The sides of the streets of one village or town while its houses are placed at them.
struct SideRow<'s, 'g, 'a> {
    input: &'s PlaceInput<'a>,
    stretches: &'s Stretches<'a>,
    roads: &'s RoadNear,
    set: &'s ModelSet<'a>,
    space: &'s mut Space,
    ground: &'s mut Ground<'g>,
    buildings: &'s mut Vec<PlacedBuilding>,
    stands: &'s mut Vec<Standing>,
}

impl<'a> SideRow<'_, '_, 'a> {
    /// Places the houses `list` of `parts` at `side`, each as its model or as one of `set` that may stand in for it. The
    /// answer is which of them found no place, with the wish each had and the reason; `None` when nothing of the street was built.
    fn place(
        &mut self,
        side: &SideId,
        parts: &[Part<'a>],
        list: &[usize],
    ) -> Option<Vec<(usize, Point, NoPlace)>> {
        let stretch = stretch_of(self.stretches, side)?;
        let front = front(side, stretch, self.input.followers, self.space)?;
        let mut houses: Vec<SideHouse<'a>> = Vec::new();
        // the part each house is, and its wish
        let mut wanted: Vec<(usize, Point)> = Vec::new();
        for &k in list {
            let Some(part) = parts.get(k) else { continue };
            let (Some(foot), Some(model)) = (part.foot.as_ref(), part.model()) else {
                continue;
            };
            // the wish at its place moved with the road as built, which is what `moved_m` counts from
            let own = part.item.item.wish.centre;
            let wish = front
                .moved(foot.along_m)
                .map_or(own, |moved| (own.0 + moved.0, own.1 + moved.1));
            houses.push(SideHouse {
                house: HouseWish {
                    along_m: foot.along_m,
                    away_m: foot.away_m,
                    wall: part.item.wall,
                    worth: part.item.item.worth,
                    row_house: part.item.item.row_house,
                },
                model,
                look: part.item.look,
                max_move_m: part.item.max_move_m,
            });
            wanted.push((k, wish));
        }
        let mut refused = Vec::new();
        if houses.is_empty() {
            return Some(refused);
        }
        let found = place_side(&houses, &front, self.space, self.ground, self.set);
        for ((k, wish), what) in wanted.into_iter().zip(found) {
            let Some(building) =
                (parts.get(k)).and_then(|part| self.input.sites.sites.get(part.site))
            else {
                continue;
            };
            match took_place(building.id, wish, &what) {
                Ok(placed) => self.buildings.extend(placed),
                Err(why) => refused.push((k, wish, why)),
            }
            if let Some(one) = as_standing(building, &what, self.roads) {
                self.stands.push(one);
            }
        }
        Some(refused)
    }

    /// Puts houses of `reserve` where others found no place, until as much ground is covered as `missing` says for each
    /// side: at that side first, and then at every other side of the group. The smallest house comes first: it finds a
    /// place where a larger one does not, and the row has more of them. The answer is the houses that stand now.
    fn fill(
        &mut self,
        reserve: &[Part<'a>],
        missing: &BTreeMap<SideId, f64>,
    ) -> Result<Vec<BuildingId>, Stopped> {
        let mut instead = Vec::new();
        let mut open: f64 = missing.values().sum();
        if open <= 0.0 {
            return Ok(instead);
        }
        let mut by_side: BTreeMap<SideId, Vec<usize>> = BTreeMap::new();
        for (k, part) in reserve.iter().enumerate() {
            if let Some(foot) = part.foot.as_ref().filter(|_| part.model().is_some()) {
                by_side.entry(foot.side.clone()).or_default().push(k);
            }
        }
        let ground = |k: usize| reserve.get(k).map_or(f64::INFINITY, Part::ground_m2);
        for list in by_side.values_mut() {
            // the last of the list is the next one
            let id = |k: usize| reserve.get(k).map(|part| part.item.item.site);
            list.sort_by(|&a, &b| ground(b).total_cmp(&ground(a)).then(id(b).cmp(&id(a))));
        }
        let order = sides_in_order(&by_side, self.stretches);
        // the houses no place was found for, by their side: a larger one near by finds none either
        let mut refused: BTreeMap<&SideId, Vec<usize>> = BTreeMap::new();
        for own_side in [true, false] {
            for side in &order {
                let mut most = if own_side {
                    missing.get(side).copied().unwrap_or(0.0).min(open)
                } else {
                    open
                };
                let (Some(list), refused) =
                    (by_side.get_mut(side), refused.entry(side).or_default())
                else {
                    continue;
                };
                while let Some(k) = list.pop() {
                    self.input.stop.check()?;
                    if ground(k) > most {
                        // the others are larger still
                        list.push(k);
                        break;
                    }
                    let Some(part) = reserve.get(k) else { continue };
                    if refused
                        .iter()
                        .filter_map(|&k| reserve.get(k))
                        .any(|small| part.no_smaller(small))
                    {
                        continue;
                    }
                    let Some(none) = self.place(side, reserve, &[k]) else {
                        list.clear();
                        break;
                    };
                    if !none.is_empty() {
                        refused.push(k);
                    } else if let Some(site) = self.input.sites.sites.get(part.site) {
                        instead.push(site.id);
                        most -= ground(k);
                        open -= ground(k);
                    }
                }
            }
        }
        Ok(instead)
    }
}

/// Places a single building, two that stand together, or a farm (design 6.7, rule 3), with what each of them wished.
///
/// A building that stands at a road in reality belongs to that road. A single one is placed along it first, and only what
/// finds no place there is spread around its own. Of two the points of interest go first and then the more important,
/// whether they stand at a road or not: what has no place along a road is spread before a lesser one goes along it. The
/// buildings of a farm are spread first, as they keep the shape of their yard, and only the ones that find no place near
/// a road so are placed along it.
fn place_small<'a>(
    plan: &GroupPlan<'a>,
    roadside: &mut Roadside<'_, 'a>,
    roads: &RoadNear,
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
) -> (Vec<GroupItem<'a>>, Vec<Build<'a>>) {
    let mut items: Vec<GroupItem<'a>> = Vec::new();
    let mut at_road: Vec<Option<AtRoad>> = Vec::new();
    for part in &plan.parts {
        let mut item = part.item_now(space, roads);
        let own = roadside.of(part, plan.kind).map(|(at, road)| {
            if plan.kind == GroupKind::Single {
                item = wished_at(&part.item, at.wish, part.item.yard, space, roads);
            }
            item.item.road = Some(road);
            at
        });
        items.push(item);
        at_road.push(own);
    }
    let mut order: Vec<usize> = (0..items.len()).collect();
    let first = |k: usize| {
        let interest = plan.parts.get(k).is_some_and(Part::point_of_interest);
        let (worth, site) = (items.get(k)).map_or((0.0, 0), |g| (g.item.worth, g.item.site));
        (interest, worth, site)
    };
    order.sort_by(|&a, &b| {
        let (one, other) = (first(a), first(b));
        (other.0.cmp(&one.0))
            .then(other.1.total_cmp(&one.1))
            .then(one.2.cmp(&other.2))
    });
    let mut out: Vec<Option<Build<'a>>> = (0..items.len()).map(|_| None).collect();
    // spreads the buildings `list` together
    let spread = |list: &mut Vec<usize>,
                  out: &mut [Option<Build<'a>>],
                  space: &mut Space,
                  ground: &mut Ground<'_>| {
        let of_list: Vec<GroupItem<'a>> = (list.iter())
            .filter_map(|&k| items.get(k).cloned())
            .collect();
        for (k, build) in list
            .drain(..)
            .zip(place_group(&of_list, space, ground, set))
        {
            if let Some(slot) = out.get_mut(k) {
                *slot = Some(build);
            }
        }
    };
    let mut waiting: Vec<usize> = Vec::new();
    if plan.kind == GroupKind::Farm {
        waiting.extend(0..items.len());
        spread(&mut waiting, &mut out, space, ground);
    }
    for &k in &order {
        let (Some(part), Some(at), Some(slot)) = (plan.parts.get(k), at_road.get(k), out.get(k))
        else {
            continue;
        };
        if matches!(slot, Some(Build::Stands { .. })) {
            continue;
        }
        let along = at.as_ref().filter(|_| part.goes_along());
        if along.is_some() && !waiting.is_empty() {
            // those before it have their ground first
            spread(&mut waiting, &mut out, space, ground);
        }
        let build = along.and_then(|at| roadside.place(part, at, space, ground, set));
        match (build, out.get_mut(k)) {
            (Some(build), Some(slot)) => *slot = Some(build),
            (None, _) if plan.kind == GroupKind::Single => waiting.push(k),
            _ => {}
        }
    }
    // in the order of the group, as a farm's
    waiting.sort_unstable();
    spread(&mut waiting, &mut out, space, ground);
    let found = out
        .into_iter()
        .map(|one| one.unwrap_or(Build::Dropped(NoPlace::Room)))
        .collect();
    (items, found)
}

/// What [`place_group`] made of the buildings of one group: what stands goes in `buildings`, what a main building that
/// stands is goes in `stood` for the outbuildings, and what found no place is left for the last resort.
#[expect(
    clippy::too_many_arguments,
    reason = "what became of the buildings of one group, as the next step needs it"
)]
fn took_them<'a>(
    sites: &[Site],
    items: &[GroupItem<'a>],
    of_site: &[usize],
    found: Vec<Build<'a>>,
    roads: &RoadNear,
    stood: &mut Vec<Standing>,
    buildings: &mut Vec<PlacedBuilding>,
    left: &mut Vec<Left<'a>>,
) {
    for ((item, &k), what) in items.iter().zip(of_site).zip(found) {
        let Some(site) = sites.get(k) else {
            continue;
        };
        match took_place(site.id, item.item.wish.centre, &what) {
            Ok(parts) => buildings.extend(parts),
            // a building without a place is tried once more, over all the groups of the map, before it is dropped
            Err(why) => left.push(Left {
                item: item.clone(),
                site: k,
                why,
            }),
        }
        if let Some(one) = as_standing(site, &what, roads) {
            stood.push(one);
        }
    }
}

/// Places the chosen buildings on the ground as it is (design 6.7 to 6.9): the user's first, then the points of interest
/// of every village and town, then the groups in the order of their lowest id, then the last resort over all of them.
///
/// A group of a village or a town is placed in three steps: the houses beside its streets (design 6.7, rule 2), the main
/// buildings without a side in its yard (rule 4), and its outbuildings behind the main buildings they belong to (rules 4
/// and 6.8). A single building goes along its road first, and a farm is spread (rule 3).
///
/// # Errors
///
/// [`Stopped`] once `input.stop` was asked, between two groups and between two sides of a street; what is built then is
/// thrown away by the caller.
#[expect(
    clippy::too_many_lines,
    reason = "the user's buildings, the points of interest, the groups and the ground"
)]
pub fn place<'a>(input: &PlaceInput<'a>) -> Result<BuildingsBuilt, Stopped> {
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
    let set = ModelSet::for_climate(input.models, input.climate);
    // the stretches the plan's feet are named by, by id: the roads as the plan leaves them
    let stretches: Stretches<'_> = input
        .graph
        .stretches
        .iter()
        .map(|stretch| (stretch.id.as_str(), stretch))
        .collect();
    let mut took_s = StepTimes::default();
    let started = Instant::now();
    let mut buildings = put_buildings(input, &mut space, &mut ground);
    took_s.user = started.elapsed().as_secs_f64();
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
    // the roads as built, once for the map: thousands of pieces, and every building asks for the nearest of them
    let roads = RoadNear::new(input.around);
    // what every group is, before anything of it is placed: the points of interest of a later group stand before the
    // houses of an earlier one (design 6.7, rules 1 and 2)
    let mut plans: Vec<GroupPlan<'_>> = Vec::new();
    let mut reserves: BTreeMap<usize, Vec<&'a Chosen<'a>>> = BTreeMap::new();
    for one in &input.plan.reserve {
        reserves.entry(one.group).or_default().push(one);
    }
    for number in order {
        let Some(group) = input.plan.groups.get(number) else {
            continue;
        };
        let middle = middle_of(sites, &group.members);
        let chosen: Vec<&'a Chosen<'a>> = (group.members.iter())
            .filter_map(|&i| input.plan.chosen.get(i)?.as_ref())
            .collect();
        let of = |chosen: Vec<&'a Chosen<'a>>, dropped: &mut Vec<(BuildingId, DropReason)>| {
            group_plan(
                input, group.kind, &chosen, middle, &rank, &space, &roads, dropped,
            )
        };
        let mut plan = of(chosen, &mut dropped);
        // the plan says already why the houses of the reserve are out
        plan.reserve = of(
            reserves.remove(&number).unwrap_or_default(),
            &mut Vec::new(),
        )
        .parts;
        if !plan.parts.is_empty() {
            plans.push(plan);
        }
    }
    // what no group found a place for, for the last resort over all of them
    let mut left: Vec<Left<'_>> = Vec::new();
    // how many buildings stand only because of the last resort
    let mut saved = 0_usize;
    // 1. the points of interest of every village and town first: a house of an early group must not take the ground a
    // church of a later one needs (design 6.7, rule 2)
    let started = Instant::now();
    let mut none: Vec<Standing> = Vec::new();
    let mut roadside = Roadside::new(input, &stretches);
    for plan in &plans {
        input.stop.check()?;
        if !matches!(plan.kind, GroupKind::Village | GroupKind::Town) {
            continue;
        }
        let mut items: Vec<GroupItem<'_>> = Vec::new();
        let mut of_site: Vec<usize> = Vec::new();
        for part in &plan.parts {
            if !part.point_of_interest() {
                continue;
            }
            // it stays beside its street where the road was moved
            let at = moved_place(
                &stretches,
                part.foot.as_ref(),
                part.item.item.wish.centre,
                input,
                &space,
            );
            items.push(wished_at(&part.item, at, part.item.yard, &space, &roads));
            of_site.push(part.site);
        }
        if items.is_empty() {
            continue;
        }
        let found = place_group(&items, &mut space, &mut ground, &set);
        took_them(
            sites,
            &items,
            &of_site,
            found,
            &roads,
            &mut none,
            &mut buildings,
            &mut left,
        );
    }
    took_s.marks = started.elapsed().as_secs_f64();
    // 2. the groups, in the order of their lowest id
    for plan in &plans {
        input.stop.check()?;
        if matches!(plan.kind, GroupKind::Single | GroupKind::Farm) {
            let started = Instant::now();
            let of_site: Vec<usize> = plan.parts.iter().map(|part| part.site).collect();
            let (items, found) =
                place_small(plan, &mut roadside, &roads, &mut space, &mut ground, &set);
            took_them(
                sites,
                &items,
                &of_site,
                found,
                &roads,
                &mut none,
                &mut buildings,
                &mut left,
            );
            took_s.farms += started.elapsed().as_secs_f64();
            continue;
        }
        let mut yards: Vec<usize> = Vec::new();
        let mut by_side: BTreeMap<SideId, Vec<usize>> = BTreeMap::new();
        for (k, part) in plan.parts.iter().enumerate() {
            // a point of interest has its place already, and an outbuilding goes behind its house
            if part.role != Role::Main || part.model().is_none() {
                continue;
            }
            match part.foot.as_ref() {
                Some(foot) => by_side.entry(foot.side.clone()).or_default().push(k),
                None => yards.push(k),
            }
        }
        // (a) the houses beside the streets, main roads first and then by their side, each side with a front made anew
        // on the room as it then is (design 6.7, rule 2)
        let mut stands: Vec<Standing> = plan.hosts.clone();
        let started = Instant::now();
        let mut side_row = SideRow {
            input,
            stretches: &stretches,
            roads: &roads,
            set: &set,
            space: &mut space,
            ground: &mut ground,
            buildings: &mut buildings,
            stands: &mut stands,
        };
        // the ground of the houses that found no place at their side
        let mut missing: BTreeMap<SideId, f64> = BTreeMap::new();
        for side in sides_in_order(&by_side, &stretches) {
            input.stop.check()?;
            let Some(list) = by_side.get(&side) else {
                continue;
            };
            let Some(refused) = side_row.place(&side, &plan.parts, list) else {
                yards.extend(list);
                continue;
            };
            for (k, wish, why) in refused {
                let Some(part) = plan.parts.get(k) else {
                    continue;
                };
                if input.scale.horizontal < 1.0 {
                    // on a smaller map another house of the street stands instead
                    *missing.entry(side.clone()).or_default() += part.ground_m2();
                    if let Some(site) = sites.get(part.site) {
                        dropped.push((site.id, reason_of(why)));
                    }
                    continue;
                }
                // a house of a side that finds no place is tried over all the groups of the map as well
                left.push(Left {
                    item: wished_at(&part.item, wish, None, side_row.space, &roads),
                    site: part.site,
                    why,
                });
            }
        }
        let instead = side_row.fill(&plan.reserve, &missing)?;
        dropped.retain(|(id, _)| !instead.contains(id));
        took_s.sides += started.elapsed().as_secs_f64();
        // (b) the yard: the main buildings without a side of a street, or whose side has no front
        if !yards.is_empty() {
            let started = Instant::now();
            let items: Vec<GroupItem<'_>> = yards
                .iter()
                .filter_map(|&k| plan.parts.get(k))
                .map(|part| part.item_now(&space, &roads))
                .collect();
            let of_site: Vec<usize> = yards
                .iter()
                .filter_map(|&k| plan.parts.get(k))
                .map(|part| part.site)
                .collect();
            let found = place_group(&items, &mut space, &mut ground, &set);
            took_them(
                sites,
                &items,
                &of_site,
                found,
                &roads,
                &mut stands,
                &mut buildings,
                &mut left,
            );
            took_s.yards += started.elapsed().as_secs_f64();
        }
        // (c) the outbuildings, each behind the main building of its group it belongs to
        let started = Instant::now();
        let mut items: Vec<GroupItem<'_>> = Vec::new();
        let mut of_site: Vec<usize> = Vec::new();
        for part in &plan.parts {
            if part.role != Role::Outbuilding {
                continue;
            }
            let Some(shape) = part.item.built.shape() else {
                continue;
            };
            let Some(site) = sites.get(part.site) else {
                continue;
            };
            let Some(main) = nearest_standing(&stands, site.rect.centre, input.scale) else {
                // no main building of its group stands: an outbuilding is dropped for that (design 6.7, rule 4)
                dropped.push((site.id, DropReason::NoRoom));
                continue;
            };
            items.push(outbuilding_item(part, site, main, &shape, &space, &roads));
            of_site.push(part.site);
        }
        if !items.is_empty() {
            let found = place_group(&items, &mut space, &mut ground, &set);
            for ((item, &k), what) in items.iter().zip(&of_site).zip(found) {
                let Some(site) = sites.get(k) else {
                    continue;
                };
                match took_place(site.id, item.item.wish.centre, &what) {
                    Ok(parts) => buildings.extend(parts),
                    // an outbuilding is not tried over all the groups of the map: it goes (design 6.7, rule 4)
                    Err(why) => dropped.push((site.id, reason_of(why))),
                }
            }
        }
        took_s.outbuildings += started.elapsed().as_secs_f64();
    }
    // 3. the last resort over all groups at once, so that a house of an early group does not take the ground a building
    // of a later group needs for its own place (design 6.7, rule 3)
    let started = Instant::now();
    if !left.is_empty() {
        input.stop.check()?;
        let wishes: Vec<GroupItem<'_>> = left.iter().map(|one| one.item.clone()).collect();
        let placed = last_resort(&wishes, &mut space, &mut ground, &set, input.stop)?;
        for (one, what) in left.iter().zip(placed) {
            let Some(site) = sites.get(one.site) else {
                continue;
            };
            match took_place(site.id, one.item.item.wish.centre, &what) {
                Ok(parts) => {
                    saved += 1;
                    buildings.extend(parts);
                }
                // the reason its own group gave it: the last resort does not change it
                Err(_) => dropped.push((site.id, reason_of(one.why))),
            }
        }
    }
    took_s.last_resort = started.elapsed().as_secs_f64();
    let (heightmap, earth) = ground.finish();
    buildings.sort_by_key(|building| (building.id, building.slot));
    dropped.sort_by_key(|(id, _)| *id);
    Ok(BuildingsBuilt {
        buildings,
        heightmap,
        dropped,
        earth,
        saved,
        took_s,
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
