// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the rocks lie (design 5.8). The map is divided into tiles of 32 m. A tile's number of rocks follows the
//! mean [`super::amount`] of 4 x 4 of its points. Every rock has a random stream of its own, of the seed, its
//! kind, its tile and its number, so that a change in one place moves no rock elsewhere.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use rand_core::Rng;
use rayon::prelude::*;

use super::amount::{Land, RockGround, snowy};
use super::{BIG_ROCK_MODELS, Look, ROCK_PRESET, Rock, RockInput, RockModel, STONE_MODELS};
use crate::climate::Climate;
use crate::fill::poisson::unit;
use crate::fill::rng::{hash_of, rng_for};
use crate::forestry::space::{AERIALWAY_REACH_M, MOVED_M, Space};
use crate::objects::{ObjectId, Tilt, leaned_axes};
use crate::power::LineClass;
use crate::power::clearance::arm_reach_m;
use crate::project::RockColour;
use crate::seat::seat_lying;
use crate::surround::KeepKind;
use crate::vegetation::bands::unit_of;

/// The side of a tile in map metres.
const TILE_M: f64 = 32.0;
/// The samples of a tile along a side.
const SAMPLES: u32 = 4;
/// How often a rock is tried before it is dropped.
const TRIES: u32 = 8;
/// The smallest size of a rock; each model has its greatest.
const LEAST_SCALE: f64 = 0.7;
/// The most a rock leans with the ground.
pub(super) const LEAN_DEG: f64 = 25.0;
/// The share of its height that a rock may lie lower, at random.
const DEEPER: f64 = 0.1;
/// The most slope under a stone and a big rock, degrees.
const STONE_SLOPE_DEG: f32 = 45.0;
const BIG_SLOPE_DEG: f32 = 35.0;
/// What a stone and a big rock keep from the edge of a road or rail bed.
const STONE_WAY_M: f64 = 1.0;
const BIG_WAY_M: f64 = 4.0;
/// What they keep from everything else: they may not touch it.
const TOUCH_M: f64 = 0.01;
/// What a stone keeps from a trunk beside its own half width, and from the foot of a bush beside its outline.
const FOOT_M: f64 = 0.3;
/// The side of a cell of the grid of feet.
const FOOT_CELL_M: f64 = 8.0;
/// The most a bottom edge of a rock may stand above the ground.
const HANG_M: f64 = 0.05;
/// The most the ground in the middle of a rock may rise above its ground plane, as a share of what the rock shows
/// on flat ground.
const RISE_SHARE: f64 = 0.5;
/// The most the ground at the rim of a rock may lie below its ground plane, as a share of the depth of the model
/// below the author's zero: further down the mesh narrows, and its underside would show.
const DROP_SHARE: f64 = 0.5;
/// What it may always lie below, so that small rocks still lie on steep slopes.
const DROP_M: f64 = 0.6;
/// The rim towards the corners of the box, as a share of the way: the mesh does not fill the corners.
const RIM_CORNER: f64 = 0.7;
/// The parts an edge is looked at in.
const EDGE_STEPS: u32 = 16;

type Point = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Stone,
    Big,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Stone => "stone",
            Kind::Big => "big",
        }
    }

    fn of(self, (stones, big): (f64, f64)) -> f64 {
        match self {
            Kind::Stone => stones,
            Kind::Big => big,
        }
    }

    /// The steepest ground a rock of this kind stands on, degrees.
    fn steepest_deg(self) -> f32 {
        match self {
            Kind::Stone => STONE_SLOPE_DEG,
            Kind::Big => BIG_SLOPE_DEG,
        }
    }

    /// What a rock keeps from a shape; `None` for one it does not mind.
    fn margin(self, shape: KeepKind) -> Option<f64> {
        let big = self == Kind::Big;
        match shape {
            KeepKind::Road | KeepKind::RailBed | KeepKind::Deck => {
                Some(if big { BIG_WAY_M } else { STONE_WAY_M })
            }
            KeepKind::Path
            | KeepKind::WaterBank
            | KeepKind::Lot
            | KeepKind::Building
            | KeepKind::PlacedModel
            | KeepKind::Piste
            | KeepKind::Aeroway
            | KeepKind::PowerPole
            | KeepKind::ForestObject
            | KeepKind::Rock
            // the ground in front of a door is a wall as any other: a rock of either kind touches it, no more
            | KeepKind::Entrance => Some(TOUCH_M),
            // no rock is put near a cross of the crosses stage; the stones at its foot are that stage's own
            KeepKind::Cross => Some(crate::crosses::KEEP_OFF_M),
            // the lines are drawn without their width
            KeepKind::MinorPowerLine => big.then(|| arm_reach_m(LineClass::Minor)),
            KeepKind::PowerLine => big.then(|| arm_reach_m(LineClass::High)),
            KeepKind::Aerialway => big.then_some(AERIALWAY_REACH_M),
            // the view of a stand and the way to a shack's ladder
            KeepKind::StandView => big.then_some(TOUCH_M),
            // a cutline's width is in `trees_m`
            KeepKind::Cutline => None,
        }
    }
}

