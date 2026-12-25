// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The random forest objects (design 5.3).
//!
//! The map is divided into tiles. Each tile draws candidates of a kind (16 for a hunting stand, else 8) from the
//! vegetation seed, the kind and the tile alone, drops those that break a rule and keeps the best one. The kept ones
//! of the map are taken in the order of a seeded hash, with the least distance of the kind, until the number is
//! reached.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use rand_core::Rng;
use rayon::prelude::*;

use super::mapped::{ladder_to, model_of, step, view_bearing};
use super::models::{FOREST_MODELS, ForestModel, ObjectKind};
use super::space::{Space, foot_of, outline_distance};
use super::{FOREST_PRESET, ForestObject, ForestryInput, ForestryReport, KindReport};
use crate::fill::poisson::unit;
use crate::fill::rng::{hash_of, rng_for};
use crate::heightmap::Heightmap;
use crate::objects::ObjectId;
use crate::project::Project;
use crate::surface::SurfaceClass;
use crate::surround::{KeepKind, LineKind, segment_distance};
use crate::vegetation::bands::{Band, is_belt, unit_of};
use crate::vegetation::fills::site_of;
use crate::vegetation::forest::OpenAreas;

/// The side of a tile in map metres.
pub const TILE_M: f64 = 128.0;
/// The candidates of a tile for a hunting stand ...
const STAND_CANDIDATES: u32 = 16;
/// ... and for every other kind.
const CANDIDATES: u32 = 8;

/// The least distance between two objects of a kind.
const STAND_APART_M: f64 = 300.0;
const SHACK_APART_M: f64 = 400.0;
const RACK_APART_M: f64 = 150.0;
const TRAP_APART_M: f64 = 100.0;
const ROW_APART_M: f64 = 150.0;
/// How far inside the forest a shack stands at least ...
const SHACK_INSIDE_M: f64 = 10.0;
/// ... and a rack or a trap.
const SMALL_INSIDE_M: f64 = 5.0;
/// The most distance of a shack from a road or path.
const SHACK_ROAD_M: f64 = 100.0;
/// The share of conifers of a conifer stand.
const CONIFER_SHARE: f64 = 0.5;
/// The most hills of a group ...
const HILLS: u32 = 3;
/// ... each this near to the first, so that no two are more than 25 m apart.
const HILL_M: (f64, f64) = (4.5, 12.5);
/// From pile to pile of a row.
const PILE_STEP_M: f64 = 2.5;
/// The near side of a row from the road's edge, and the most a pile may stand from it.
const PILE_ROAD_M: (f64, f64) = (1.0, 4.0);
/// Where the whole row does not fit, it is tried this much further from the track, all its piles alike. At the least
/// distance a bend of the track or what stands for its road piece is in the way of the end piles.
const PILE_OUT_M: [f64; 4] = [0.0, 0.5, 1.0, 1.5];
/// How far on both sides of a track there has to be forest.
const BESIDE_M: u32 = 20;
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
    let count = if kind == ObjectKind::Stand {
        STAND_CANDIDATES
    } else {
        CANDIDATES
    };
    (0..count).map(move |number| {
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

/// The best candidate of every tile, in the order of [`order_key`]. `judge` gives the candidate of a draw that
/// breaks no rule, and what else it takes to build it.
fn choose<T>(
    input: &ForestryInput<'_>,
    kind: ObjectKind,
    judge: impl Fn((i32, i32), Draw) -> Option<(Candidate, T)>,
) -> Vec<(Candidate, T)> {
    let seed = input.project.vegetation.seed;
    let mut kept: Vec<(f64, (Candidate, T))> = tiles(input.project.map_size_m())
        .filter_map(|tile| {
            draws(seed, kind, tile)
                .filter_map(|draw| judge(tile, draw))
                .map(|c| (order_key(seed, &c.0, kind), c))
                .max_by(|a, b| {
                    let number = b.1.0.number.cmp(&a.1.0.number);
                    a.0.total_cmp(&b.0).then(number)
                })
        })
        .collect();
    kept.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.0.tile.cmp(&b.1.0.tile)));
    kept.into_iter().map(|(_, c)| c).collect()
}

