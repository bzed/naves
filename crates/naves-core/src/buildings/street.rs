// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The houses of one side of a street on the ground and in the room as they are (design 6.7, step 2, and 6.8). Lengths
//! are map metres.
//!
//! [`row`] gives the houses a place by geometry alone: the side of the street as it was built, in the room as it is. The
//! ground then decides which of them stand. A house that the ground refuses is tried at another place along the street
//! and at another distance to the road, and, where the ground refused the model it was chosen as, as a smaller model that
//! may stand in for it — the deeper foundation first on a slope, as its foundation reaches further into the ground.
//!
//! Spreading them rather than dropping them is worth it: of the houses beside the streets of a town an earlier study lost
//! 44 % of the ordinary ones for want of ground at one place with one model, and 21 % when other places along the street
//! and other models were tried. An ordinary house may still go when there is no room for it within [`REACH_M`] of its
//! foot along its street.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use super::face::{fronts, zero_at};
use super::ground::{Ground, Seat};
use super::models::{ModelSet, stand_ins};
use super::place::{Build, Built, NoPlace, Where, take_room, take_seat};
use super::rows::{
    AWAY_MAX_M, Front, RoadEnd, RowHouse, Stand, in_the_way, row, stand_round, stand_where,
    steps_between, try_away, wish_of,
};
use super::space::Space;
use super::stage::REACH_M;
use super::{BuildingModel, HouseSet, Placed, Shape};
use crate::flat::{Point, Rect};

/// How far from the place the row found a house is looked for in steps of a metre, in map metres.
const NEAR_M: f64 = 20.0;
/// The step of those places within [`NEAR_M`], in map metres.
const NEAR_STEP_M: f64 = 1.0;
/// The step of the places further off than [`NEAR_M`], up to [`REACH_M`] from the foot of the house, in map metres.
const FAR_STEP_M: f64 = 2.0;
/// The step of the places of a house that stands at a road by itself, along the road, round its end and away from it, in
/// map metres: no row has to close up to it, and it asks for many more places than a house of a row.
const ONE_STEP_M: f64 = 2.0;

/// What a house of a street side wants of the front: a [`super::RowHouse`] without the model, which [`SideHouse`]
/// brings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HouseWish {
    /// The foot point of the planned stretch: how far along it the house wants to stand.
    pub along_m: f64,
    /// In reality from its wall to the edge of the road.
    pub away_m: f64,
    /// The real building as it stands, for the turn of the model.
    pub wall: Rect,
    /// How important it is: of two that cannot both stand, the one with less worth goes.
    pub worth: f64,
    /// A house made to stand wall to wall: it keeps nothing from the row houses beside it.
    pub row_house: bool,
}

/// A house of one side of a street, as [`place_side`] needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SideHouse<'a> {
    /// What it wants of the front.
    pub house: HouseWish,
    /// The model it is chosen as.
    pub model: &'a BuildingModel,
    /// The set of the houses around it, if the plan knows one: what stands in for its model is of that before any other.
    pub look: Option<HouseSet>,
    /// The most the ground may be moved for it.
    pub max_move_m: f64,
}

impl<'a> SideHouse<'a> {
    /// The house as the row needs it, with the shape of `model`.
    fn as_row(&self, model: &'a BuildingModel) -> RowHouse<'a> {
        RowHouse {
            shape: &model.shape,
            along_m: self.house.along_m,
            away_m: self.house.away_m,
            wall: self.house.wall,
            worth: self.house.worth,
            row_house: self.house.row_house,
        }
    }
}

/// One place that a house which finds no ground where the row put it is tried at.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    /// How far along the front.
    at_m: f64,
    /// How far from the edge of the road.
    away_m: f64,
    /// Round which end of the road and by which angle it lies, for a place beyond that end.
    round: Option<(RoadEnd, f64)>,
}

impl Place {
    /// Where a model of `shape` stands there, turned by `turn` against the road.
    fn stand(&self, shape: &Shape, front: &Front, turn: f64) -> Option<Stand> {
        match &self.round {
            None => stand_where(shape, front, turn, self.at_m, self.away_m),
            Some((end, by)) => Some(stand_round(shape, front, turn, end, *by, self.away_m)),
        }
    }
}

