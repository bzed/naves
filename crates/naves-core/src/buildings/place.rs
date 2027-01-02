// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A group of buildings on the ground as it is (design 6.7, rule 3). Lengths are map metres.
//!
//! [`spread`] is given the ground before its group, so the buildings of one group refuse each other: what one of them
//! takes is no ground for the next (in the study 143 of 2102 lost that way). Here the group is placed in the order of
//! the buildings' worth, each on the ground as the ones before it left it, and a building that finds no place is
//! spread again among what is taken, with the ground as it is: up to [`ROUNDS`] rounds. The ones left are tried with
//! the next lower model, turned again, one round each, until none is left or there is no lower model.
//!
//! The first round is [`spread`] on the ground before the group, so that the buildings do not refuse each other for
//! ground they will take: that is what the caller would do on its own.
//!
//! A building stays on its own side of a road, but for two exceptions. A **landmark** for which no place of its own is
//! found, with any of the models it may stand as, takes the nearest place across **any** road, a main one too, before
//! the others of its group are placed, as they would take that ground otherwise ([`across_the_road`]). And the
//! buildings that are left when every group of the map has been placed take the nearest place across a **small** road,
//! with the space and the ground as the buildings that stand left them ([`last_resort`], which the stage calls once,
//! after its loop over the groups).

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::face::{
    best_yaw, footprint, fronts, landmark_fronts, palace_places, palace_shape, zero_at,
};
use super::ground::{Ground, Placed, Seat};
use super::models::{ModelSet, smaller_palace, stand_ins};
use super::space::Space;
use super::spread::{Cross, Fate, Item, WhyDropped, nearest, spread};
use super::{BuildingModel, HouseSet, Part, Shape};
use crate::flat::{Point, Rect, dot};
use crate::stop::{Stop, Stopped};

/// How often the buildings without a place are spread again among what is taken.
const ROUNDS: usize = 4;
/// The most rounds of standing in, to be safe against a list that would never end. The longest list of the example is
/// 13, and a group is placed per group, so this is never reached.
const STEPS: usize = 64;

/// What a building is made of.
#[derive(Debug, Clone, PartialEq)]
pub enum Built<'a> {
    /// One model.
    Model(&'a BuildingModel),
    /// The parts of a palace, in the frame of the whole ([`Part`]).
    Palace(Vec<Part<'a>>),
}

impl<'a> Built<'a> {
    /// The outline and the size of what stands; None for a palace without parts.
    #[must_use]
    pub fn shape(&self) -> Option<Shape> {
        match self {
            Self::Model(model) => Some(model.shape.clone()),
            Self::Palace(parts) => palace_shape(parts),
        }
    }

    /// The models where they stand, with the middle of the building at `centre` and the turn `yaw`.
    #[must_use]
    pub fn placed(&self, centre: Point, yaw: f64) -> Vec<Placed<'a>> {
        match self {
            Self::Model(model) => vec![Placed {
                model,
                at: zero_at(&model.shape, centre, yaw),
                yaw,
            }],
            Self::Palace(parts) => palace_places(parts, centre, yaw)
                .into_iter()
                .zip(parts)
                .map(|((at, yaw), part)| Placed {
                    model: part.model,
                    at,
                    yaw,
                })
                .collect(),
        }
    }

    /// A palace one part less, then the small one. A palace is the one thing that does not stand in by
    /// [`stand_ins`]: its parts are no model that stands for the real building (Ruling 64).
    fn fewer_parts(&self, set: &ModelSet<'a>) -> Option<Self> {
        let Self::Palace(parts) = self else {
            return None;
        };
        let fewer = smaller_palace(parts, set);
        if fewer.is_empty() || &fewer == parts {
            None
        } else {
            Some(Self::Palace(fewer))
        }
    }

    /// The file of the model, or the files of the parts, for a report.
    #[must_use]
    pub fn path(&self) -> String {
        match self {
            Self::Model(model) => model.path.clone(),
            Self::Palace(parts) => parts
                .iter()
                .map(|part| part.model.path.as_str())
                .collect::<Vec<&str>>()
                .join(" "),
        }
    }
}