/// Takes the object of `model` at `at` when it is still free; the candidate `c` names it.
fn put(
    space: &mut Space<'_>,
    c: &Candidate,
    slot: u32,
    model: &'static ForestModel,
    at: Point,
    yaw: f64,
) -> Option<ForestObject> {
    let seat = space.fits(model, at, yaw, false)?;
    let object = ForestObject {
        id: ObjectId {
            preset: FOREST_PRESET.to_owned(),
            feature: feature(model.kind, c.tile),
            slot,
        },
        model,
        at,
        yaw,
        seat,
    };
    space.take(&object);
    Some(object)
}

/// Places one object per candidate, `apart_m` from every object of its kind, until there are `wanted`.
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
    let kept = choose(input, kind, |tile, draw| {
        judge(space, tile, draw).map(|c| (c, ()))
    });
    let mut objects = Vec::new();
    for (c, ()) in kept {
        if objects.len() >= wanted {
            break;
        }
        if !space.has_within(kind, c.at, apart_m) {
            // what was taken since the candidate was judged may be in the way now
            objects.extend(put(space, &c, c.number, c.model, c.at, c.yaw));
        }
    }
    objects
}

fn feature(kind: ObjectKind, tile: (i32, i32)) -> String {
    format!("{}:{}:{}", kind_name(kind), tile.0, tile.1)
}

/// Whether `text` is the feature of the id of a random object: a kind and two tile numbers.
pub(super) fn is_random_feature(text: &str) -> bool {
    let mut parts = text.split(':');
    let kind = parts.next();
    let number = |part: Option<&str>| part.is_some_and(|p| p.parse::<i32>().is_ok());
    FOREST_MODELS
        .iter()
        .any(|m| kind == Some(kind_name(m.kind)))
        && number(parts.next())
        && number(parts.next())
        && parts.next().is_none()
}

/// The candidate of a draw for an object of `model` at its drawn place, when it is free there.
fn at_draw(
    space: &Space<'_>,
    tile: (i32, i32),
    draw: Draw,
    model: &'static ForestModel,
    yaw: f64,
) -> Option<Candidate> {
    space.fits(model, draw.at, yaw, false)?;
    Some(Candidate {
        tile,
        number: draw.number,
        at: draw.at,
        yaw,
        model,
        weight: 1.0,
    })
}

/// Whether `at` is forest, `inside_m` or more from its edge, and no dwarf-pine belt.
fn deep_in_forest(input: &ForestryInput<'_>, at: Point, inside_m: f64) -> bool {
    input.forest.is_forest(at)
        && input.forest.signed_edge_m(at) >= inside_m
        && !in_belt(input.project, input.heightmap, input.bands, at)
}

fn conifers(input: &ForestryInput<'_>, at: Point) -> bool {
    (input.conifer_share)(at) >= CONIFER_SHARE
}

/// What a shack and a rack keep away from; a bridge is kept as a deck.
const WAYS: [KeepKind; 3] = [KeepKind::Road, KeepKind::Path, KeepKind::Deck];

/// Whether a way of `kinds` is nearer than [`ROAD_M`].
fn beside_way(space: &Space<'_>, kinds: &[KeepKind], at: Point) -> bool {
    space
        .nearest_shape(kinds, at, ROAD_M)
        .is_some_and(|(d, _)| d < ROAD_M)
}

/// The parts of the built roads that run over a bridge. A rail bridge is a deck too, but no road runs on it.
fn road_bridges(input: &ForestryInput<'_>, space: &Space<'_>) -> Vec<TrackPart> {
    input
        .surroundings
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Road)
        .flat_map(|l| {
            l.built
                .iter()
                .flat_map(|run| run.windows(2))
                .filter_map(|pair| match *pair {
                    [a, b] => Some((a, b, l.half_width_m)),
                    _ => None,
                })
        })
        .filter(|&(a, b, _)| space.covers(KeepKind::Deck, middle(a, b)))
        .collect()
}

fn middle(a: Point, b: Point) -> Point {
    (a.0.midpoint(b.0), a.1.midpoint(b.1))
}

