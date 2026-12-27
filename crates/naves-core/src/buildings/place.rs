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

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::face::{best_yaw, footprint, fronts, palace_places, palace_shape, zero_at};
use super::ground::{Ground, Placed, Seat};
use super::models::{ModelSet, shorter, smaller, smaller_palace};
use super::space::Space;
use super::spread::{Fate, Item, WhyDropped, spread};
use super::{BuildingModel, Part, Shape};
use crate::flat::{Point, Rect};

/// How often the buildings without a place are spread again among what is taken.
const ROUNDS: usize = 4;
/// The most models a building is stepped down by before it is left out.
const STEPS: usize = 16;
/// The most and the least a stepped model may be of the real building's sides (Ruling 63).
const MOST_OF_REAL: f64 = 1.25;
const LEAST_OF_REAL: f64 = 0.5;
/// How much a side may be over or under those for rounding.
const SIDE_SLACK_M: f64 = 1e-9;
/// The most models a building is stepped over in one go, each outside the sides a stepped model may have.
const SIZES: usize = 8;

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

    /// The next lower model of the set, whether or not it may stand for the real building: by height first, then by
    /// area; of a palace a part less, then the small one.
    fn step(&self, set: &ModelSet<'a>) -> Option<Self> {
        match self {
            Self::Model(model) => shorter(model, set)
                .or_else(|| smaller(model, set))
                .map(Self::Model),
            Self::Palace(parts) => {
                let fewer = smaller_palace(parts, set);
                if fewer.is_empty() || &fewer == parts {
                    None
                } else {
                    Some(Self::Palace(fewer))
                }
            }
        }
    }

    /// The next lower model that may stand for the real building `wall` ([`may_stand_for`], Ruling 63): the lower
    /// ones outside the sides a stepped model may have are passed over. A palace has no limit on the size of what
    /// stands for it. None when no such model is left.
    fn next(&self, wall: Rect, landmark: bool, set: &ModelSet<'a>) -> Option<Self> {
        if let Self::Palace(_) = self {
            return self.step(set);
        }
        // a model passed over is not taken again, should the set lead back to it
        let mut seen = vec![self.path()];
        let mut current = self.clone();
        for _ in 0..SIZES {
            let next = current.step(set)?;
            let path = next.path();
            if seen.contains(&path) {
                return None;
            }
            seen.push(path);
            if may_stand_for(&next, wall, landmark) {
                return Some(next);
            }
            current = next;
        }
        None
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

/// The longer and the shorter half side of a rectangle.
fn sides(rect: &Rect) -> (f64, f64) {
    let (a, b) = rect.half;
    (a.max(b), a.min(b))
}

/// Whether what stands may be used for a real building of `wall` (Ruling 63): each side at most [`MOST_OF_REAL`] times
/// the real one and, unless it is a landmark, at least [`LEAST_OF_REAL`] times it, long with long and short with
/// short. A real building without a size leaves the model free; so does a model without a shape, it cannot stand.
fn may_stand_for(built: &Built<'_>, wall: Rect, landmark: bool) -> bool {
    let Some(shape) = built.shape() else {
        return false;
    };
    let (real_long, real_short) = sides(&wall);
    if !(real_long > 0.0 && real_short > 0.0) {
        return true;
    }
    let (long, short) = sides(&shape.rect);
    let within = |side: f64, real: f64| {
        side <= MOST_OF_REAL * real + SIDE_SLACK_M
            && (landmark || side >= LEAST_OF_REAL * real - SIDE_SLACK_M)
    };
    within(long, real_long) && within(short, real_short)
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
    /// The turn of its model at the wish (design 6.7: settled there, before spreading).
    pub yaw: f64,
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
    /// Its outline and size as it stands now.
    shape: Shape,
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
            shape,
            yaw: turn,
        });
    }
    out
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
    let asked: RefCell<BTreeMap<(usize, u64, u64), bool>> = RefCell::new(BTreeMap::new());
    let now: &Ground<'_> = ground;
    let standing = |k: usize, p: Point| {
        let Some(one) = known.get(k) else {
            return false;
        };
        let key = (one.at, p.0.to_bits(), p.1.to_bits());
        if let Some(&answer) = asked.borrow().get(&key) {
            return answer;
        }
        let (Some(g), Some(b)) = (
            items.get(one.at),
            built.get(one.at).and_then(Option::as_ref),
        ) else {
            return false;
        };
        let answer = now.seat(&b.placed(p, one.yaw), g.max_move_m).is_ok();
        asked.borrow_mut().insert(key, answer);
        answer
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
        let (shape, turn) = (one.shape.clone(), one.yaw);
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
        let parts = b.placed(p, turn);
        if let Ok(seat) = ground.seat(&parts, g.max_move_m) {
            space.take(
                footprint(&shape, p, turn),
                &fronts(&shape, p, turn),
                g.item.row_house,
            );
            ground.take(&seat);
            seated += 1;
            if let Some(slot) = out.get_mut(at) {
                *slot = Some(Build::Stands {
                    standing: b.clone(),
                    centre: p,
                    yaw: turn,
                    seat,
                });
            }
        } else {
            refused.push(at);
            if let Some(slot) = out.get_mut(at) {
                *slot = Some(Build::Dropped(NoPlace::Ground));
            }
        }
    }
    (refused, seated)
}

/// Places the buildings of one group on the ground as it is and in the space as it is, and holds both to what stands
/// (design 6.7, rule 3).
///
/// `space` and `ground` must already have everything before this group in them; what stands is taken in them. The
/// buildings are placed the more important first, each on the ground as the ones before it left it. The first round
/// looks at the free places with the ground before the group, so that the buildings do not refuse each other for
/// ground they will take; the ones that then find no place are spread again among what is taken, with the ground as
/// it is, up to 4 rounds and no further than a round that seats nothing, which would only be repeated. The ones left
/// are tried with the next lower model ([`shorter`], then [`smaller`]; a palace [`smaller_palace`]), turned again with
/// [`best_yaw`] at its wish, one round each, until none is left or there is no lower model; a building that has no
/// lower model is only tried again when the round before has taken ground. A stepped model must have each side at
/// most 1.25 times and at least 0.5 times the side of the real building [`GroupItem::wall`], long with long and short
/// with short (a landmark: only the upper limit, a palace: none), and a model outside is passed over for the next
/// lower one (design 6.5, Ruling 63).
/// The model the caller chose first is not checked.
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
    let mut out: Vec<Option<Build<'a>>> = (0..items.len()).map(|_| None).collect();
    let mut pending = worth_order(items, &all);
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
            let next = items.get(at).and_then(|g| {
                built
                    .get(at)
                    .and_then(Option::as_ref)
                    .and_then(|b| b.next(g.wall, g.landmark, set))
            });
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