/// A line that a building may not pass: no corner of it nearer to the road than the front wall of the building it
/// belongs to (design 6.7, rule 4). An outbuilding stays behind the row of its house, never before it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Behind {
    /// The middle of the front wall.
    pub at: Point,
    /// The unit direction away from the road, the side the building keeps to.
    pub away: Point,
    /// How far from `at` along `away` the nearest corner has to stand at the least, in map metres.
    pub room_m: f64,
}

/// One building of a group: what it wants, and what it may stand as.
#[derive(Debug, Clone)]
pub struct GroupItem<'a> {
    /// What it wants: its site, its rectangle as it is turned by [`GroupItem::yaw`], its reach and its worth.
    pub item: Item,
    /// The real building as it stands, for the turn of another model ([`best_yaw`]).
    pub wall: Rect,
    /// The unit direction from the wish to the road, if there is one.
    pub road: Option<Point>,
    /// The unit direction from the wish to the yard, if there is one.
    pub yard: Option<Point>,
    /// The model, or the parts of the palace, it is tried with first.
    pub built: Built<'a>,
    /// The most the ground may be moved for it.
    pub max_move_m: f64,
    /// Whether it is a landmark: a landmark may be stepped down to a model much smaller than the real building, only
    /// not to a much larger one (design 6.5, Ruling 63).
    pub landmark: bool,
    /// The set of the houses around it, if the plan knows one: what stands in for its model is of that before any other.
    pub look: Option<HouseSet>,
    /// The turn of its model at the wish (design 6.7: settled there, before spreading).
    pub yaw: f64,
    /// The line it may not pass, for an outbuilding that stays behind the row of its house. `None` for everything else,
    /// and then nothing of the placing changes.
    pub behind: Option<Behind>,
}

/// Why a building of a group stands nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoPlace {
    /// There was no room for it: in a conflict with the ones placed before it, or with an obstacle.
    Room,
    /// Nowhere within its reach was ground that takes it.
    Ground,
}

/// What became of a building of a group.
#[derive(Debug, Clone, PartialEq)]
pub enum Build<'a> {
    /// It stands.
    Stands {
        /// The model, or the parts of the palace, that stand.
        standing: Built<'a>,
        /// The middle of its rectangle on the map.
        centre: Point,
        /// Its turn.
        yaw: f64,
        /// The height the ground gives it.
        seat: Seat,
    },
    /// It has no place.
    Dropped(NoPlace),
}