/// What one house wants of one front, as the places and the models need it, read from the front and the room as they
/// are before anything of this side is taken.
struct Want<'a> {
    /// The places it is tried at, the nearest first.
    places: Vec<Place>,
    /// The models it may stand as, with the turn each would have.
    candidates: Vec<(&'a BuildingModel, f64)>,
    /// The place of the real building, for a house that stands nowhere further than [`REACH_M`] from it, whatever model it
    /// stands as; a house of a row is held by its foot alone.
    around: Option<Point>,
}

impl Want<'_> {
    /// Whether a house may stand at `stand` as far as its reach goes.
    fn reaches(&self, stand: &Stand) -> bool {
        let to = stand.centre;
        (self.around).is_none_or(|at| (to.0 - at.0).hypot(to.1 - at.1) <= REACH_M)
    }
}

/// The places a house is tried at, the nearest to where the row put it first: up to [`REACH_M`] from its foot, in steps
/// of `step_m` up to [`NEAR_M`] and of [`FAR_STEP_M`] beyond, each with the distances to the road within the bounds of the
/// row, its own first, `step_m` apart as well. The order is the way from the place the row found plus the
/// change of the distance, and of two places as near, the one earlier along the front goes first. A place in a hole of
/// the front, beyond its ends or further than [`REACH_M`] from the foot is none.
fn places_of(base_m: f64, foot_m: f64, away_m: f64, step_m: f64, front: &Front) -> Vec<Place> {
    let aways = aways_of(away_m, step_m, front);
    let mut out: Vec<(f64, Place)> = Vec::new();
    let mut add = |along_m: f64| {
        let at_m = base_m + along_m;
        if (at_m - foot_m).abs() > REACH_M + 1e-9 || !front.on_a_run(at_m) {
            return;
        }
        for &away in &aways {
            let way = along_m.abs() + (away - away_m).abs();
            out.push((
                way,
                Place {
                    at_m,
                    away_m: away,
                    round: None,
                },
            ));
        }
    };
    // the whole reach around the foot, not only around the place the row found: a house the row moved is tried at the
    // places its own foot allows as well, the nearest to the place the row found first
    let (low, high) = (foot_m - REACH_M - base_m, foot_m + REACH_M - base_m);
    for along in ways_along(low, high, step_m) {
        add(along);
    }
    out.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.at_m.total_cmp(&b.1.at_m))
    });
    out.into_iter().map(|(_, place)| place).collect()
}

/// The distances to the road a house that asks for `own` is tried at: its own first, then the others within the bounds of
/// `front`, `step_m` apart.
fn aways_of(own: f64, step_m: f64, front: &Front) -> Vec<f64> {
    let steps = steps_between(front.away_min_m(), AWAY_MAX_M, step_m);
    (0..=steps.saturating_mul(2))
        .map(|k| try_away(own, k, step_m))
        .filter(|away| (front.away_min_m() - 1e-9..=AWAY_MAX_M + 1e-9).contains(away))
        .collect()
}

/// The ways along the front that lie between `low` and `high`, from the place the row found: every `step_m` up to
/// [`NEAR_M`] to either side of it and every [`FAR_STEP_M`] beyond.
fn ways_along(low: f64, high: f64, step_m: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut way = 0.0;
    while way <= high.abs().max(low.abs()) + 1e-9 {
        out.extend([-way, way]);
        way += if way < NEAR_M - 1e-9 {
            step_m
        } else {
            FAR_STEP_M
        };
    }
    out.retain(|way| (low - 1e-9..=high + 1e-9).contains(way));
    out.dedup();
    out
}

