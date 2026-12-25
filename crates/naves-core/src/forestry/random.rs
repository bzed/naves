// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The random forest objects (design 5.3); so far the hunting stands.
//!
//! The map is divided into tiles. Each tile draws 16 candidates of a kind from the vegetation seed, the
//! kind and the tile alone, drops those that break a rule and keeps the best one. The kept ones of the map are taken
//! in the order of a seeded hash, with the least distance of the kind, until the number is reached.

use std::f64::consts::{PI, TAU};

use rand_core::Rng;
use rayon::prelude::*;

use super::mapped::{ladder_to, model_of, step, view_bearing};
use super::models::{ForestModel, ObjectKind};
use super::space::Space;
use super::{FOREST_PRESET, ForestObject, ForestryInput};
use crate::fill::poisson::unit;
use crate::fill::rng::{hash_of, rng_for};
use crate::heightmap::Heightmap;
use crate::objects::ObjectId;
use crate::project::Project;
use crate::surface::SurfaceClass;
use crate::surround::{KeepKind, segment_distance};
use crate::vegetation::bands::{Band, is_belt, unit_of};
use crate::vegetation::fills::site_of;
use crate::vegetation::forest::OpenAreas;

/// The side of a tile in map metres.
pub const TILE_M: f64 = 128.0;
/// The candidates of a tile.
const CANDIDATES: u32 = 16;

/// The least distance between two hunting stands.
const STAND_APART_M: f64 = 300.0;
/// A point this near the forest edge is moved to the foot of a stand ...
const EDGE_REACH_M: f64 = 40.0;
/// ... this far inside.
const INSIDE_M: f64 = 3.0;
/// The deepest foot of a stand, from the edge.
const MAX_INSIDE_M: f64 = 6.0;
/// The steps towards the edge: the gradient of the distance is not exact.
const MOVES: u32 = 3;
/// No building is nearer to a stand than this ...
const NO_BUILDING_M: f64 = 100.0;
/// ... and none in the quarter in front nearer than this.
const NO_BUILDING_AHEAD_M: f64 = 150.0;
/// The least distance of a stand from a road.
const ROAD_M: f64 = 10.0;
/// A road or track this near and this far counts a place double.
const NEAR_ROAD_M: (f64, f64) = (50.0, 170.0);
/// How far the open ground in front is looked at.
const AHEAD_M: f64 = 45.0;
/// The grid on which the ground in front is looked at.
const SAMPLE_M: f64 = 3.0;
/// The share of the quarter in front that is open.
const OPEN_SHARE: f64 = 0.7;
/// Open ground of this size in front is a clearing; smaller is none ...
const CLEARING_M2: f64 = 2_500.0;
/// ... and larger is the outer forest line.
const OUTER_M2: f64 = 50_000.0;

type Point = (f64, f64);

/// One candidate of a tile that breaks no rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    /// The tile that drew it.
    pub tile: (i32, i32),
    /// Its number in the tile.
    pub number: u32,
    /// Where the author's zero is, in map metres.
    pub at: (f64, f64),
    /// Rotation in radians clockwise from north.
    pub yaw: f64,
    /// Its model.
    pub model: &'static ForestModel,
    /// How much it is preferred.
    pub weight: f64,
}

/// The random objects of one kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The objects.
    pub objects: Vec<ForestObject>,
    /// How many there should be; fewer are placed where the map has too few good places.
    pub wanted: usize,
}

/// What a candidate draws before any rule is tested.
#[derive(Debug, Clone, Copy)]
struct Draw {
    number: u32,
    at: Point,
    /// Picks the model.
    pick: u64,
    /// A direction, for the kinds that do not look for one.
    #[expect(dead_code, reason = "drawn for the kinds with a random direction")]
    yaw: f64,
}

/// The name of a kind in ids, in the seed and in `[forest_objects]`.
fn kind_name(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Stand => "hunting_stand",
        ObjectKind::Shack => "feed_shack",
        ObjectKind::Rack => "feed_rack",
        ObjectKind::WoodPile => "wood_piles",
        ObjectKind::Trap => "beetle_trap",
        ObjectKind::Anthill => "anthill",
    }
}