/// The guesses, the more important first: by worth, then by site, then by the order they came in.
fn worth_order(items: &[GroupItem<'_>], which: &[usize]) -> Vec<usize> {
    let key = |i: usize| {
        items
            .get(i)
            .map_or((0.0, 0, usize::MAX), |g| (g.item.worth, g.item.site, i))
    };
    let mut order = which.to_vec();
    order.sort_by(|&a, &b| {
        let (wa, sa, ia) = key(a);
        let (wb, sb, ib) = key(b);
        wb.total_cmp(&wa).then(sa.cmp(&sb)).then(ia.cmp(&ib))
    });
    order
}

/// What one round needs to know of a building.
struct Ready {
    /// Its place in `items`.
    at: usize,
    /// Its item, its rectangle turned as it stands now.
    item: Item,
    /// Its turn.
    yaw: f64,
}

/// The buildings of `pending` as they stand now, those that have a shape.
fn ready<'a>(
    items: &[GroupItem<'a>],
    built: &[Option<Built<'a>>],
    yaw: &[f64],
    pending: &[usize],
) -> Vec<Ready> {
    let mut out = Vec::with_capacity(pending.len());
    for &at in pending {
        let Some(g) = items.get(at) else {
            continue;
        };
        let Some(shape) = built
            .get(at)
            .and_then(Option::as_ref)
            .and_then(Built::shape)
        else {
            continue;
        };
        let turn = yaw.get(at).copied().unwrap_or(g.yaw);
        out.push(Ready {
            at,
            item: Item {
                wish: footprint(&shape, g.item.wish.centre, turn),
                ..g.item
            },
            yaw: turn,
        });
    }
    out
}

/// A building where it stands, as taking its seat needs it.
pub(super) struct Where {
    /// The middle of its rectangle.
    pub centre: Point,
    /// Its turn, in radians clockwise from north.
    pub yaw: f64,
    /// The most the ground may be moved for it.
    pub max_move_m: f64,
    /// Whether it is a row house, which keeps nothing from another one.
    pub row_house: bool,
    /// The line it may not pass, if any (design 6.7, rule 4).
    pub behind: Option<Behind>,
}

/// Whether `shape` at `p` turned by `yaw` keeps the half-plane `behind`: no corner of it nearer to the road than the
/// front wall the line runs through. `None` is kept by every place.
pub(super) fn keeps_behind(behind: Option<Behind>, shape: &Shape, p: Point, yaw: f64) -> bool {
    let Some(behind) = behind else {
        return true;
    };
    let rect = footprint(shape, p, yaw);
    rect.corners()
        .iter()
        .all(|c| dot((c.0 - behind.at.0, c.1 - behind.at.1), behind.away) >= behind.room_m - 1e-9)
}

/// Whether the item `g` may stand at `p` turned by `yaw` as far as its half-plane says, in the shape `b` it is built as.
pub(super) fn keeps_of(g: &GroupItem<'_>, b: &Built<'_>, p: Point, yaw: f64) -> bool {
    match g.behind {
        None => true,
        Some(behind) => b
            .shape()
            .is_some_and(|shape| keeps_behind(Some(behind), &shape, p, yaw)),
    }
}

/// The answers about a place that hold while nothing is taken: whether the ground takes the building there, and in
/// [`find_place`] whether the place keeps the half-plane of an outbuilding. A place refused is refused again, so it is
/// asked once. Within a round of a group nothing is taken before the seats, and between the two ways over the roads of
/// one building ([`find_place`] with [`Cross::NoRoad`] and with [`Cross::SmallRoads`]) nothing at all. The places of one
/// building are asked side by side, so the answers are shared with the other threads.
#[derive(Default)]
struct Asked {
    /// The answers, by the building (or the version of it) and the place.
    answers: Mutex<BTreeMap<(usize, u64, u64), bool>>,
}

impl Asked {
    /// The answer for `which` at `p`, worked out by `ask` the first time. Two threads that ask at once work out the
    /// same answer twice, which is worth less than a lock held over the work.
    fn answer(&self, which: usize, p: Point, ask: impl FnOnce() -> bool) -> bool {
        let key = (which, p.0.to_bits(), p.1.to_bits());
        let known = self
            .answers
            .lock()
            .ok()
            .and_then(|answers| answers.get(&key).copied());
        if let Some(answer) = known {
            return answer;
        }
        let answer = ask();
        if let Ok(mut answers) = self.answers.lock() {
            answers.insert(key, answer);
        }
        answer
    }
}

/// Takes what stands where, with `kept` the ground before its entrances: its seat on the ground and the room it keeps in
/// the space. `None` where the ground there does not take it or where the place does not keep the half-plane of `at`.
pub(super) fn take_seat(
    built: &Built<'_>,
    kept: &[Rect],
    at: &Where,
    space: &mut Space,
    ground: &mut Ground<'_>,
) -> Option<Seat> {
    let shape = built.shape()?;
    if !keeps_behind(at.behind, &shape, at.centre, at.yaw) {
        return None;
    }
    let seat = ground
        .seat(&built.placed(at.centre, at.yaw), at.max_move_m)
        .ok()?;
    take_room(&shape, at, &seat, kept, space, ground);
    Some(seat)
}

/// Takes the room of a building whose seat is found: its rectangle and the ground before its entrances in the space, its
/// seat in the ground.
pub(super) fn take_room(
    shape: &Shape,
    at: &Where,
    seat: &Seat,
    kept: &[Rect],
    space: &mut Space,
    ground: &mut Ground<'_>,
) {
    space.take(footprint(shape, at.centre, at.yaw), kept, at.row_house);
    ground.take(seat);
}

/// The ground before the entrances of one building of a group: ten metres deep before the main entrance of a landmark
/// (design 6.8), two before every entrance of anything else.
fn kept_ground(g: &GroupItem<'_>, b: &Built<'_>, p: Point, turn: f64) -> Option<Vec<Rect>> {
    let shape = b.shape()?;
    Some(if g.landmark {
        landmark_fronts(&shape, p, turn, g.road, g.yard)
    } else {
        fronts(&shape, p, turn)
    })
}

/// The ground that `b` takes at `p` turned by `turn`: what the space books for it and what the ground moves, if the
/// ground there takes it. None where it does not.
fn seat_of_item<'a>(
    g: &GroupItem<'a>,
    b: &Built<'a>,
    p: Point,
    turn: f64,
    space: &mut Space,
    ground: &mut Ground<'_>,
) -> Option<Seat> {
    let kept = kept_ground(g, b, p, turn)?;
    take_seat(
        b,
        &kept,
        &Where {
            centre: p,
            yaw: turn,
            max_move_m: g.max_move_m,
            row_house: g.item.row_house,
            behind: g.behind,
        },
        space,
        ground,
    )
}

/// One round: spread the buildings of `pending` on the ground as it is and take what stands. What becomes of each is
/// written to `out`; the ones that found no place are returned, the more important first, and how many were seated.
fn round<'a>(
    items: &[GroupItem<'a>],
    built: &[Option<Built<'a>>],
    yaw: &[f64],
    pending: &[usize],
    space: &mut Space,
    ground: &mut Ground<'_>,
    out: &mut [Option<Build<'a>>],
) -> (Vec<usize>, usize) {
    let known = ready(items, built, yaw, pending);
    // `settle`, `again` and `pull_back` ask `spread` about the same places: within a round the answer for one place
    // of one building cannot change, as nothing is taken before the seats below
    let asked = Asked::default();
    let now: &Ground<'_> = ground;
    let standing = |k: usize, p: Point| {
        let Some(one) = known.get(k) else {
            return false;
        };
        let (Some(g), Some(b)) = (
            items.get(one.at),
            built.get(one.at).and_then(Option::as_ref),
        ) else {
            return false;
        };
        asked.answer(one.at, p, || {
            now.seat(&b.placed(p, one.yaw), g.max_move_m).is_ok() && keeps_of(g, b, p, one.yaw)
        })
    };
    let wishes: Vec<Item> = known.iter().map(|one| one.item).collect();
    let fates = spread(&wishes, space, &standing);
    let mut refused = Vec::new();
    let mut seated = 0;
    for at in worth_order(items, pending) {
        let found = known
            .iter()
            .position(|one| one.at == at)
            .and_then(|k| known.get(k).zip(fates.get(k).copied()));
        let (Some((one, fate)), Some(g), Some(b)) =
            (found, items.get(at), built.get(at).and_then(Option::as_ref))
        else {
            refused.push(at);
            if let Some(slot) = out.get_mut(at) {
                *slot = Some(Build::Dropped(NoPlace::Ground));
            }
            continue;
        };
        let turn = one.yaw;
        let where_to = match fate {
            Fate::At(p) => Some(p),
            Fate::Dropped(why) => {
                refused.push(at);
                if let Some(slot) = out.get_mut(at) {
                    *slot = Some(Build::Dropped(match why {
                        WhyDropped::NoRoom => NoPlace::Room,
                        WhyDropped::NoStanding => NoPlace::Ground,
                    }));
                }
                None
            }
        };
        let Some(p) = where_to else {
            continue;
        };
        let Some(seat) = seat_of_item(g, b, p, turn, space, ground) else {
            refused.push(at);
            if let Some(slot) = out.get_mut(at) {
                *slot = Some(Build::Dropped(NoPlace::Ground));
            }
            continue;
        };
        seated += 1;
        if let Some(slot) = out.get_mut(at) {
            *slot = Some(Build::Stands {
                standing: b.clone(),
                centre: p,
                yaw: turn,
                seat,
            });
        }
    }
    (refused, seated)
}

/// What `g` may be tried as, in the order its rounds try it: what it is now, then the models that may stand in for it
/// as [`stand_ins`] lists them, or, for a palace, a part less each time ([`Built::fewer_parts`]).
fn versions<'a>(g: &GroupItem<'a>, set: &ModelSet<'a>) -> Vec<Built<'a>> {
    let mut list = vec![g.built.clone()];
    match &g.built {
        Built::Model(first) => list.extend(
            stand_ins(first, &g.wall, g.landmark, g.look, set)
                .into_iter()
                .map(Built::Model),
        ),
        Built::Palace(_) => {
            let mut now = g.built.clone();
            while list.len() < STEPS {
                let Some(next) = now.fewer_parts(set) else {
                    break;
                };
                now = next;
                list.push(now.clone());
            }
        }
    }
    list
}

/// The first place of `g` among the versions its rounds try it as, with `own` the turn of the model chosen first: the
/// building that stands there, its turn and the middle of its rectangle. `cross` says which roads' centre lines the way
/// to that place may go over ([`Cross`]), and a building crosses none of them otherwise. `asked` keeps what the ground
/// said of a place, which does not depend on `cross`.
fn find_place<'a>(
    g: &GroupItem<'a>,
    own: f64,
    space: &Space,
    ground: &Ground<'_>,
    set: &ModelSet<'a>,
    cross: Cross,
    asked: &Asked,
) -> Option<(Built<'a>, f64, Point)> {
    let centre = g.item.wish.centre;
    for (n, candidate) in versions(g, set).into_iter().enumerate() {
        let Some(shape) = candidate.shape() else {
            continue;
        };
        // the model chosen first stands as the first round turns it, the others as the rounds that stand in turn them
        let turn = if n == 0 {
            own
        } else {
            best_yaw(&shape, centre, &g.wall, g.road, g.yard, space)
        };
        let item = Item {
            wish: footprint(&shape, centre, turn),
            ..g.item
        };
        let stands = |_: usize, p: Point| {
            asked.answer(n, p, || {
                keeps_behind(g.behind, &shape, p, turn)
                    && ground
                        .seat(&candidate.placed(p, turn), g.max_move_m)
                        .is_ok()
            })
        };
        if let Some(p) = nearest(item, space, &stands, cross) {
            return Some((candidate, turn, p));
        }
    }
    None
}

/// What `across_the_road` does with a building that has a place on its own side of the roads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnSide {
    /// Nothing for the model chosen first: the rounds place it there. A place that only a model standing in for it has
    /// is taken at once, as the rounds try those last, when the others have taken that ground.
    Rounds,
    /// It is taken at once, as nothing would place it any more.
    Take,
}

/// One building of `at` that finds no place on its own side takes the nearest one across a road that `cross` allows,
/// and stands there at once, as a round takes a seat. `own_side` says what a place on its own side is worth.
#[expect(
    clippy::too_many_arguments,
    reason = "the state of the group as it stands: what stands where, and what may still be placed"
)]
fn across_one<'a>(
    at: usize,
    items: &[GroupItem<'a>],
    built: &mut [Option<Built<'a>>],
    yaw: &mut [f64],
    space: &mut Space,
    ground: &mut Ground<'_>,
    out: &mut [Option<Build<'a>>],
    set: &ModelSet<'a>,
    cross: Cross,
    own_side: OwnSide,
) {
    let Some(g) = items.get(at) else {
        return;
    };
    let own = yaw.get(at).copied().unwrap_or(g.yaw);
    // nothing is taken between the two: what the space and the ground said of a place holds for both
    let asked = Asked::default();
    let found = match find_place(g, own, space, ground, set, Cross::NoRoad, &asked) {
        // a place on its own side: nobody crosses
        Some(found) if own_side == OwnSide::Take || found.0 != g.built => found,
        Some(_) => return,
        None => {
            let Some(across) = find_place(g, own, space, ground, set, cross, &asked) else {
                return;
            };
            across
        }
    };
    let (picked, turn, p) = found;
    let Some(taken) = seat_of_item(g, &picked, p, turn, space, ground) else {
        return;
    };
    if let (Some(was), Some(turn_slot), Some(build)) =
        (built.get_mut(at), yaw.get_mut(at), out.get_mut(at))
    {
        *was = Some(picked.clone());
        *turn_slot = turn;
        *build = Some(Build::Stands {
            standing: picked,
            centre: p,
            yaw: turn,
            seat: taken,
        });
    }
}

/// The landmarks of `which` that find no place on their own side with the model chosen first take the nearest one with a
/// model that may stand in for it, and if none has one, the nearest across any road. They stand there at once, as a
/// round takes a seat: the more important first (design 6.7, rule 3).
///
/// A landmark comes this way before the other buildings of its group, so that it takes that ground first. Where the
/// model chosen first has a place of its own, nothing happens and the rounds place it as before.
#[expect(
    clippy::too_many_arguments,
    reason = "the state of the group as it stands: what stands where, and what may still be placed"
)]
fn across_the_road<'a>(
    items: &[GroupItem<'a>],
    built: &mut [Option<Built<'a>>],
    yaw: &mut [f64],
    space: &mut Space,
    ground: &mut Ground<'_>,
    out: &mut [Option<Build<'a>>],
    set: &ModelSet<'a>,
    which: &[usize],
) {
    for at in worth_order(items, which) {
        across_one(
            at,
            items,
            built,
            yaw,
            space,
            ground,
            out,
            set,
            Cross::AnyRoad,
            OwnSide::Rounds,
        );
    }
}

/// The buildings that find no place in their group take the nearest one across a small road, after every group of the
/// map is placed: one `Build` for each item, in their order (design 6.7, rule 3, the very last resort).
///
/// It runs over all groups at once, so that a building of an early group does not take the ground a building of a later
/// group needs for its own place: nobody that stands without it moves or changes. The more important first, each with
/// the space and the ground as the ones before it left them, tried with its first model and then with its stand-ins.
/// A building that finds no place here does not stand; the caller keeps the reason its group gave it.
///
/// # Errors
///
/// [`Stopped`] once `stop` was asked, before each building.
pub fn last_resort<'a>(
    items: &[GroupItem<'a>],
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
    stop: &Stop,
) -> Result<Vec<Build<'a>>, Stopped> {
    let mut built: Vec<Option<Built<'a>>> = items.iter().map(|g| Some(g.built.clone())).collect();
    let mut yaw: Vec<f64> = items.iter().map(|g| g.yaw).collect();
    let mut out: Vec<Option<Build<'a>>> = (0..items.len()).map(|_| None).collect();
    let all: Vec<usize> = (0..items.len()).collect();
    for at in worth_order(items, &all) {
        stop.check()?;
        across_one(
            at,
            items,
            &mut built,
            &mut yaw,
            space,
            ground,
            &mut out,
            set,
            Cross::SmallRoads,
            OwnSide::Take,
        );
    }
    Ok(out
        .into_iter()
        .map(|one| one.unwrap_or(Build::Dropped(NoPlace::Room)))
        .collect())
}

/// Places the buildings of one group on the ground as it is and in the space as it is, and holds both to what stands
/// (design 6.7, rule 3).
///
/// `space` and `ground` must already have everything before this group in them; what stands is taken in them. A
/// landmark that has a place of its own only as a model that may stand in for it takes that one first, and one that has
/// none at all the nearest across a road, before the others take that ground (a building the user wants back is a
/// landmark too). The
/// buildings are then placed the more important first, each on the ground as the ones before it left it. The first
/// round looks at the free places with the ground before the group, so that the buildings do not refuse each other for
/// ground they will take; the ones that then find no place are spread again among what is taken, with the ground as it
/// is, up to 4 rounds and no further than a round that seats nothing, which would only be repeated. The ones left are
/// tried with the models that may stand in for them ([`stand_ins`]: those whose sides are within 1.25 times and,
/// unless it is a landmark, at least 0.5 times the side of the real building [`GroupItem::wall`] and whose outline is
/// smaller than that of the model chosen first, the largest first — design 6.5, Ruling 63 and 64), turned again with
/// [`best_yaw`] at its wish, one round each, until the list is through; a building whose list is through is only tried
/// again when the round before has taken ground. A palace takes a part less, then the small one instead
/// ([`smaller_palace`]). The model the caller chose first is not checked. What is still without a place is no business
/// of this function: [`last_resort`] takes those of all groups of the map at once, after every group is placed, so that
/// a building of an early group does not take the ground a building of a later group needs for its own place.
///
/// An item without a shape, or one whose model is no numbers, is dropped, as in [`spread`].
#[must_use]
pub fn place_group<'a>(
    items: &[GroupItem<'a>],
    space: &mut Space,
    ground: &mut Ground<'_>,
    set: &ModelSet<'a>,
) -> Vec<Build<'a>> {
    let all: Vec<usize> = (0..items.len()).collect();
    let mut built: Vec<Option<Built<'a>>> = items.iter().map(|g| Some(g.built.clone())).collect();
    let mut yaw: Vec<f64> = items.iter().map(|g| g.yaw).collect();
    // what may stand in for each building, and how far down the list the rounds have come
    let lists: Vec<Option<Vec<&'a BuildingModel>>> = items
        .iter()
        .map(|g| match &g.built {
            Built::Model(first) => Some(stand_ins(first, &g.wall, g.landmark, g.look, set)),
            Built::Palace(_) => None,
        })
        .collect();
    let mut next_at: Vec<usize> = vec![0; items.len()];
    let mut out: Vec<Option<Build<'a>>> = (0..items.len()).map(|_| None).collect();
    // a landmark that has no place as it is takes a smaller one or one across any road first, as the others would take
    // that ground
    let landmarks: Vec<usize> = (0..items.len())
        .filter(|&at| items.get(at).is_some_and(|g| g.landmark))
        .collect();
    across_the_road(
        items, &mut built, &mut yaw, space, ground, &mut out, set, &landmarks,
    );
    let mut pending = worth_order(items, &all);
    // what stands already is not asked again
    pending.retain(|&at| !matches!(out.get(at), Some(Some(Build::Stands { .. }))));
    let mut rounds = 0;
    while !pending.is_empty() && rounds < ROUNDS {
        rounds += 1;
        let (left, seated) = round(items, &built, &yaw, &pending, space, ground, &mut out);
        pending = left;
        if seated == 0 {
            // nothing was taken: the next round would look at the same ground and the same space
            break;
        }
    }
    let mut steps = 0;
    while !pending.is_empty() && steps < STEPS {
        steps += 1;
        let mut stepped = Vec::new();
        for at in worth_order(items, &pending) {
            // the next of the list, the whole list long; a palace loses a part instead
            let next = match lists.get(at) {
                Some(Some(list)) if !list.is_empty() => {
                    let at_list = next_at.get(at).copied().unwrap_or(0);
                    let next = list.get(at_list).copied();
                    if next.is_some()
                        && let Some(slot) = next_at.get_mut(at)
                    {
                        *slot = at_list.saturating_add(1);
                    }
                    next.map(Built::Model)
                }
                Some(Some(_)) => None,
                _ => built
                    .get(at)
                    .and_then(Option::as_ref)
                    .and_then(|b| b.fewer_parts(set)),
            };
            let (Some(next), Some(g)) = (next, items.get(at)) else {
                continue;
            };
            let Some(shape) = next.shape() else {
                continue;
            };
            let centre = g.item.wish.centre;
            let turn = best_yaw(&shape, centre, &g.wall, g.road, g.yard, space);
            if let (Some(slot), Some(turn_slot)) = (built.get_mut(at), yaw.get_mut(at)) {
                *slot = Some(next);
                *turn_slot = turn;
            }
            stepped.push(at);
        }
        if stepped.is_empty() {
            break;
        }
        let (left, seated) = round(items, &built, &yaw, &pending, space, ground, &mut out);
        // a building that has no lower model left is only tried again when the round has taken ground for another
        pending = if seated == 0 {
            left.into_iter().filter(|at| stepped.contains(at)).collect()
        } else {
            left
        };
    }
    out.into_iter()
        .map(|one| one.unwrap_or(Build::Dropped(NoPlace::Room)))
        .collect()
}