/// The models a house may stand as, with the turn each would have there: the one it was chosen as first, then the ones
/// that may stand in for it, in the order of [`stand_ins`]. A model the front has no line for is left out.
fn candidates_of<'a>(
    house: &SideHouse<'a>,
    row_house: &RowHouse<'_>,
    front: &Front,
    space: &Space,
    set: &ModelSet<'a>,
) -> Vec<(&'a BuildingModel, f64)> {
    let mut out: Vec<(&'a BuildingModel, f64)> = Vec::new();
    for model in std::iter::once(house.model).chain(stand_ins(
        house.model,
        &house.house.wall,
        false,
        house.look,
        set,
    )) {
        let Some((_, turn, _)) = wish_of(row_house, &model.shape, front, space) else {
            continue;
        };
        out.push((model, turn));
    }
    out
}

/// The numbers of the models of `candidates` after the first one, in the order they are tried: the ones whose foundation
/// reaches as deep as that of the model the house was chosen as first when `deeper_first`, each half in the order of the
/// list.
fn order_of_models(candidates: &[(&BuildingModel, f64)], deeper_first: bool) -> Vec<usize> {
    let mut order: Vec<usize> = (1..candidates.len()).collect();
    if deeper_first {
        let depth = candidates
            .first()
            .map_or(0.0, |(model, _)| model.shape.depth);
        // a stable sort keeps the order of the list inside each half
        order.sort_by_key(|&k| match candidates.get(k) {
            Some((model, _))
                if model.shape.depth.is_finite() && model.shape.depth >= depth - 1e-9 =>
            {
                0_u8
            }
            _ => 1,
        });
    }
    order
}

/// What every house of the side wants of the front, read from the front and the room as they are now.
fn wants_of<'a>(
    houses: &[SideHouse<'a>],
    stands: &[Result<Stand, super::rows::NoStand>],
    front: &Front,
    space: &Space,
    set: &ModelSet<'a>,
) -> Vec<Option<Want<'a>>> {
    houses
        .iter()
        .enumerate()
        .map(|(i, house)| {
            let row_house = house.as_row(house.model);
            let (foot_m, _, own_away_m) = wish_of(&row_house, &house.model.shape, front, space)?;
            let (base_m, away_m) = match stands.get(i) {
                Some(Ok(stand)) => (stand.at_m, stand.away_m),
                _ => (foot_m, own_away_m),
            };
            Some(Want {
                places: places_of(base_m, foot_m, away_m, NEAR_STEP_M, front),
                candidates: candidates_of(house, &row_house, front, space, set),
                around: None,
            })
        })
        .collect()
}

/// The room and the ground of one side, as they are.
struct Room<'s, 'g> {
    front: &'s Front,
    space: &'s mut Space,
    ground: &'s mut Ground<'g>,
}

impl Room<'_, '_> {
    /// The nearest of the places of `want` where a model of `model` turned by `turn` stands, taken in both; `None` when
    /// there is none. `refused` says whether the ground turned down a place that was free.
    fn nearest<'a>(
        &mut self,
        house: &SideHouse<'a>,
        model: &'a BuildingModel,
        turn: f64,
        want: &Want<'_>,
    ) -> (Option<(Stand, Seat)>, bool) {
        let shape = &model.shape;
        let own = house.as_row(model);
        let max_move_m = house.max_move_m;
        // the room and the ground only read what they are asked, so the places of one model may be asked side by side:
        // of those that take it the first in order stands, so that the answer does not depend on the threads
        let front: &Front = self.front;
        let space: &Space = self.space;
        let ground: &Ground = self.ground;
        let refused = AtomicBool::new(false);
        let found = want.places.par_iter().find_map_first(|place| {
            let stand = place.stand(shape, front, turn)?;
            if !want.reaches(&stand) {
                return None;
            }
            // the room is asked first: it is cheap, and the ground is the slow part of the work
            if !in_the_way(&stand, &own, front, space, &[], &[]).is_empty() {
                return None;
            }
            let parts = [Placed {
                model,
                at: zero_at(shape, stand.centre, stand.yaw),
                yaw: stand.yaw,
            }];
            if let Ok(seat) = ground.seat(&parts, max_move_m) {
                Some((stand, seat))
            } else {
                refused.store(true, Ordering::Relaxed);
                None
            }
        });
        // only when nothing was found were all the places asked, and only then does it matter that the ground refused
        // one of them
        let refused = refused.load(Ordering::Relaxed);
        let Some((stand, seat)) = found else {
            return (None, refused);
        };
        let at = Where {
            centre: stand.centre,
            yaw: stand.yaw,
            max_move_m,
            row_house: house.house.row_house,
            // a house of a side keeps no half-plane: that is an outbuilding's (design 6.7, rule 4)
            behind: None,
        };
        let kept = fronts(shape, stand.centre, stand.yaw);
        take_room(shape, &at, &seat, &kept, self.space, self.ground);
        (Some((stand, seat)), refused)
    }
}