/// The feet of plants, in cells.
struct Feet(BTreeMap<(i64, i64), Vec<Point>>);

fn foot_cell(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped; a map is far smaller"
    )]
    let i = (v / FOOT_CELL_M).floor().clamp(-1.0e9, 1.0e9) as i64;
    i
}

impl Feet {
    fn new(feet: &[Point]) -> Feet {
        let mut cells: BTreeMap<(i64, i64), Vec<Point>> = BTreeMap::new();
        for &p in feet {
            cells
                .entry((foot_cell(p.0), foot_cell(p.1)))
                .or_default()
                .push(p);
        }
        Feet(cells)
    }

    /// Whether `found` holds for a foot between `low` and `high`, or just beside.
    fn any(&self, low: Point, high: Point, found: impl Fn(Point) -> bool) -> bool {
        (foot_cell(low.0)..=foot_cell(high.0)).any(|i| {
            (foot_cell(low.1)..=foot_cell(high.1)).any(|j| {
                self.0
                    .get(&(i, j))
                    .is_some_and(|cell| cell.iter().any(|&p| found(p)))
            })
        })
    }

    fn any_within(&self, at: Point, metres: f64) -> bool {
        self.any(
            (at.0 - metres, at.1 - metres),
            (at.0 + metres, at.1 + metres),
            |p| (p.0 - at.0).hypot(p.1 - at.1) < metres,
        )
    }

    /// Whether a foot lies in the rectangle `outline`, grown by `metres`.
    fn any_in(&self, outline: &[Point; 4], metres: f64) -> bool {
        let [start, along_end, _, side_end] = *outline;
        let reach = |pick: fn(Point) -> f64| {
            outline
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &c| {
                    // a corner of the grown rectangle lies further than `metres` along an axis
                    (
                        low.min(pick(c) - 2.0 * metres),
                        high.max(pick(c) + 2.0 * metres),
                    )
                })
        };
        let (east, north) = (reach(|p| p.0), reach(|p| p.1));
        self.any((east.0, north.0), (east.1, north.1), |p| {
            [along_end, side_end].into_iter().all(|to| {
                let side = (to.0 - start.0, to.1 - start.1);
                let length = side.0.hypot(side.1);
                let along = ((p.0 - start.0) * side.0 + (p.1 - start.1) * side.1) / length;
                (-metres..=length + metres).contains(&along)
            })
        })
    }
}

/// What the stones keep off: the trunks and the feet of the bushes.
struct Plants {
    trunks: Feet,
    bushes: Feet,
}