/// The nearest point of the middle of a road, road bridge or path whose edge is within [`SHACK_ROAD_M`] of `at`.
fn shack_way(space: &Space<'_>, bridges: &[TrackPart], at: Point) -> Option<Point> {
    let bridge = bridges.iter().map(|&(a, b, half_m)| {
        let p = foot_of(at, a, b);
        (((p.0 - at.0).hypot(p.1 - at.1) - half_m).max(0.0), p)
    });
    space
        .nearest_shape(&[KeepKind::Road, KeepKind::Path], at, SHACK_ROAD_M)
        .into_iter()
        .chain(bridge)
        .filter(|&(d, _)| d <= SHACK_ROAD_M)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
}

fn shack(
    input: &ForestryInput<'_>,
    space: &Space<'_>,
    bridges: &[TrackPart],
    tile: (i32, i32),
    draw: Draw,
) -> Option<Candidate> {
    if !deep_in_forest(input, draw.at, SHACK_INSIDE_M) || beside_way(space, &WAYS, draw.at) {
        return None;
    }
    let way = shack_way(space, bridges, draw.at)?;
    let model = model_of(ObjectKind::Shack, draw.pick)?;
    let yaw = ladder_to(model, (way.0 - draw.at.0).atan2(way.1 - draw.at.1));
    at_draw(space, tile, draw, model, yaw)
}

fn rack(
    input: &ForestryInput<'_>,
    space: &Space<'_>,
    tile: (i32, i32),
    draw: Draw,
) -> Option<Candidate> {
    if !deep_in_forest(input, draw.at, SMALL_INSIDE_M) || beside_way(space, &WAYS, draw.at) {
        return None;
    }
    let model = model_of(ObjectKind::Rack, draw.pick)?;
    at_draw(space, tile, draw, model, draw.yaw)
}

fn trap(
    input: &ForestryInput<'_>,
    space: &Space<'_>,
    tile: (i32, i32),
    draw: Draw,
) -> Option<Candidate> {
    if !deep_in_forest(input, draw.at, SMALL_INSIDE_M) || !conifers(input, draw.at) {
        return None;
    }
    let model = model_of(ObjectKind::Trap, draw.pick)?;
    at_draw(space, tile, draw, model, draw.yaw)
}

fn anthill(
    input: &ForestryInput<'_>,
    space: &Space<'_>,
    tile: (i32, i32),
    draw: Draw,
) -> Option<Candidate> {
    if !deep_in_forest(input, draw.at, 0.0) || !conifers(input, draw.at) {
        return None;
    }
    let model = model_of(ObjectKind::Anthill, draw.pick)?;
    at_draw(space, tile, draw, model, draw.yaw)
}

/// A number in 0..1 of a candidate, one of several by `name` and `index`; like the draws it depends on the seed, the
/// kind, the tile and the number of the candidate alone.
fn chance(seed: u64, c: &Candidate, name: &str, index: u32) -> f64 {
    let kind = kind_name(c.model.kind);
    let number = c.number * 16 + index;
    unit_of(hash_of(seed, &["forest", kind, name], c.tile, number))
}

/// Places groups of anthills until there are `wanted` hills. The first hill of a group has to fit; of the others the
/// ones that fit are built.
fn anthills(input: &ForestryInput<'_>, space: &mut Space<'_>, wanted: usize) -> Vec<ForestObject> {
    if wanted == 0 {
        return Vec::new();
    }
    let kept = choose(input, ObjectKind::Anthill, |tile, draw| {
        anthill(input, space, tile, draw).map(|c| (c, ()))
    });
    let seed = input.project.vegetation.seed;
    let mut objects = Vec::new();
    for (c, ()) in kept {
        if objects.len() >= wanted {
            break;
        }
        let Some(first) = put(space, &c, c.number * 4, c.model, c.at, c.yaw) else {
            continue;
        };
        objects.push(first);
        let size = chance(seed, &c, "group", 0);
        // 1 hill for 3 groups of 4, else 2 or 3
        let size = if size < 0.75 {
            1
        } else if size < 0.875 {
            2
        } else {
            HILLS
        };
        for index in 1..size {
            if objects.len() >= wanted {
                break;
            }
            let far = HILL_M.0 + chance(seed, &c, "far", index) * (HILL_M.1 - HILL_M.0);
            let at = step(c.at, chance(seed, &c, "bearing", index) * TAU, far);
            if deep_in_forest(input, at, 0.0) && conifers(input, at) {
                let yaw = chance(seed, &c, "yaw", index) * TAU;
                objects.extend(put(space, &c, c.number * 4 + index, c.model, at, yaw));
            }
        }
    }
    objects
}