/// The candidates of a tile: they depend on the seed, the kind and the tile alone.
fn draws(seed: u64, kind: ObjectKind, tile: (i32, i32)) -> impl Iterator<Item = Draw> {
    let mut rng = rng_for(seed, &["forest", kind_name(kind), "candidates"], tile);
    (0..CANDIDATES).map(move |number| {
        let x = (f64::from(tile.0) + unit(&mut rng)) * TILE_M;
        let y = (f64::from(tile.1) + unit(&mut rng)) * TILE_M;
        let pick = rng.next_u64();
        let yaw = unit(&mut rng) * TAU;
        Draw {
            number,
            at: (x, y),
            pick,
            yaw,
        }
    })
}

/// The tiles that cover a map of `size` metres.
fn tiles(size: f64) -> impl Iterator<Item = (i32, i32)> {
    let mut n = 0;
    while f64::from(n) * TILE_M < size {
        n += 1;
    }
    (0..n).flat_map(move |y| (0..n).map(move |x| (x, y)))
}

/// The order in which candidates are taken: greater first; `u^(1/weight)` with `u` from
/// `hash_of(seed, ["forest", kind, "order"], tile, number)`.
fn order_key(seed: u64, c: &Candidate, kind: ObjectKind) -> f64 {
    let hash = hash_of(
        seed,
        &["forest", kind_name(kind), "order"],
        c.tile,
        c.number,
    );
    unit_of(hash).powf(c.weight.recip())
}

/// The forest of the map in km²: the cells of the outline that are no dwarf-pine belt (tree groups are no cells of
/// the outline).
fn forest_km2(input: &ForestryInput<'_>) -> f64 {
    let forest = input.forest;
    let side = u32::try_from(forest.size()).unwrap_or(u32::MAX);
    let cell = forest.cell_m();
    let belts = input.bands.iter().any(is_belt);
    // not the whole input: its callback is not shared between threads
    let (project, heightmap, bands) = (input.project, input.heightmap, input.bands);
    let cells: u64 = (0..side)
        .into_par_iter()
        .map(|row| {
            let mut n = 0_u64;
            for col in 0..side {
                let at = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
                if forest.is_forest_cell(col, row)
                    && !(belts && in_belt(project, heightmap, bands, at))
                {
                    n += 1;
                }
            }
            n
        })
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "cell counts are far below 2^53")]
    let cells = cells as f64;
    cells * cell * cell / 1e6
}

fn in_belt(project: &Project, heightmap: &Heightmap, bands: &[Band], at: Point) -> bool {
    site_of(project, heightmap, bands, at)
        .band
        .and_then(|i| bands.get(i))
        .is_some_and(is_belt)
}

/// `density` per km² of forest less the mapped ones.
fn wanted(density: f64, km2: f64, mapped: usize) -> usize {
    let total = (density * km2).round().clamp(0.0, f64::from(u32::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number, clamped to u32"
    )]
    let total = total as u32;
    usize::try_from(total)
        .unwrap_or(usize::MAX)
        .saturating_sub(mapped)
}

/// Takes the best candidate of every tile in the order of [`order_key`], `apart_m` from every object of its kind,
/// until there are `wanted`. `judge` gives the candidate of a draw that breaks no rule.
fn place(
    input: &ForestryInput<'_>,
    space: &mut Space<'_>,
    kind: ObjectKind,
    apart_m: f64,
    wanted: usize,
    judge: impl Fn(&Space<'_>, (i32, i32), Draw) -> Option<Candidate>,
) -> Vec<ForestObject> {
    if wanted == 0 {
        return Vec::new();
    }
    let seed = input.project.vegetation.seed;
    let mut kept: Vec<(f64, Candidate)> = tiles(input.project.map_size_m())
        .filter_map(|tile| {
            draws(seed, kind, tile)
                .filter_map(|draw| judge(space, tile, draw))
                .map(|c| (order_key(seed, &c, kind), c))
                .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.number.cmp(&a.1.number)))
        })
        .collect();
    kept.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.tile.cmp(&b.1.tile)));
    let mut objects = Vec::new();
    for (_, c) in kept {
        if objects.len() >= wanted {
            break;
        }
        if space.has_within(kind, c.at, apart_m) {
            continue;
        }
        // what was taken since the candidate was judged may be in the way now
        let Some(seat) = space.fits(c.model, c.at, c.yaw, false) else {
            continue;
        };
        let object = ForestObject {
            id: ObjectId {
                preset: FOREST_PRESET.to_owned(),
                feature: feature(kind, c.tile),
                slot: c.number,
            },
            model: c.model,
            at: c.at,
            yaw: c.yaw,
            seat,
        };
        space.take(&object);
        objects.push(object);
    }
    objects
}