/// The houses of one side of a street on the ground and in the space as they are, in the order of `houses`: where the row
/// puts them if the ground takes them there, else at another place along the street and another distance to the road,
/// else as a model that may stand in for the one they were chosen as, else dropped, for the room or for the ground.
///
/// The houses go the more worth first, so that a house of more worth takes the ground of a lesser one. A house that has no
/// place on the front at all is dropped for want of room. A house that is dropped for the ground is dropped for it when a
/// free place was refused there; one that only found occupied places anywhere is dropped for the room.
#[must_use]
pub fn place_side<'a>(
    houses: &[SideHouse<'a>],
    front: &Front,
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
) -> Vec<Build<'a>> {
    let mut out: Vec<Option<Build<'a>>> = (0..houses.len()).map(|_| None).collect();
    let mut order: Vec<usize> = (0..houses.len()).collect();
    order.sort_by(|&a, &b| order_of_houses(a, b, houses));
    let rows: Vec<RowHouse<'_>> = houses
        .iter()
        .map(|house| house.as_row(house.model))
        .collect();
    let stands = row(&rows, front, space);
    let wants = wants_of(houses, &stands, front, space, set);
    let mut room = Room {
        front,
        space,
        ground,
    };
    // where the row puts them, the more worth first: the ground takes them there or leaves them to the places to come
    where_the_row_puts_them(houses, &stands, &order, &mut room, &mut out);
    // the others on what those left: another place, then another model
    elsewhere(houses, &wants, &order, &mut room, &mut out);
    out.into_iter()
        .map(|one| one.unwrap_or(Build::Dropped(NoPlace::Room)))
        .collect()
}

/// The place of a house that stands at a road by itself and in no row (design 6.7, rule 3), taken in the room and on the
/// ground: the nearest to its foot along the road and, where the road ends, round that end, up to [`REACH_M`] away, each
/// at its real distance to the road first and then at the others within the bounds of a row, as its own model and then
/// as one that may stand in for it. `at` is the place of the real building, moved with its road.
#[must_use]
pub(super) fn place_one<'a>(
    house: &SideHouse<'a>,
    at: Point,
    front: &Front,
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
) -> Build<'a> {
    let row_house = house.as_row(house.model);
    let Some((foot_m, _, away_m)) = wish_of(&row_house, &house.model.shape, front, space) else {
        return Build::Dropped(NoPlace::Room);
    };
    let candidates = candidates_of(house, &row_house, front, space, set);
    let want = Want {
        places: places_of_one(foot_m, away_m, at, front),
        candidates,
        // the foot may lie far from the building, where only a part of the road was built
        around: Some(at),
    };
    let mut out = [None];
    let mut room = Room {
        front,
        space,
        ground,
    };
    elsewhere(
        std::slice::from_ref(house),
        &[Some(want)],
        &[0],
        &mut room,
        &mut out,
    );
    let [build] = out;
    build.unwrap_or(Build::Dropped(NoPlace::Room))
}

/// The places of a house that stands at a road by itself, the nearest first: those of [`places_of`] along the road and
/// the ones round its ends, every [`ONE_STEP_M`] along the way its wall goes there, from beside the road on its own
/// side to beside it on the other. The road and the way round its end are one line, along which the distance to the foot
/// is measured: a house that stands beyond the end is tried round it first and then back along the road.
fn places_of_one(foot_m: f64, away_m: f64, at: Point, front: &Front) -> Vec<Place> {
    // the end the house stands beyond, and how far round it
    let beyond = front
        .ends()
        .iter()
        .filter(|end| (end.at_m - foot_m).abs() < 1e-6)
        .map(|end| (end.at_m, front.angle_round(end, at)))
        .find(|(_, by)| *by > 0.0);
    // the way round the end is measured at the distance to the road it has in reality
    let round_m = |by: f64| by * (front.half_m() + away_m);
    let past_m = beyond.map_or(0.0, |(_, by)| round_m(by));
    let aways = aways_of(away_m, ONE_STEP_M, front);
    let mut out: Vec<(f64, Place)> = places_of(foot_m, foot_m, away_m, ONE_STEP_M, front)
        .into_iter()
        .map(|place| {
            let way = (place.at_m - foot_m).abs() + past_m + (place.away_m - away_m).abs();
            (way, place)
        })
        .collect();
    for end in front.ends() {
        let to_end = (end.at_m - foot_m).abs();
        let own = beyond.filter(|(at_m, _)| (at_m - end.at_m).abs() < 1e-6);
        let from = own.map_or(0.0, |(_, by)| by);
        for &away in &aways {
            let step = ONE_STEP_M / (front.half_m() + away);
            for way in ways_round(from, step) {
                let by = from + way;
                let far = to_end + round_m(way.abs());
                if far <= REACH_M {
                    let place = Place {
                        at_m: end.at_m,
                        away_m: away,
                        round: Some((*end, by)),
                    };
                    out.push((far + (away - away_m).abs(), place));
                }
            }
        }
    }
    // of two as near the one round the end goes first, then the earlier along the road, then the one nearer its side
    let by = |place: &Place| place.round.map_or(f64::INFINITY, |(_, by)| by);
    out.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| by(&a.1).total_cmp(&by(&b.1)))
            .then_with(|| a.1.at_m.total_cmp(&b.1.at_m))
    });
    out.into_iter().map(|(_, place)| place).collect()
}