/// Whether the ground under a seated rock is even enough for it: no bottom edge stands clear of it, at the rim it
/// does not fall far below the ground plane of the author, and in the middle it does not rise far above it. The
/// corners alone do not tell at a step.
fn lies_well(
    model: &RockModel,
    at: Point,
    yaw: f64,
    scale: f64,
    seat: &crate::seat::Seat,
    hm: &crate::heightmap::Heightmap,
) -> bool {
    let axes = leaned_axes(yaw, scale, seat.tilt);
    let (low, high) = (model.shape.min, model.shape.max);
    let ([x0, bottom, z0], [x1, top, z1]) = (low, high);
    // how far the model point stands above the ground
    let above = |x: f64, y: f64, z: f64| {
        let part = |i: usize| -> f64 {
            axes.iter()
                .zip([x, y, z])
                .map(|(axis, value)| axis.get(i).copied().unwrap_or(0.0) * value)
                .sum()
        };
        seat.zero_m + part(1) - hm.sample_game(at.0 + part(0), at.1 + part(2))
    };
    let across = |t: f64| x0 + t * (x1 - x0);
    let ahead = |t: f64| z0 + t * (z1 - z0);
    let edges_down = (0..=EDGE_STEPS).all(|k| {
        let t = f64::from(k) / f64::from(EDGE_STEPS);
        [(t, 0.0), (t, 1.0), (0.0, t), (1.0, t)]
            .iter()
            .all(|&(x, z)| above(across(x), bottom, ahead(z)) <= HANG_M)
    });
    let sink_m = model.zero_sink_m * scale;
    let most_m = sink_m + RISE_SHARE * (top * scale - sink_m);
    let most_drop_m = DROP_M.max(-bottom * scale * DROP_SHARE);
    let rim = |v: f64| 0.5 + (v - 0.5) * RIM_CORNER;
    let rim_down = [(0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0)]
        .into_iter()
        .chain([(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, z)| (rim(x), rim(z))))
        .all(|(x, z)| above(across(x), 0.0, ahead(z)) <= most_drop_m);
    edges_down
        && rim_down
        && [
            (0.5, 0.5),
            (0.25, 0.25),
            (0.75, 0.25),
            (0.75, 0.75),
            (0.25, 0.75),
        ]
        .iter()
        .all(|&(x, z)| -above(across(x), 0.0, ahead(z)) <= most_m)
}

/// A tile with the number of rocks it gets.
struct Tile {
    at: (i32, i32),
    low: Point,
    size: Point,
    count: u32,
}

/// The tiles of the map with their numbers of rocks of `kind`.
fn tiles(land: Land<'_>, seed: u64, density: f64, map_m: f64, kind: Kind) -> Vec<Tile> {
    let steepest = kind.steepest_deg();
    let mut n = 0_i32;
    while f64::from(n) * TILE_M < map_m {
        n += 1;
    }
    (0..n)
        .into_par_iter()
        .flat_map_iter(|y| {
            (0..n).filter_map(move |x| {
                let low = (f64::from(x) * TILE_M, f64::from(y) * TILE_M);
                let size = (TILE_M.min(map_m - low.0), TILE_M.min(map_m - low.1));
                let part = |i: u32| (f64::from(i) + 0.5) / f64::from(SAMPLES);
                let sum: f64 = (0..SAMPLES)
                    .flat_map(|i| (0..SAMPLES).map(move |j| (i, j)))
                    .map(|(i, j)| {
                        let at = (low.0 + part(i) * size.0, low.1 + part(j) * size.1);
                        // no rock stands on the rest of the tile, so it gets none for it
                        if land.heightmap().sample(at.0, at.1).slope_deg() > steepest {
                            0.0
                        } else {
                            kind.of(land.amount(at))
                        }
                    })
                    .sum();
                let mean = sum / f64::from(SAMPLES * SAMPLES);
                let expected = mean * density * size.0 * size.1 / 10_000.0;
                let fraction = unit_of(hash_of(seed, &["rock", kind.name(), "count"], (x, y), 0));
                let count = (expected.floor() + f64::from(u8::from(fraction < expected.fract())))
                    .clamp(0.0, 10_000.0);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a whole number from 0 to 10000"
                )]
                let count = count as u32;
                (count > 0).then_some(Tile {
                    at: (x, y),
                    low,
                    size,
                    count,
                })
            })
        })
        .collect()
}