fn feature(kind: ObjectKind, tile: (i32, i32)) -> String {
    format!("{}:{}:{}", kind_name(kind), tile.0, tile.1)
}

/// The foot of a stand for a drawn point: [`INSIDE_M`] inside the forest edge that is within [`EDGE_REACH_M`].
fn foot(input: &ForestryInput<'_>, from: Point) -> Option<Point> {
    let edge = |p: Point| input.forest.signed_edge_m(p);
    if edge(from).abs() > EDGE_REACH_M {
        return None;
    }
    let mut at = from;
    for _ in 0..MOVES {
        let d = edge(at);
        if (d - INSIDE_M).abs() < 0.5 {
            break;
        }
        let h = input.forest.cell_m();
        let east = edge((at.0 + h, at.1)) - edge((at.0 - h, at.1));
        let north = edge((at.0, at.1 + h)) - edge((at.0, at.1 - h));
        let length = east.hypot(north);
        if length < 1e-9 {
            break;
        }
        let by = (INSIDE_M - d) / length;
        at = (at.0 + east * by, at.1 + north * by);
    }
    (0.0..=MAX_INSIDE_M).contains(&edge(at)).then_some(at)
}

/// The places of the grid over the quarter in front of `at` looking to `view`, up to [`AHEAD_M`].
fn quarter(at: Point, view: f64) -> impl Iterator<Item = Point> {
    let rows = (0..)
        .map(|i| (f64::from(i) + 0.5) * SAMPLE_M)
        .take_while(|&ahead| ahead <= AHEAD_M);
    rows.flat_map(move |ahead| {
        (-15..=15)
            .map(move |k| f64::from(k) * SAMPLE_M)
            .filter(move |&beside: &f64| beside.abs() <= ahead && ahead.hypot(beside) <= AHEAD_M)
            .map(move |beside| step(step(at, view, ahead), view + PI / 2.0, beside))
    })
}

/// Whether enough of the quarter in front is open ground.
fn open_ahead(input: &ForestryInput<'_>, space: &Space<'_>, at: Point, view: f64) -> bool {
    let (mut open, mut all) = (0_u32, 0_u32);
    for p in quarter(at, view) {
        all += 1;
        if space.is_open(p) && input.surfaces.at(p.0, p.1) != SurfaceClass::WaterBed {
            open += 1;
        }
    }
    f64::from(open) >= OPEN_SHARE * f64::from(all)
}

/// The size of the open area that the view from `at` comes to first.
fn area_ahead(input: &ForestryInput<'_>, areas: &OpenAreas, at: Point, view: f64) -> f64 {
    let pace = (input.forest.cell_m() / 2.0).max(0.1);
    (1..=1000_u32)
        .map(|i| f64::from(i) * pace)
        .take_while(|&d| d <= AHEAD_M)
        .map(|d| areas.area_m2(step(at, view, d)))
        .find(|&m2| m2 > 0.0)
        .unwrap_or(0.0)
}

/// Whether no building is too near to a stand at `at` that looks to `view`.
fn no_building(space: &Space<'_>, at: Point, view: f64) -> bool {
    let ahead = |p: Point| {
        let (east, north) = (p.0 - at.0, p.1 - at.1);
        // within 45 degrees of the view
        east * view.sin() + north * view.cos() >= east.hypot(north) * (PI / 4.0).cos()
    };
    space
        .edges_near(KeepKind::Building, at, NO_BUILDING_AHEAD_M)
        .all(|(a, b, half_m)| {
            if segment_distance(at, a, b) - half_m < NO_BUILDING_M {
                return false;
            }
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            let mut t = 0.0;
            // every metre of the side, and its end
            loop {
                let part = if length > 0.0 { t / length } else { 1.0 };
                let part = part.min(1.0);
                let p = (a.0 + part * (b.0 - a.0), a.1 + part * (b.1 - a.1));
                if ahead(p) && (p.0 - at.0).hypot(p.1 - at.1) - half_m <= NO_BUILDING_AHEAD_M {
                    return false;
                }
                if part >= 1.0 {
                    return true;
                }
                t += 1.0;
            }
        })
}