/// A segment of an unpaved road as built, with half its width.
type TrackPart = (Point, Point, f64);

/// The unpaved roads and tracks as built, each segment in every tile that it comes within a tile of.
struct Tracks {
    parts: BTreeMap<(i32, i32), Vec<TrackPart>>,
    /// The tiles of a side of the map.
    n: i32,
}

/// The half width of the road strip that the segment `a`-`b` of a built line lies on.
fn strip_half_m(space: &Space<'_>, a: Point, b: Point) -> Option<f64> {
    let at = middle(a, b);
    let along = (b.0 - a.0, b.1 - a.1);
    space
        .edges_near(KeepKind::Road, at, 0.5)
        .filter(|&(c, d, _)| {
            // on it and along it, not a road that crosses there
            let other = (d.0 - c.0, d.1 - c.1);
            let cross = along.0 * other.1 - along.1 * other.0;
            segment_distance(at, c, d) < 0.1
                && cross.abs() <= 0.5 * along.0.hypot(along.1) * other.0.hypot(other.1)
        })
        .map(|(_, _, half_m)| half_m)
        .max_by(f64::total_cmp)
}

/// The number of the tile of the coordinate `v`, on a map of `n` tiles a side.
fn tile_of(v: f64, n: i32) -> i32 {
    let mut i = 0;
    while i + 1 < n && f64::from(i + 1) * TILE_M <= v {
        i += 1;
    }
    i
}

impl Tracks {
    fn new(input: &ForestryInput<'_>, space: &Space<'_>) -> Tracks {
        let n = tiles(input.project.map_size_m())
            .last()
            .map_or(0, |t| t.0 + 1);
        let mut out: BTreeMap<(i32, i32), Vec<TrackPart>> = BTreeMap::new();
        for line in input.surroundings.lines.iter().filter(|l| l.unpaved) {
            for pair in line.built.iter().flat_map(|run| run.windows(2)) {
                let [a, b] = *pair else { continue };
                if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
                    continue;
                }
                // a piece has its road strip; a bridge has a deck instead and is no place for a row
                let half_m = match strip_half_m(space, a, b) {
                    Some(half_m) => half_m,
                    None if space.covers(KeepKind::Deck, middle(a, b)) => continue,
                    None => line.half_width_m,
                };
                let range =
                    |p: f64, q: f64| tile_of(p.min(q) - TILE_M, n)..=tile_of(p.max(q) + TILE_M, n);
                for y in range(a.1, b.1) {
                    for x in range(a.0, b.0) {
                        out.entry((x, y)).or_default().push((a, b, half_m));
                    }
                }
            }
        }
        Tracks { parts: out, n }
    }

    fn near(&self, tile: (i32, i32)) -> &[TrackPart] {
        self.parts.get(&tile).map_or(&[], Vec::as_slice)
    }

    /// Whether `outline` keeps to the distances of a row from the edge of the tracks of `tile` and around.
    fn keeps_beside(&self, outline: &[Point; 4], tile: (i32, i32)) -> bool {
        let gap = self
            .near(tile)
            .iter()
            .map(|&(a, b, half_m)| outline_distance(outline, a, b) - half_m)
            .fold(f64::INFINITY, f64::min);
        (PILE_ROAD_M.0..=PILE_ROAD_M.1).contains(&gap)
    }
}

/// Whether there is forest within [`BESIDE_M`] of the edge of a track at `at`, the way `(east, north)` from it.
fn forest_beside(input: &ForestryInput<'_>, at: Point, half_m: f64, (east, north): Point) -> bool {
    (1..=BESIDE_M).any(|d| {
        let d = half_m + f64::from(d);
        deep_in_forest(input, (at.0 + east * d, at.1 + north * d), 0.0)
    })
}