/// The models that may lie at `at`.
fn models(
    input: &RockInput<'_>,
    kind: Kind,
    ground: RockGround,
    at: Point,
) -> Vec<&'static RockModel> {
    let project = input.ground.project;
    let snow = snowy(project, input.ground.surfaces, at);
    let bright = project.rocks.colour == RockColour::Bright;
    match kind {
        Kind::Stone => {
            let forest = matches!(ground, RockGround::ForestLow | RockGround::ForestHigh);
            let look = if snow {
                Look::Snow
            } else if forest && project.climate != Climate::Dry {
                Look::Mossy
            } else {
                Look::Bare
            };
            // the bare stones 1 to 5 are dark: a bright map has the grey ones only
            let bright_only = bright && look == Look::Bare;
            STONE_MODELS
                .iter()
                .filter(|m| m.look == look && (!bright_only || m.bright))
                .collect()
        }
        Kind::Big => {
            let look = if snow {
                Look::Snow
            } else if bright {
                Look::Bright
            } else {
                Look::Grey
            };
            BIG_ROCK_MODELS
                .iter()
                // of the two sets under snow, the one of the map's colour
                .filter(|m| m.look == look && (look != Look::Snow || m.bright == bright))
                .collect()
        }
    }
}

/// The middle of the ground plan of a rock and half its wider side.
fn footprint(model: &RockModel, outline: &[Point; 4], scale: f64) -> (Point, f64) {
    let middle = (
        outline.iter().map(|p| p.0).sum::<f64>() / 4.0,
        outline.iter().map(|p| p.1).sum::<f64>() / 4.0,
    );
    let ([x0, _, z0], [x1, _, z1]) = (model.shape.min, model.shape.max);
    (middle, (x1 - x0).max(z1 - z0) / 2.0 * scale)
}

/// The rectangle along the yaw of the rock that holds all 8 corners of its box, leaned by `tilt`.
pub(super) fn leaned_outline(
    model: &RockModel,
    at: Point,
    yaw: f64,
    scale: f64,
    tilt: Tilt,
) -> [Point; 4] {
    let axes = leaned_axes(yaw, scale, tilt);
    let (sin, cos) = yaw.sin_cos();
    let (low, high) = (model.shape.min, model.shape.max);
    // the reach across and along the rock
    let mut across = (f64::INFINITY, f64::NEG_INFINITY);
    let mut ahead = across;
    for k in 0..8_u8 {
        let p: [f64; 3] = std::array::from_fn(|i| {
            let side = if k & (1 << i) == 0 { low } else { high };
            side.get(i).copied().unwrap_or(0.0)
        });
        let along = |i: usize| -> f64 {
            axes.iter()
                .zip(p)
                .map(|(axis, value)| axis.get(i).copied().unwrap_or(0.0) * value)
                .sum()
        };
        let (east, north) = (along(0), along(2));
        // model x points to (cos, -sin), model z to (sin, cos)
        let (x, z) = (east * cos - north * sin, east * sin + north * cos);
        across = (across.0.min(x), across.1.max(x));
        ahead = (ahead.0.min(z), ahead.1.max(z));
    }
    let ((x0, x1), (z0, z1)) = (across, ahead);
    [(x0, z0), (x1, z0), (x1, z1), (x0, z1)]
        .map(|(x, z)| (at.0 + x * cos + z * sin, at.1 + z * cos - x * sin))
}

/// Points about every metre along the edges of `outline`, its corners among them.
fn edge_points(outline: &[Point; 4]) -> impl Iterator<Item = Point> + '_ {
    outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .flat_map(|(&from, &to)| {
            let length = (to.0 - from.0).hypot(to.1 - from.1);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped; an outline is some metres long"
            )]
            let steps = length.ceil().clamp(1.0, 1000.0) as u32;
            (0..steps).map(move |k| {
                let t = f64::from(k) / f64::from(steps);
                (from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1))
            })
        })
}