/// The angles from `from` in steps of `step` to either side that stay between beside the road on its own side and beside
/// it on the other.
fn ways_round(from: f64, step: f64) -> Vec<f64> {
    let mut out = vec![0.0];
    let mut way = step;
    while way <= PI {
        out.extend([-way, way]);
        way += step;
    }
    out.retain(|way| (0.0..=PI).contains(&(from + way)));
    out
}

/// The houses the row gave a place, the more worth first: each is taken where the row puts it when the ground takes it
/// there.
fn where_the_row_puts_them<'a>(
    houses: &[SideHouse<'a>],
    stands: &[Result<Stand, super::rows::NoStand>],
    order: &[usize],
    room: &mut Room<'_, '_>,
    out: &mut [Option<Build<'a>>],
) {
    for &i in order {
        let (Some(house), Some(Ok(stand))) = (houses.get(i), stands.get(i)) else {
            continue;
        };
        let at = Where {
            centre: stand.centre,
            yaw: stand.yaw,
            max_move_m: house.max_move_m,
            row_house: house.house.row_house,
            // a house of a side keeps no half-plane: that is an outbuilding's (design 6.7, rule 4)
            behind: None,
        };
        let kept = fronts(&house.model.shape, stand.centre, stand.yaw);
        let Some(seat) = take_seat(
            &Built::Model(house.model),
            &kept,
            &at,
            room.space,
            room.ground,
        ) else {
            continue;
        };
        if let Some(slot) = out.get_mut(i) {
            *slot = Some(Build::Stands {
                standing: Built::Model(house.model),
                centre: stand.centre,
                yaw: stand.yaw,
                seat,
            });
        }
    }
}

/// The houses the row left, the more worth first, each on what those before it left: another place along the street and
/// another distance to the road, then another model.
fn elsewhere<'a>(
    houses: &[SideHouse<'a>],
    wants: &[Option<Want<'a>>],
    order: &[usize],
    room: &mut Room<'_, '_>,
    out: &mut [Option<Build<'a>>],
) {
    for &i in order {
        if out.get(i).is_some_and(Option::is_some) {
            continue;
        }
        let Some(house) = houses.get(i) else {
            continue;
        };
        let Some(want) = wants.get(i).and_then(Option::as_ref) else {
            if let Some(slot) = out.get_mut(i) {
                *slot = Some(Build::Dropped(NoPlace::Room));
            }
            continue;
        };
        let (found, refused_ground) = best_of(house, want, room);
        let why = if refused_ground {
            NoPlace::Ground
        } else {
            NoPlace::Room
        };
        if let Some(slot) = out.get_mut(i) {
            *slot = Some(match found {
                Some((stand, seat, model)) => Build::Stands {
                    standing: Built::Model(model),
                    centre: stand.centre,
                    yaw: stand.yaw,
                    seat,
                },
                None => Build::Dropped(why),
            });
        }
    }
}

/// The first place of a house among the versions it may stand as: the model it was chosen as first, where the row would
/// put it or at another place, then the models that may stand in for it, the deeper foundation first when the ground
/// refused that model. `refused` says whether the ground refused a free place anywhere.
fn best_of<'a>(
    house: &SideHouse<'a>,
    want: &Want<'a>,
    room: &mut Room<'_, '_>,
) -> (Option<(Stand, Seat, &'a BuildingModel)>, bool) {
    let mut refused_ground = false;
    if let Some(&(model, turn)) = want.candidates.first() {
        let (one, refused) = room.nearest(house, model, turn, want);
        refused_ground |= refused;
        if let Some((stand, seat)) = one {
            return (Some((stand, seat, model)), refused_ground);
        }
    }
    for k in order_of_models(&want.candidates, refused_ground) {
        let Some(&(model, turn)) = want.candidates.get(k) else {
            continue;
        };
        let (one, refused) = room.nearest(house, model, turn, want);
        refused_ground |= refused;
        if let Some((stand, seat)) = one {
            return (Some((stand, seat, model)), refused_ground);
        }
    }
    (None, refused_ground)
}

/// What a house of a side is in itself, for the order that must not depend on the order of the input.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HouseKey<'a> {
    worth: f64,
    along_m: f64,
    path: &'a str,
    half: (f64, f64),
    wall: Rect,
    row_house: bool,
    away_m: f64,
    max_move_m: f64,
}

impl HouseKey<'_> {
    /// The two keys in the order the houses go in: the more worth first, then the one that wants to stand earlier,
    /// then the smaller, then the wall of the real building, the kind, the distance to the road and the limit.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .worth
            .total_cmp(&self.worth)
            .then_with(|| self.along_m.total_cmp(&other.along_m))
            .then_with(|| self.path.cmp(other.path))
            .then_with(|| self.half.0.total_cmp(&other.half.0))
            .then_with(|| self.half.1.total_cmp(&other.half.1))
            .then_with(|| self.away_m.total_cmp(&other.away_m))
            .then_with(|| self.wall.centre.0.total_cmp(&other.wall.centre.0))
            .then_with(|| self.wall.centre.1.total_cmp(&other.wall.centre.1))
            .then_with(|| self.wall.along.0.total_cmp(&other.wall.along.0))
            .then_with(|| self.wall.along.1.total_cmp(&other.wall.along.1))
            .then_with(|| self.wall.half.0.total_cmp(&other.wall.half.0))
            .then_with(|| self.wall.half.1.total_cmp(&other.wall.half.1))
            .then_with(|| self.row_house.cmp(&other.row_house))
            .then_with(|| self.max_move_m.total_cmp(&other.max_move_m))
    }
}

