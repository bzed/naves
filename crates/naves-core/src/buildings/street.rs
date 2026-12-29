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
//! and other models were tried. An ordinary house may still go when there is no room for it within [`ALONG_M`] along its
//! street.

use std::collections::BTreeMap;

use super::face::{fronts, zero_at};
use super::ground::{Ground, Seat};
use super::models::{ModelSet, stand_ins};
use super::place::{Build, Built, NoPlace, Where, take_room, take_seat};
use super::rows::{
    AWAY_MAX_M, AWAY_STEP_M, Front, RowHouse, Stand, in_the_way, row, stand_where, steps_between,
    try_away, wish_of,
};
use super::space::Space;
use super::{BuildingModel, Placed};
use crate::flat::Rect;

/// How far either way along the front a house that the row finds no ground for is tried, in map metres.
const ALONG_M: f64 = 20.0;
/// The step of those places along the front, in map metres.
const ALONG_STEP_M: f64 = 1.0;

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
}

/// The answers of the ground that one search has had, by model, place and turn, so that the same place is asked once:
/// `None` where the ground refused it. It is emptied as soon as something is taken, as the ground changes then.
type Asked = BTreeMap<(usize, u64, u64), Option<Seat>>;

/// The places a house is tried at, the nearest to where the row put it first: up to [`ALONG_M`] either way along the
/// front in steps of [`ALONG_STEP_M`], each with the distances to the road that the row tries, its own first, one metre
/// apart within the bounds. The order is the move along the front plus the change of the distance, and of two places as
/// near, the one earlier along the front goes first. A place in a hole of the front or beyond its ends is none.
fn places_of(base_m: f64, away_m: f64, front: &Front) -> Vec<Place> {
    let away_steps = steps_between(front.away_min_m(), AWAY_MAX_M, AWAY_STEP_M);
    let mut out: Vec<(f64, Place)> = Vec::new();
    let mut along_m = -ALONG_M;
    while along_m <= ALONG_M + 1e-9 {
        let at_m = base_m + along_m;
        if front.on_a_run(at_m) {
            for k in 0..=away_steps.saturating_mul(2) {
                let away = try_away(away_m, k);
                if away < front.away_min_m() - 1e-9 || away > AWAY_MAX_M + 1e-9 {
                    continue;
                }
                out.push((
                    along_m.abs() + (away - away_m).abs(),
                    Place { at_m, away_m: away },
                ));
            }
        }
        along_m += ALONG_STEP_M;
    }
    out.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.at_m.total_cmp(&b.1.at_m))
    });
    out.into_iter().map(|(_, place)| place).collect()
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
    for model in
        std::iter::once(house.model).chain(stand_ins(house.model, &house.house.wall, false, set))
    {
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

/// What a set of houses wants of one front, as the row and the places need it, read from the front and the room as they
/// are before anything of this side is taken.
struct Want<'a> {
    /// The places it is tried at.
    places: Vec<Place>,
    /// The models it may stand as, with their turns.
    candidates: Vec<(&'a BuildingModel, f64)>,
}

/// The room and the ground of one side, as they are, with what the ground has answered so far.
struct Room<'s, 'g> {
    front: &'s Front,
    space: &'s mut Space,
    ground: &'s mut Ground<'g>,
    asked: Asked,
}

impl Room<'_, '_> {
    /// The nearest of `places` where a model of `model` turned by `turn` stands, with its seat, taken in both; `None`
    /// when there is none. `refused` says whether the ground turned down a place that was free.
    fn nearest<'a>(
        &mut self,
        house: &SideHouse<'a>,
        model: &'a BuildingModel,
        turn: f64,
        places: &[Place],
    ) -> (Option<(Stand, Seat)>, bool) {
        let shape = &model.shape;
        let own = house.as_row(model);
        let mut refused = false;
        for place in places {
            let Some(stand) = stand_where(shape, self.front, turn, place.at_m, place.away_m) else {
                continue;
            };
            // the room is asked first: it is cheap, and the ground is the slow part of the work
            if !in_the_way(&stand, &own, self.front, self.space, &[], &[]).is_empty() {
                continue;
            }
            let at = Where {
                centre: stand.centre,
                yaw: stand.yaw,
                max_move_m: house.max_move_m,
                row_house: house.house.row_house,
            };
            let key = (
                std::ptr::from_ref(model).addr(),
                place.at_m.to_bits(),
                place.away_m.to_bits(),
            );
            let seat = match self.asked.get(&key) {
                Some(Some(seat)) => Some(seat.clone()),
                Some(None) => None,
                None => {
                    let parts = [placed_of(model, stand)];
                    let found = self.ground.seat(&parts, house.max_move_m).ok();
                    let _ = self.asked.insert(key, found.clone());
                    found
                }
            };
            let Some(seat) = seat else {
                refused = true;
                continue;
            };
            let kept = fronts(shape, stand.centre, stand.yaw);
            take_room(shape, &at, &seat, &kept, self.space, self.ground);
            self.asked.clear();
            return (Some((stand, seat)), refused);
        }
        (None, refused)
    }
}