/// One try for a rock of `tile`, when the place it draws is free.
fn attempt(
    input: &RockInput<'_>,
    land: Land<'_>,
    space: &Space<'_>,
    plants: &Plants,
    kind: Kind,
    tile: &Tile,
    rng: &mut crate::fill::rng::FillRng,
) -> Option<(&'static RockModel, Point, f64, f64, crate::seat::Seat)> {
    let at = (
        tile.low.0 + unit(rng) * tile.size.0,
        tile.low.1 + unit(rng) * tile.size.1,
    );
    let pick = rng.next_u64();
    let yaw = unit(rng) * TAU;
    let size = unit(rng);
    let deeper = unit(rng) * DEEPER;

    let (ground, rise) = land.classify(at)?;
    if kind.of(land.amount_on(at, ground, rise)) <= 0.0 {
        return None;
    }
    let hm = input.ground.heightmap;
    let slope = hm.sample(at.0, at.1).slope_deg();
    if slope > kind.steepest_deg() {
        return None;
    }
    let mut choice = models(input, kind, ground, at);
    choice.retain(|m| slope <= m.steepest_deg);
    let len = u64::try_from(choice.len()).ok().filter(|&n| n > 0)?;
    let model = *choice.get(usize::try_from(pick % len).ok()?)?;
    let scale = LEAST_SCALE + size * (model.greatest_scale - LEAST_SCALE);
    let [_, bottom, _] = model.shape.min;
    let [_, top, _] = model.shape.max;
    let sink_m = model.zero_sink_m * scale;
    let mut seat = seat_lying(
        &model.shape,
        at,
        yaw,
        scale,
        LEAN_DEG.to_radians(),
        sink_m,
        hm,
    );
    // on top of what the corners need, so that it shows on a slope too
    let extra_m = deeper * (top - bottom) * scale;
    seat.zero_m -= extra_m;
    seat.buried_m += extra_m;
    // the ground the rock covers, leaned as it lies
    let outline = leaned_outline(model, at, yaw, scale, seat.tilt);
    if !lies_well(model, at, yaw, scale, &seat, hm) {
        return None;
    }
    if !outline.iter().all(|&c| space.on_map(c)) || space.blocked_by(&outline, |k| kind.margin(k)) {
        return None;
    }
    let (middle, half) = footprint(model, &model.shape.outline(at, yaw, scale), scale);
    match kind {
        Kind::Stone => {
            if plants.trunks.any_within(middle, half + FOOT_M)
                || plants.bushes.any_in(&outline, FOOT_M)
            {
                return None;
            }
        }
        Kind::Big => {
            let moved = |p: Point| input.ground.earth.moved_m(p) > MOVED_M;
            if moved(at) || moved(middle) || edge_points(&outline).any(moved) {
                return None;
            }
        }
    }
    Some((model, at, yaw, scale, seat))
}

fn place(input: &RockInput<'_>, kind: Kind, trunks: &[Point], bushes: &[Point]) -> Vec<Rock> {
    let project = input.ground.project;
    let density = project.rocks.density;
    if !(density.is_finite() && density > 0.0) {
        return Vec::new();
    }
    let seed = project.vegetation.seed;
    let land = Land::of(input);
    let space = Space::new(input.ground);
    let plants = Plants {
        trunks: Feet::new(trunks),
        bushes: Feet::new(bushes),
    };
    let mut rocks = Vec::new();
    for tile in tiles(land, seed, density, project.map_size_m(), kind) {
        let feature = format!("{}:{}:{}", kind.name(), tile.at.0, tile.at.1);
        for slot in 0..tile.count {
            let number = slot.to_string();
            let mut rng = rng_for(seed, &["rock", kind.name(), &number], tile.at);
            let found = (0..TRIES)
                .find_map(|_| attempt(input, land, &space, &plants, kind, &tile, &mut rng));
            if let Some((model, at, yaw, scale, seat)) = found {
                rocks.push(Rock {
                    id: ObjectId {
                        preset: ROCK_PRESET.to_owned(),
                        feature: feature.clone(),
                        slot,
                    },
                    model,
                    at,
                    yaw,
                    scale,
                    seat,
                });
            }
        }
    }
    rocks
}

/// The big rocks of the map. They are placed before the trees and depend on none of them.
#[must_use]
pub fn big_rocks(input: &RockInput<'_>) -> Vec<Rock> {
    place(input, Kind::Big, &[], &[])
}

/// The stones of the map, between the `trunks` of its trees and clear of the feet of its `bushes`.
#[must_use]
pub fn stones(input: &RockInput<'_>, trunks: &[(f64, f64)], bushes: &[(f64, f64)]) -> Vec<Rock> {
    place(input, Kind::Stone, trunks, bushes)
}