/// The order the houses go in, from the houses themselves: only two that agree in every field of [`HouseKey`] tie, and
/// then their order in the input says nothing that another input could not say differently.
fn order_of_houses(a: usize, b: usize, houses: &[SideHouse<'_>]) -> std::cmp::Ordering {
    let key = |i: usize| {
        houses.get(i).map_or(
            HouseKey {
                worth: 0.0,
                along_m: f64::NAN,
                path: "",
                half: (0.0, 0.0),
                wall: Rect {
                    centre: (0.0, 0.0),
                    along: (0.0, 0.0),
                    half: (0.0, 0.0),
                },
                row_house: false,
                away_m: 0.0,
                max_move_m: 0.0,
            },
            |house| {
                let shape = &house.model.shape;
                HouseKey {
                    worth: house.house.worth,
                    along_m: house.house.along_m,
                    path: house.model.path.as_str(),
                    half: (shape.rect.half.0, shape.rect.half.1),
                    wall: house.house.wall,
                    row_house: house.house.row_house,
                    away_m: house.house.away_m,
                    max_move_m: house.max_move_m,
                }
            },
        )
    };
    key(a).cmp(&key(b)).then_with(|| a.cmp(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_metre_near_the_row_is_tried_whatever_the_foot_is() {
        // a foot 7 m and one 8 m before the place the row found: the reach begins at an odd and at an even metre
        for foot in [-7.0, -8.0] {
            let ways = ways_along(foot - REACH_M, foot + REACH_M, NEAR_STEP_M);
            for metre in -20..=20 {
                let wanted = f64::from(metre);
                assert!(
                    ways.iter().any(|way| (way - wanted).abs() < 1e-9),
                    "{wanted} is not tried from a foot at {foot}: {ways:?}"
                );
            }
            let reached = |way: f64| ways.iter().any(|one| (one - way).abs() <= FAR_STEP_M);
            assert!(
                reached(foot - REACH_M) && reached(foot + REACH_M),
                "{ways:?}"
            );
            assert!(ways.iter().all(|way| (way - foot).abs() <= REACH_M + 1e-9));
        }
    }
}