/// The one model of a house where it stands.
fn placed_of(model: &BuildingModel, stand: Stand) -> Placed<'_> {
    Placed {
        model,
        at: zero_at(&model.shape, stand.centre, stand.yaw),
        yaw: stand.yaw,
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
#[expect(
    clippy::too_many_lines,
    reason = "the houses where the row puts them, then the others: another place, then another model"
)]
#[expect(
    clippy::similar_names,
    reason = "`set` is the models of the catalogue, `seat` the height the ground gives a building"
)]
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
    // what each house wants, read from the front and the room before anything of this side is taken
    let wants: Vec<Option<Want<'a>>> = rows
        .iter()
        .zip(houses)
        .enumerate()
        .map(|(i, (row_house, house))| {
            let (foot_m, _, own_away_m) = wish_of(row_house, &house.model.shape, front, space)?;
            let (base_m, away_m) = match stands.get(i) {
                Some(Ok(stand)) => (stand.at_m, stand.away_m),
                _ => (foot_m, own_away_m),
            };
            let candidates = candidates_of(house, row_house, front, space, set);
            let places = places_of(base_m, away_m, front);
            Some(Want { places, candidates })
        })
        .collect();
    let mut room = Room {
        front,
        space,
        ground,
        asked: Asked::new(),
    };
    // where the row puts them, the more worth first: the ground takes them there or leaves them to the places to come
    for &i in &order {
        let (Some(house), Some(Ok(stand))) = (houses.get(i), stands.get(i)) else {
            continue;
        };
        let kept = fronts(&house.model.shape, stand.centre, stand.yaw);
        let at = Where {
            centre: stand.centre,
            yaw: stand.yaw,
            max_move_m: house.max_move_m,
            row_house: house.house.row_house,
        };
        let Some(seat) = take_seat(
            &Built::Model(house.model),
            &kept,
            &at,
            room.space,
            room.ground,
        ) else {
            continue;
        };
        room.asked.clear();
        if let Some(slot) = out.get_mut(i) {
            *slot = Some(Build::Stands {
                standing: Built::Model(house.model),
                centre: stand.centre,
                yaw: stand.yaw,
                seat,
            });
        }
    }
    // the others on what those left: another place, then another model
    for &i in &order {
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
        let mut refused_ground = false;
        let mut found: Option<(Stand, Seat, &'a BuildingModel)> = None;
        // the model it was chosen as, where the row would put it or at another place
        if let Some(&(model, turn)) = want.candidates.first() {
            let (one, refused) = room.nearest(house, model, turn, &want.places);
            refused_ground |= refused;
            found = one.map(|(stand, seat)| (stand, seat, model));
        }
        // the models that may stand in for it, the deeper foundation first when the ground refused the one it wants
        if found.is_none() {
            for k in order_of_models(&want.candidates, refused_ground) {
                let Some(&(model, turn)) = want.candidates.get(k) else {
                    continue;
                };
                let (one, refused) = room.nearest(house, model, turn, &want.places);
                refused_ground |= refused;
                if let Some((stand, seat)) = one {
                    found = Some((stand, seat, model));
                    break;
                }
            }
        }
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
    out.into_iter()
        .map(|one| one.unwrap_or(Build::Dropped(NoPlace::Room)))
        .collect()
}

/// The order the houses go in: the more worth first, then the one that wants to stand earlier, then the smaller, then the
/// index. Houses that agree in all of it are the same house for this side, so their order changes nothing.
fn order_of_houses(a: usize, b: usize, houses: &[SideHouse<'_>]) -> std::cmp::Ordering {
    let key = |i: usize| {
        houses
            .get(i)
            .map_or((0.0, f64::NAN, "", 0.0, 0.0), |house| {
                let shape = &house.model.shape;
                (
                    house.house.worth,
                    house.house.along_m,
                    house.model.path.as_str(),
                    shape.rect.half.0,
                    shape.rect.half.1,
                )
            })
    };
    let (one, other) = (key(a), key(b));
    other
        .0
        .total_cmp(&one.0)
        .then_with(|| one.1.total_cmp(&other.1))
        .then_with(|| one.2.cmp(other.2))
        .then_with(|| one.3.total_cmp(&other.3))
        .then_with(|| one.4.total_cmp(&other.4))
        .then_with(|| a.cmp(&b))
}