/// The nearest point of a track within a tile of `from` with forest on both sides, the direction of the track there
/// and half its width. A bridge is no place for it.
fn anchor(
    input: &ForestryInput<'_>,
    space: &Space<'_>,
    tracks: &Tracks,
    tile: (i32, i32),
    from: Point,
) -> Option<(Point, Point, f64)> {
    let mut near: Vec<(f64, Point, Point, f64)> = tracks
        .near(tile)
        .iter()
        .filter_map(|&(a, b, half_m)| {
            let p = foot_of(from, a, b);
            let d = (p.0 - from.0).hypot(p.1 - from.1);
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            let along = ((b.0 - a.0) / length, (b.1 - a.1) / length);
            (d <= TILE_M && length > 0.0).then_some((d, p, along, half_m))
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter()
        .map(|(_, p, along, half_m)| (p, along, half_m))
        .find(|&(p, along, half_m)| {
            !space.covers(KeepKind::Deck, p)
                && forest_beside(input, p, half_m, (-along.1, along.0))
                && forest_beside(input, p, half_m, (along.1, -along.0))
        })
}

/// A pile of a row before it is built.
#[derive(Debug, Clone, Copy)]
struct Pile {
    model: &'static ForestModel,
    at: Point,
    yaw: f64,
    /// The point of the track beside its zero, and the direction of the track, which is its model x.
    track: Point,
    along: Point,
    /// The direction from the track to the pile.
    out: Point,
    /// Its place in the row as drawn, which its id keeps when the row is cut.
    index: u32,
}

impl Pile {
    /// The same pile `metres` further from the track.
    fn set_out(mut self, metres: f64) -> Pile {
        self.at = (
            self.at.0 + self.out.0 * metres,
            self.at.1 + self.out.1 * metres,
        );
        self
    }

    /// Whether the track beside it, over its length, is on a bridge.
    fn beside_deck(&self, space: &Space<'_>) -> bool {
        let ([x0, _, _], [x1, _, _]) = (self.model.shape.min, self.model.shape.max);
        // every half metre; no model is as long as 32 m
        (0..64)
            .map(|i| x0 + f64::from(i) * 0.5)
            .take_while(|&x| x < x1)
            .chain(std::iter::once(x1))
            .any(|x| {
                let p = (
                    self.track.0 + self.along.0 * x,
                    self.track.1 + self.along.1 * x,
                );
                space.covers(KeepKind::Deck, p)
            })
    }
}

/// The piles of the row of a candidate beside the track at `at`, which runs the way `along`.
fn row_of(seed: u64, c: &Candidate, left: bool, at: Point, along: Point, half_m: f64) -> Vec<Pile> {
    // 2 to 5 piles with the weights 2, 5, 2, 1
    let length = match chance(seed, c, "length", 0) * 10.0 {
        u if u < 2.0 => 2,
        u if u < 7.0 => 3,
        u if u < 9.0 => 4,
        _ => 5,
    };
    let side = if left { 1.0 } else { -1.0 };
    // model x runs along the track, model z to its left
    let yaw = (-along.1).atan2(along.0).rem_euclid(TAU);
    (0..length)
        .filter_map(|index: u32| {
            let pick = hash_of(
                seed,
                &["forest", kind_name(ObjectKind::WoodPile), "model"],
                c.tile,
                c.number * 16 + index,
            );
            let model = model_of(ObjectKind::WoodPile, pick)?;
            // how far the model reaches from its zero towards the road
            let [_, _, z0] = model.shape.min;
            let [_, _, z1] = model.shape.max;
            let reach = if left { -z0 } else { z1 };
            // a millimetre more, so that rounding does not put it too near
            let beside = side * (half_m + PILE_ROAD_M.0 + 1e-3 + reach);
            let ahead = (f64::from(index) - f64::from(length - 1) / 2.0) * PILE_STEP_M;
            let track = (at.0 + along.0 * ahead, at.1 + along.1 * ahead);
            Some(Pile {
                model,
                at: (track.0 - along.1 * beside, track.1 + along.0 * beside),
                yaw,
                track,
                along,
                out: (-along.1 * side, along.0 * side),
                index,
            })
        })
        .collect()
}

/// The first of the longest runs of piles that fit.
fn longest_run(fits: &[bool]) -> std::ops::Range<usize> {
    let (mut best, mut start) = (0..0, 0);
    for (i, &fit) in fits.iter().enumerate() {
        if !fit {
            start = i + 1;
        } else if i + 1 - start > best.len() {
            best = start..i + 1;
        }
    }
    best
}

/// The longest part of the row that fits, at the first distance from the track that gives it; empty when not even 2
/// piles do. All are looked at before any is taken, as the piles of a row stand closer together than other objects may.
fn fitting(space: &Space<'_>, tracks: &Tracks, row: &[Pile]) -> Vec<Pile> {
    let fits = |p: &Pile| {
        !p.beside_deck(space)
            && space.fits(p.model, p.at, p.yaw, false).is_some()
            && tracks.keeps_beside(
                &p.model.shape.outline(p.at, p.yaw, 1.0),
                (tile_of(p.at.0, tracks.n), tile_of(p.at.1, tracks.n)),
            )
    };
    let mut best = Vec::new();
    for out in PILE_OUT_M {
        let moved: Vec<Pile> = row.iter().map(|p| p.set_out(out)).collect();
        let run = longest_run(&moved.iter().map(&fits).collect::<Vec<_>>());
        if run.len() > best.len() {
            best = moved.get(run).map_or_else(Vec::new, <[Pile]>::to_vec);
        }
        if best.len() == row.len() {
            break;
        }
    }
    if best.len() < 2 {
        best.clear();
    }
    best
}

/// Places rows of wood piles until there are `wanted` rows; returns their piles and the number of rows.
fn piles(
    input: &ForestryInput<'_>,
    space: &mut Space<'_>,
    wanted: usize,
) -> (Vec<ForestObject>, usize) {
    let (mut objects, mut rows) = (Vec::new(), 0);
    if wanted == 0 {
        return (objects, rows);
    }
    let tracks = Tracks::new(input, space);
    // first the places where the whole row fits, then, while rows are missing, those where a part of it does
    for whole in [true, false] {
        if rows < wanted {
            rows += pile_pass(input, space, &tracks, whole, wanted - rows, &mut objects);
        }
    }
    (objects, rows)
}

/// Builds up to `missing` rows into `objects` and returns their number: the best candidate of every tile, only those
/// whose row fits in full when `whole`.
fn pile_pass(
    input: &ForestryInput<'_>,
    space: &mut Space<'_>,
    tracks: &Tracks,
    whole: bool,
    missing: usize,
    objects: &mut Vec<ForestObject>,
) -> usize {
    let seed = input.project.vegetation.seed;
    let kept = choose(input, ObjectKind::WoodPile, |tile, draw| {
        let (at, along, half_m) = anchor(input, space, tracks, tile, draw.at)?;
        let c = Candidate {
            tile,
            number: draw.number,
            at,
            yaw: 0.0,
            model: model_of(ObjectKind::WoodPile, draw.pick)?,
            weight: 1.0,
        };
        let row = row_of(seed, &c, draw.pick % 2 == 0, at, along, half_m);
        let fit = fitting(space, tracks, &row).len();
        (fit > 0 && (!whole || fit == row.len())).then_some((c, row))
    });
    let mut rows = 0;
    for (c, row) in kept {
        if rows >= missing {
            break;
        }
        let row = fitting(space, tracks, &row);
        let near = row
            .iter()
            .any(|p| space.has_within(ObjectKind::WoodPile, p.at, ROW_APART_M));
        if row.is_empty() || near {
            continue;
        }
        // seated first: a pile would be in the way of the next
        let built: Vec<ForestObject> = row
            .iter()
            .filter_map(
                |&Pile {
                     model,
                     at,
                     yaw,
                     index,
                     ..
                 }| {
                    Some(ForestObject {
                        id: ObjectId {
                            preset: FOREST_PRESET.to_owned(),
                            feature: feature(ObjectKind::WoodPile, c.tile),
                            slot: c.number * 8 + index,
                        },
                        model,
                        at,
                        yaw,
                        seat: space.fits(model, at, yaw, false)?,
                    })
                },
            )
            .collect();
        for object in &built {
            space.take(object);
        }
        objects.extend(built);
        rows += 1;
    }
    rows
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

/// What a stand keeps [`ROAD_M`] from.
const STAND_WAYS: [KeepKind; 2] = [KeepKind::Road, KeepKind::Deck];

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
    if beside_way(space, &STAND_WAYS, at) {
        return None;
    }
    let name = format!("{}/{}", feature(ObjectKind::Stand, tile), draw.number);
    let view = view_bearing(input, space, &name, at);
    let open_m2 = area_ahead(input, areas, at, view);
    if open_m2 < CLEARING_M2 {
        return None;
    }
    let model = model_of(ObjectKind::Stand, draw.pick)?;
    // the ladder points away from the view
    let yaw = ladder_to(model, view + PI);
    if !no_building(space, at, view) || !open_ahead(input, space, at, view) {
        return None;
    }
    space.fits(model, at, yaw, false)?;
    let road = space.nearest_shape(&STAND_WAYS, at, NEAR_ROAD_M.1);
    Some(Candidate {
        tile,
        number: draw.number,
        at,
        yaw,
        model,
        weight: stand_weight(open_m2, road.map(|(d, _)| d))?,
    })
}

/// The stands, `wanted` of them.
fn place_stands(
    input: &ForestryInput<'_>,
    space: &mut Space<'_>,
    wanted: usize,
) -> Vec<ForestObject> {
    if wanted == 0 {
        return Vec::new();
    }
    let areas = input.forest.open_areas();
    place(
        input,
        space,
        ObjectKind::Stand,
        STAND_APART_M,
        wanted,
        |space, tile, draw| stand(input, &areas, space, tile, draw),
    )
}

/// Places the random hunting stands at clearings and forest lines and takes their places in `space`. `mapped` is the
/// number of mapped stands, which are in `space` already: they count for the number and for the least distance.
pub fn stands(input: &ForestryInput<'_>, space: &mut Space<'_>, mapped: usize) -> Placed {
    let density = input.project.forest_objects.hunting_stand;
    let km2 = if density > 0.0 {
        forest_km2(input)
    } else {
        0.0
    };
    let wanted = wanted(density, km2, mapped);
    let objects = place_stands(input, space, wanted);
    Placed { objects, wanted }
}

/// Places the random objects of every kind and adds them to `objects`; `report` has the mapped ones already and gets
/// the random ones.
pub(super) fn place_all(
    input: &ForestryInput<'_>,
    space: &mut Space<'_>,
    report: &mut ForestryReport,
    objects: &mut Vec<ForestObject>,
) {
    let settings = &input.project.forest_objects;
    let km2 = forest_km2(input);
    let ask = |of: &mut KindReport, density: f64| {
        of.wanted = wanted(density, km2, of.mapped);
        of.wanted
    };
    let number = ask(&mut report.hunting_stand, settings.hunting_stand);
    let placed = place_stands(input, space, number);
    report.hunting_stand.random = placed.len();
    objects.extend(placed);

    let number = ask(&mut report.feed_shack, settings.feed_shack);
    let bridges = road_bridges(input, space);
    let placed = place(
        input,
        space,
        ObjectKind::Shack,
        SHACK_APART_M,
        number,
        |space, tile, draw| shack(input, space, &bridges, tile, draw),
    );
    report.feed_shack.random = placed.len();
    objects.extend(placed);

    let number = ask(&mut report.feed_rack, settings.feed_rack);
    let placed = place(
        input,
        space,
        ObjectKind::Rack,
        RACK_APART_M,
        number,
        |space, tile, draw| rack(input, space, tile, draw),
    );
    report.feed_rack.random = placed.len();
    objects.extend(placed);

    let number = ask(&mut report.wood_piles, settings.wood_piles);
    let (placed, rows) = piles(input, space, number);
    report.wood_piles.random = rows;
    objects.extend(placed);

    let number = ask(&mut report.beetle_trap, settings.beetle_trap);
    let placed = place(
        input,
        space,
        ObjectKind::Trap,
        TRAP_APART_M,
        number,
        |space, tile, draw| trap(input, space, tile, draw),
    );
    report.beetle_trap.random = placed.len();
    objects.extend(placed);

    let number = ask(&mut report.anthill, settings.anthill);
    let placed = anthills(input, space, number);
    report.anthill.random = placed.len();
    objects.extend(placed);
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

    #[test]
    fn a_blocked_first_pile_leaves_the_piles_behind_it() {
        assert_eq!(longest_run(&[false, true, true]), 1..3);
        assert_eq!(longest_run(&[true, true, false, true, true, true]), 3..6);
        assert_eq!(longest_run(&[true, false, true]), 0..1);
        assert_eq!(longest_run(&[false, false]), 0..0);
        assert_eq!(longest_run(&[]), 0..0);
    }
}