/// How much a place is preferred, from the open area in front and the distance to the nearest road; `None` where
/// that area is too small.
fn stand_weight(open_m2: f64, road_m: Option<f64>) -> Option<f64> {
    if open_m2 < CLEARING_M2 {
        return None;
    }
    let mut weight = if open_m2 <= OUTER_M2 { 2.0 } else { 1.0 };
    if road_m.is_some_and(|d| (NEAR_ROAD_M.0..=NEAR_ROAD_M.1).contains(&d)) {
        weight *= 2.0;
    }
    Some(weight)
}

/// The candidate of a stand for a draw that breaks no rule.
fn stand(
    input: &ForestryInput<'_>,
    areas: &OpenAreas,
    space: &Space<'_>,
    tile: (i32, i32),
    draw: Draw,
) -> Option<Candidate> {
    let at = foot(input, draw.at)?;
    if in_belt(input.project, input.heightmap, input.bands, at) {
        return None;
    }
    let road = space.distance_to(KeepKind::Road, at, NEAR_ROAD_M.1);
    if road.is_some_and(|d| d < ROAD_M) {
        return None;
    }
    let name = format!("{}/{}", feature(ObjectKind::Stand, tile), draw.number);
    let view = view_bearing(input, space, &name, at);
    let weight = stand_weight(area_ahead(input, areas, at, view), road)?;
    let model = model_of(ObjectKind::Stand, draw.pick)?;
    // the ladder points away from the view
    let yaw = ladder_to(model, view + PI);
    if !no_building(space, at, view) || !open_ahead(input, space, at, view) {
        return None;
    }
    space.fits(model, at, yaw, false)?;
    Some(Candidate {
        tile,
        number: draw.number,
        at,
        yaw,
        model,
        weight,
    })
}

/// Places the random hunting stands at clearings and forest lines and takes their places in `space`. `mapped` is the
/// number of mapped stands, which are in `space` already: they count for the number and for the least distance.
pub fn stands(input: &ForestryInput<'_>, space: &mut Space<'_>, mapped: usize) -> Placed {
    let density = input.project.forest_objects.hunting_stand;
    let wanted = wanted(density, forest_km2(input), mapped);
    let areas = input.forest.open_areas();
    let objects = place(
        input,
        space,
        ObjectKind::Stand,
        STAND_APART_M,
        wanted,
        |space, tile, draw| stand(input, &areas, space, tile, draw),
    );
    Placed { objects, wanted }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clearing_and_a_road_near_by_count_double() {
        let same = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-12);
        assert_eq!(stand_weight(2_499.0, Some(100.0)), None);
        assert!(same(stand_weight(2_500.0, None), 2.0));
        assert!(same(stand_weight(50_000.0, None), 2.0));
        assert!(same(stand_weight(50_001.0, None), 1.0));
        assert!(same(stand_weight(50_001.0, Some(50.0)), 2.0));
        assert!(same(stand_weight(3_000.0, Some(170.0)), 4.0));
        assert!(same(stand_weight(3_000.0, Some(49.0)), 2.0));
    }

    #[test]
    fn a_greater_weight_is_taken_earlier() {
        let Some(model) = model_of(ObjectKind::Stand, 0) else {
            panic!("a stand model");
        };
        for number in 0..16 {
            let c = |weight| Candidate {
                tile: (3, 4),
                number,
                at: (0.0, 0.0),
                yaw: 0.0,
                model,
                weight,
            };
            let key = |weight| order_key(7, &c(weight), ObjectKind::Stand);
            assert!(key(4.0) >= key(2.0) && key(2.0) >= key(1.0));
            assert!((0.0..=1.0).contains(&key(1.0)));
        }
    }
}
