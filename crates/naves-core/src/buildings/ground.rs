// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The height of a building and the ground under it (design 6.8). Houses stand upright. Lengths are map metres,
//! and the ground is the one the game reads ([`Heightmap::sample_game`]).
//!
//! # Bounds
//!
//! The zero of a building may lie where the ground is at most `up` above it and at most `down` below it:
//!
//! - `up` is 0.3 m, or the floor less a clearance when that is less (it may be negative): 0.2 m, for barns, stables,
//!   garages, sheds, workshops, warehouses and industrial halls 0.02 m. A model without a known floor counts with its
//!   lowest sill of at most 2 m, one with neither has `up` = 0.3.
//! - `down` is how far the foundation reaches less 0.2 m, and 0 for a foundation under 0.2 m. In the 2 m in front
//!   of an entrance without stairs, over its width, it is at most `0.4 - sill`. The floor wins where the two
//!   contradict each other: `down` is never under `0.1 - up`, also for a model that barely has a foundation.
//!   Such a foundation can be in the air by up to `0.1 - up - depth` ([`Seat::gap_m`]).
//!   Entrances with a sill over 2 m are upper floors and count for nothing.
//!
//! # A vertex
//!
//! The pad is every free vertex of a cell that comes within [`PAD_M`] of the outline, or that the ground in front of
//! an entrance lies in, and every held one of a cell the building stands on whose ground may still change: the ground
//! there is made of them, so they keep the bounds. Further out the bounds widen by [`SLOPE`] times the distance from
//! the pad, the way back to the terrain.
//!
//! A held vertex is one whose range is not unbounded: road, rail, water, lot, or taken by a neighbour. Two of them
//! keep less than the pad does, as the design asks the [`PAD_M`] of the free ground only:
//!
//! - a corner of no cell the outline or the front of an entrance touches lies beside the building, not under it. It
//!   keeps the bounds of the slope instead, and those start at the ground the building stands on, not at the pad;
//! - in a cell the building stands on whose corners all stand at one height, the ground cannot change, so what counts
//!   is the real ground in that cell under the outline (under the front, for a door): its lowest and highest limit the
//!   zero itself, instead of the heights of the corners. A corner of such a cell that no cell with ground which may
//!   change touches says nothing of the zero.
//!
//! # The zero
//!
//! Where the ground under the building fits as it is, the zero is the mean ground, held to the bounds. Else it is the
//! one whose largest change of a height, under the building or in the slope, is smallest, and of those within 1 cm of
//! it the nearest to the mean ground. So cut and fill are lopsided as the bounds are, and a building is only refused
//! for too much earth when nearly no zero can do it: the search is careful and refuses a very few it need not. The
//! move that is made smallest is what a building adds to the ground as it is. The limit is against the terrain: no
//! vertex ends further from it than the building's limit, or than a neighbour has already taken it, so a row of
//! houses does not add up. No ground changes further than
//! [`SLOPE_REACH_M`] from the pad. The slope reaches further or less far with another zero; a vertex met at a zero
//! that was given up still counts, which can only make the answer more careful.
//!
//! What the user put there ([`Ground::seat_anyway`]) may move as much as a landmark, and else leaves the ground.
//!
//! # Several parts
//!
//! A palace is several models ([`Placed`]) with one zero: the bounds are those of all parts at once, and the floor
//! wins across them, so `down` is at least 0.1 less the smallest `up` of all.
//!
//! # The sea
//!
//! The game's sea lies at 0 m on every map. Where tide and waves reach the ground under a building ([`SEA_M`]), it has
//! [`NoHeight::Sea`]; what the user put there stands all the same.
//!
//! # The edge and no data
//!
//! A building whose outline reaches off the map, or that stands on a vertex without data (NaN, infinite), has
//! [`NoHeight::Fixed`]. Pads and slopes that reach off the map end at its edge, and vertices without data there are
//! left alone.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::stage::PlacedBuilding;
use super::{BuildingId, BuildingModel, Category, Entrance};
use crate::flat::{LIMIT, Point, hull, segment_distance};
use crate::heightmap::Heightmap;
use crate::surround::{KeepKind, Outline, Surroundings, ring_contains};

/// How far around a road's surface the ground it lies on reaches, in map metres: the vertices of the cells that
/// the surface comes this close to are what the ground under the road is made of.
pub const ROAD_HOLD_M: f64 = 0.5;
/// How many cells around a rail bed, a bank, a lot or a model the user placed the ground it lies on reaches.
const HELD_CELLS: f64 = 1.5;

/// The terrain vertices that roads, rails, water, lots and models the user placed hold (design 6.8): the ground there
/// is what they lie on, an input for the buildings that their earth never changes.
///
/// A road holds the vertices of the cells its surface comes within [`ROAD_HOLD_M`] of, and no more, so that it holds
/// exactly what the ground under it is made of: one segment at a time, and the joint of every bend, whose wedge lies
/// outside both segments. A bridge deck holds the same, as a strip for a railway bridge and as a ring for a road one,
/// and a model the user placed holds the cells of its outline. That last one is how the ground of every road piece is
/// held too: the build gives the footprint of every solid object as a [`KeepKind::PlacedModel`] ring, and the strip of
/// a piece is only the straight line from its start to its end, so the outline of the piece is what holds the outside
/// of a tight curve and the arm of a junction. A rail bed and a water bank hold half their width and one and a half
/// cells around it, and a lot what is inside it and one cell around. A vertex held here must not be moved by a
/// building; a vertex without a flag counts as held ([`Ground::new`]).
#[must_use]
pub fn held_ground(map: &Heightmap, around: &Surroundings) -> Vec<bool> {
    let mut held = vec![false; map.h.len()];
    let Some(grid) = Grid::of(map) else {
        return held;
    };
    for shape in &around.kept {
        match (&shape.outline, shape.kind) {
            // a road, and the deck of a railway bridge, hold what their surface lies on: each segment, and the joint
            // of two, whose wedge lies outside both of them
            (Outline::Strip { line, half_m }, KeepKind::Road | KeepKind::Deck)
                if half_m.is_finite() =>
            {
                let reach = half_m + ROAD_HOLD_M;
                for (a, b) in pairs(line) {
                    grid.cells(&[a, b], reach, |cell| hold_corners(&mut held, cell));
                }
                for joint in joints(line) {
                    hold_near(grid, &mut held, joint, joint, reach);
                }
            }
            (Outline::Strip { line, half_m }, KeepKind::RailBed | KeepKind::WaterBank)
                if half_m.is_finite() =>
            {
                let reach = half_m + HELD_CELLS * grid.cell;
                for (a, b) in pairs(line) {
                    hold_near(grid, &mut held, a, b, reach);
                }
            }
            // the deck of a road bridge and a placed model are the ground their outline lies on
            (Outline::Ring { outer, .. }, KeepKind::Deck | KeepKind::PlacedModel) => {
                grid.cells(&hull(outer), ROAD_HOLD_M, |cell| {
                    hold_corners(&mut held, cell);
                });
            }
            (Outline::Ring { outer, .. }, KeepKind::Lot | KeepKind::WaterBank) => {
                hold_area(grid, &mut held, outer, grid.cell);
            }
            // everything else holds no terrain: also the ground in front of a door, which the earthwork of its own
            // building shapes
            _ => {}
        }
    }
    held
}

/// The points where a line bends: the joints of the segments, without its two ends.
fn joints(line: &[Point]) -> impl Iterator<Item = Point> + '_ {
    line.iter()
        .copied()
        .zip(line.iter().copied().skip(1))
        .zip(line.iter().copied().skip(2))
        .filter(|((a, b), c)| {
            // a joint where the line goes straight on is inside the two segments and needs no turn
            let (one, two) = (b.0 - a.0, b.1 - a.1);
            let (three, four) = (c.0 - b.0, c.1 - b.1);
            (one * four - two * three).abs() > 0.0
        })
        .map(|(_, b)| b)
}

/// The pairs of neighbours of a line, and the line itself for one of a single point.
fn pairs(line: &[Point]) -> Vec<(Point, Point)> {
    match line {
        [only] => vec![(*only, *only)],
        _ => line
            .iter()
            .copied()
            .zip(line.iter().copied().skip(1))
            .collect(),
    }
}

/// The corners of a cell whose south-west corner is `low`.
fn square_of(low: Point, cell: f64) -> [Point; 4] {
    [
        low,
        (low.0 + cell, low.1),
        (low.0 + cell, low.1 + cell),
        (low.0, low.1 + cell),
    ]
}

/// Holds the four corners of a cell.
fn hold_corners(held: &mut [bool], cell: [usize; 4]) {
    for v in cell {
        if let Some(f) = held.get_mut(v) {
            *f = true;
        }
    }
}

/// Holds every vertex within `reach` of the segment.
fn hold_near(grid: Grid, held: &mut [bool], a: Point, b: Point, reach: f64) {
    let (low, high) = around(&[a, b]);
    grid.vertices(
        (low.0 - reach, low.1 - reach),
        (high.0 + reach, high.1 + reach),
        |v, p| {
            if segment_distance(p, a, b) <= reach
                && let Some(f) = held.get_mut(v)
            {
                *f = true;
            }
        },
    );
}

/// Holds the vertices inside a ring and those within `reach` of one of its edges.
fn hold_area(grid: Grid, held: &mut [bool], outer: &[Point], reach: f64) {
    let (low, high) = around(outer);
    grid.vertices(
        (low.0 - reach, low.1 - reach),
        (high.0 + reach, high.1 + reach),
        |v, p| {
            let inside = ring_contains(outer, p)
                || outer
                    .iter()
                    .copied()
                    .zip(outer.iter().copied().cycle().skip(1))
                    .any(|(a, b)| segment_distance(p, a, b) <= reach);
            if inside && let Some(f) = held.get_mut(v) {
                *f = true;
            }
        },
    );
}

/// The largest change of a height between `before` and `after` over the cells that come within [`PAD_M`] of `outline`,
/// in metres: how far the ground under a building and around it was shaped. `None` where there is no grid to look at,
/// or where the two maps are not of one size.
#[must_use]
fn pad_change_m(before: &Heightmap, after: &Heightmap, outline: &[Point]) -> Option<f64> {
    let grid = Grid::of(before)?;
    if after.h.len() != before.h.len() {
        return None;
    }
    let mut worst: Option<f64> = None;
    grid.cells(outline, PAD_M, |cell| {
        for vertex in cell {
            let (Some(&was), Some(&is)) = (before.h.get(vertex), after.h.get(vertex)) else {
                continue;
            };
            let moved = (f64::from(is) - f64::from(was)).abs();
            if moved.is_finite() && worst.is_none_or(|w| moved > w) {
                worst = Some(moved);
            }
        }
    });
    worst
}

/// How far the ground under each building that stands was moved, in metres, by building id: the largest change over the
/// cells around any of its parts, a palace being one building with the worst of its parts. A building whose pad is not on
/// the grid `before` or whose maps are not of one size is not in the map.
///
/// One reading of the two terrains for both the finding of a pad at its limit ([`crate::buildings::findings`]) and the
/// count of the pads near it in the [`crate::buildings::BuildingReport`]: they ask the same question with two
/// thresholds, and must not measure twice.
#[must_use]
pub fn pads_moved(
    before: &Heightmap,
    after: &Heightmap,
    buildings: &[PlacedBuilding],
) -> BTreeMap<BuildingId, f64> {
    let mut moved: BTreeMap<BuildingId, f64> = BTreeMap::new();
    for building in buildings {
        let Some(change) = pad_change_m(before, after, &building.outline) else {
            continue;
        };
        moved
            .entry(building.id)
            .and_modify(|worst| *worst = worst.max(change))
            .or_insert(change);
    }
    moved
}

/// The most the ground under a building may be moved, in metres: more for a landmark and for a building the user put,
/// of which the ground is shaped as far as a landmark's.
#[must_use]
pub fn move_max_m(landmark: bool, by_user: bool) -> f64 {
    if landmark || by_user {
        MOVE_MAX_LANDMARK_M
    } else {
        MOVE_MAX_M
    }
}

/// How high the sea reaches, in the map's metres: the tide (`MaxTide`, 1.5) and a wave on it (`MaxWave`, 0.25) of the
/// game's `CAWorld`, which every world inherits. The game's sea lies at 0 m on all of them, whatever the map shows there.
pub const SEA_M: f64 = 1.75;
/// The steepest slope of the ground back to the terrain, rise per metre.
pub const SLOPE: f64 = 1.0 / 1.5;
/// How far from the pad the ground may be shaped, in map metres. The slope back to the terrain rises or falls by
/// [`SLOPE`]; beside a natural slope of about 1:1.5 it never meets the terrain and would run to the end of the hill.
pub const SLOPE_REACH_M: f64 = 40.0;
/// How far around a building the ground keeps its bounds, in metres.
pub const PAD_M: f64 = 1.5;
/// The most free ground is cut or filled for a house, in metres.
pub const MOVE_MAX_M: f64 = 2.5;
/// And for a landmark.
pub const MOVE_MAX_LANDMARK_M: f64 = 4.0;

/// The most the ground may stand over the zero.
const UP_M: f64 = 0.3;
/// How far the floor stays over the ground, and in a barn, a shed and the like.
const CLEAR_M: f64 = 0.2;
const CLEAR_LOW_M: f64 = 0.02;
/// How far the foundation reaches into the ground.
const INTO_GROUND_M: f64 = 0.2;
/// The highest step at a door.
pub(super) const STEP_M: f64 = 0.4;
/// The least room between the bounds on flat ground.
const ROOM_M: f64 = 0.1;
/// An entrance with a sill over this is on an upper floor.
const UPPER_SILL_M: f64 = 2.0;
/// How far in front of an entrance the ground is looked at.
const FRONT_M: f64 = 2.0;
/// The distance of the samples of the mean ground.
const SAMPLE_M: f64 = 0.5;
/// A side of a building longer than this is no building.
const SIDE_MAX_M: f64 = 1000.0;
/// Zeros whose largest changes of a height differ by less than this are as good as each other.
const SAME_EARTH_M: f64 = 0.01;
/// Heights and ranges closer than this are the same.
const SAME_M: f64 = 1e-3;
/// How far the ground may be beyond a bound before [`check`] calls it a fault, and the widest gap under a foundation
/// that is no fault either.
pub(super) const TOLERANCE_M: f64 = 0.05;

/// One model of a building where it stands. A house is one, a palace several.
#[derive(Debug, Clone, Copy)]
pub struct Placed<'a> {
    /// The model.
    pub model: &'a BuildingModel,
    /// Where the model's zero is on the map.
    pub at: Point,
    /// The turn of the model in radians, clockwise from north: with 0 its x axis points east and its z axis north.
    pub yaw: f64,
}

/// The height found for a building.
#[derive(Debug, Clone, PartialEq)]
pub struct Seat {
    /// The height of the models' zero.
    pub zero_m: f64,
    /// Whether the terrain is changed for it.
    pub shaped: bool,
    /// The highest step left at an entrance without stairs: from the lowest ground in front up to the sill.
    pub step_m: f64,
    /// The widest gap between a foundation and the ground under it. 0 where every foundation reaches the ground.
    /// Over 0 only under a foundation too shallow for its floor, and for a user's building on ground that is not
    /// shaped, where [`check`] may find [`GroundFault::Hanging`].
    pub gap_m: f64,
    /// The ranges it asks for: vertex, lowest and highest.
    ranges: Vec<(usize, f32, f32)>,
}

/// Why a building has no height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoHeight {
    /// Held ground or a neighbour is in the way; also off the map or no data.
    Fixed,
    /// Free ground would be cut or filled too much.
    TooMuchEarth,
    /// The sea reaches the ground there ([`SEA_M`]).
    Sea,
}

/// What is wrong with a building on the finished terrain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GroundFault {
    /// The ground stands above the floor.
    Buried {
        /// By how much.
        over_m: f64,
    },
    /// The foundation is in the air. A shallow foundation under a low floor may be up to `0.1 - up - depth` over
    /// the ground without this: the floor wins there ([`Seat::gap_m`] tells it).
    Hanging {
        /// The widest gap.
        gap_m: f64,
    },
    /// Off the map or no data.
    NoData,
}

/// What shaping the ground for the buildings moved.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EarthReport {
    /// Buildings the ground was changed for.
    pub pads: usize,
    /// Earth taken away, in cubic metres of the map.
    pub cut_m3: f64,
    /// Earth brought.
    pub fill_m3: f64,
    /// The largest change of a height.
    pub worst_m: f64,
}

/// The ground while buildings are placed: for each vertex the heights it may still take.
#[derive(Debug, Clone)]
pub struct Ground<'a> {
    base: &'a Heightmap,
    lo: Vec<f32>,
    hi: Vec<f32>,
    /// The height every vertex has now ([`Ground::now`]): `base` held into `lo`..`hi`, in the order of
    /// [`Heightmap::h`]. Kept, as it is read again and again, and brought up to date by [`Ground::take`].
    height: Vec<f64>,
    shaped: usize,
}

/// Where the zero of a part may lie over the ground.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    up: f64,
    down: f64,
}

/// The ground in front of an entrance.
struct Front {
    polygon: Vec<Point>,
    down: f64,
    sill: f64,
    stairs: bool,
}

/// One part on the map.
struct Shape {
    outline: Vec<Point>,
    fronts: Vec<Front>,
    bounds: Bounds,
    /// How far the foundation reaches below the zero.
    depth_m: f64,
    /// The floor, or what counts for it.
    floor_m: f64,
}

/// Whether an entrance is on the ground floor.
fn low(entrance: &Entrance) -> bool {
    entrance.sill <= UPPER_SILL_M
}

impl Shape {
    /// None for a part whose values are no numbers or too large.
    fn of(part: &Placed) -> Option<Shape> {
        let shape = &part.model.shape;
        let (sin, cos) = part.yaw.sin_cos();
        let place = |(x, z): Point| (part.at.0 + x * cos + z * sin, part.at.1 + z * cos - x * sin);
        let turn = |(x, z): Point| (x * cos + z * sin, z * cos - x * sin);
        let corners = shape.rect.corners();
        let local = if shape.outline.len() < 3 {
            &corners[..]
        } else {
            &shape.outline[..]
        };
        let outline: Vec<Point> = local.iter().map(|&p| place(p)).collect();
        let lowest_sill = shape
            .entrances
            .iter()
            .filter(|e| low(e) && e.sill.is_finite())
            .map(|e| e.sill)
            .min_by(f64::total_cmp);
        let floor = shape.floor.filter(|f| f.is_finite()).or(lowest_sill);
        let clear = match part.model.category {
            Category::Barn
            | Category::Stable
            | Category::Garage
            | Category::Shed
            | Category::Workshop
            | Category::Warehouse
            | Category::Industrial => CLEAR_LOW_M,
            _ => CLEAR_M,
        };
        let up = floor.map_or(UP_M, |f| UP_M.min(f - clear));
        let depth = if shape.depth.is_finite() {
            shape.depth.max(0.0)
        } else {
            0.0
        };
        let foundation = if depth < INTO_GROUND_M {
            0.0
        } else {
            depth - INTO_GROUND_M
        };
        let bounds = Bounds {
            up,
            down: foundation.max(ROOM_M - up),
        };
        let fronts = shape
            .entrances
            .iter()
            .filter(|e| low(e) && e.sill.is_finite())
            .map(|e| {
                let at = place(e.at);
                let out = turn(e.dir);
                let length = out.0.hypot(out.1);
                let (ex, ey) = (out.0 / length, out.1 / length);
                let half = (e.width / 2.0).max(0.05);
                let (sx, sy) = (-ey * half, ex * half);
                let far = (at.0 + ex * FRONT_M, at.1 + ey * FRONT_M);
                let down = if e.stairs {
                    bounds.down
                } else {
                    bounds.down.min((STEP_M - e.sill).max(ROOM_M - up))
                };
                Front {
                    polygon: vec![
                        (at.0 - sx, at.1 - sy),
                        (far.0 - sx, far.1 - sy),
                        (far.0 + sx, far.1 + sy),
                        (at.0 + sx, at.1 + sy),
                    ],
                    down,
                    sill: e.sill,
                    stairs: e.stairs,
                }
            })
            .filter(|front| sound(&front.polygon))
            .collect();
        sound(&outline).then_some(Shape {
            outline,
            fronts,
            bounds,
            depth_m: depth,
            floor_m: floor.unwrap_or(UP_M),
        })
    }
}

/// Whether the points are numbers, not too far out and not too far apart.
fn sound(polygon: &[Point]) -> bool {
    let (min, max) = around(polygon);
    polygon
        .iter()
        .all(|p| p.0.abs() <= LIMIT && p.1.abs() <= LIMIT)
        && max.0 - min.0 <= SIDE_MAX_M
        && max.1 - min.1 <= SIDE_MAX_M
}

/// The corners of the box around the points.
fn around(points: &[Point]) -> (Point, Point) {
    points.iter().fold(
        (
            (f64::INFINITY, f64::INFINITY),
            (f64::NEG_INFINITY, f64::NEG_INFINITY),
        ),
        |(min, max), p| {
            (
                (min.0.min(p.0), min.1.min(p.1)),
                (max.0.max(p.0), max.1.max(p.1)),
            )
        },
    )
}

fn edges(polygon: &[Point]) -> impl Iterator<Item = (Point, Point)> {
    let last = polygon.last().copied().zip(polygon.first().copied());
    polygon
        .iter()
        .copied()
        .zip(polygon.iter().copied().skip(1))
        .chain(last)
}

/// Whether `p` is inside or on a convex polygon, whichever way it goes round.
fn inside(polygon: &[Point], p: Point) -> bool {
    let (mut left, mut right) = (false, false);
    for (a, b) in edges(polygon) {
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        left |= cross > 1e-9;
        right |= cross < -1e-9;
    }
    !(left && right)
}

/// The distance of `p` from a convex polygon, 0 inside.
fn distance(polygon: &[Point], p: Point) -> f64 {
    if polygon.len() > 2 && inside(polygon, p) {
        return 0.0;
    }
    edges(polygon)
        .map(|(a, b)| segment_distance(p, a, b))
        .fold(f64::INFINITY, f64::min)
}

/// The part of a convex polygon where `side` is not negative.
fn cut_off(polygon: &[Point], side: impl Fn(Point) -> f64) -> Vec<Point> {
    let mut out = Vec::with_capacity(polygon.len() + 4);
    for (a, b) in edges(polygon) {
        let (from, to) = (side(a), side(b));
        if from >= 0.0 {
            out.push(a);
        }
        if (from >= 0.0) != (to >= 0.0) {
            let t = from / (from - to);
            if t.is_finite() {
                out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        }
    }
    out
}

/// The part of a convex polygon inside the cell whose south-west corner is `low` and whose side is `cell`.
fn in_cell(polygon: &[Point], low: Point, cell: f64) -> Vec<Point> {
    let mut out = cut_off(polygon, |p| p.0 - low.0);
    out = cut_off(&out, |p| low.0 + cell - p.0);
    out = cut_off(&out, |p| p.1 - low.1);
    cut_off(&out, |p| low.1 + cell - p.1)
}

/// The grid of a heightmap: its vertices and cells.
#[derive(Clone, Copy)]
struct Grid {
    size: usize,
    cell: f64,
}

/// The index of the grid line below `v`, held into the given range.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is held between 0 and the last index"
)]
fn index(v: f64, last: usize) -> usize {
    let last_f = f64::from(u32::try_from(last).unwrap_or(u32::MAX));
    v.floor().clamp(0.0, last_f) as usize
}

fn float(i: usize) -> f64 {
    f64::from(u32::try_from(i).unwrap_or(u32::MAX))
}

/// Queues the eight neighbours of a vertex that were not queued before.
fn around_vertex(grid: Grid, v: usize, queue: &mut VecDeque<usize>, waiting: &mut BTreeSet<usize>) {
    let (col, row) = (v % grid.size, v / grid.size);
    for r in row.saturating_sub(1)..=(row + 1).min(grid.size - 1) {
        for c in col.saturating_sub(1)..=(col + 1).min(grid.size - 1) {
            let next = r * grid.size + c;
            if waiting.insert(next) {
                queue.push_back(next);
            }
        }
    }
}

impl Grid {
    /// None without a cell, or when the heights do not fit the size.
    fn of(hm: &Heightmap) -> Option<Grid> {
        let size = usize::try_from(hm.size).ok()?;
        let cell = f64::from(hm.cell_m);
        (size >= 2 && hm.h.len() == size.checked_mul(size)? && cell.is_finite() && cell > 0.0)
            .then_some(Grid { size, cell })
    }

    fn side_m(self) -> f64 {
        float(self.size - 1) * self.cell
    }

    fn on_map(self, polygon: &[Point]) -> bool {
        let (min, max) = around(polygon);
        min.0 >= 0.0 && min.1 >= 0.0 && max.0 <= self.side_m() && max.1 <= self.side_m()
    }

    fn position(self, vertex: usize) -> Point {
        (
            float(vertex % self.size) * self.cell,
            float(vertex / self.size) * self.cell,
        )
    }

    /// The corners of a cell, from its south-west vertex.
    fn square(self, cell: [usize; 4]) -> [Point; 4] {
        // a cell always has four corners
        square_of(self.position(cell.first().copied().unwrap_or(0)), self.cell)
    }

    /// Calls `found` for every vertex of the box, with its number and its place.
    fn vertices(self, low: Point, high: Point, mut found: impl FnMut(usize, Point)) {
        let last = self.size - 1;
        let (side, cell) = (self.side_m(), self.cell);
        if high.0 < 0.0 || high.1 < 0.0 || low.0 > side || low.1 > side {
            return;
        }
        for row in index(low.1 / cell, last)..=index(high.1 / cell, last) {
            for col in index(low.0 / cell, last)..=index(high.0 / cell, last) {
                found(
                    row * self.size + col,
                    (float(col) * cell, float(row) * cell),
                );
            }
        }
    }

    /// The vertices of the cells that come within `within` of the polygon.
    fn cells(self, polygon: &[Point], within: f64, found: impl FnMut([usize; 4])) {
        self.cells_that(polygon, within, |_| true, found);
    }

    /// Those of [`Grid::cells`] for which `picked` says yes, which is asked before the polygon is looked at.
    fn cells_that(
        self,
        polygon: &[Point],
        within: f64,
        picked: impl Fn([usize; 4]) -> bool,
        mut found: impl FnMut([usize; 4]),
    ) {
        let (min, max) = around(polygon);
        let last = self.size - 2;
        let (side, cell) = (self.side_m(), self.cell);
        if max.0 + within < 0.0
            || max.1 + within < 0.0
            || min.0 - within > side
            || min.1 - within > side
        {
            return;
        }
        let reach = within + 1e-9;
        for row in index((min.1 - within) / cell, last)..=index((max.1 + within) / cell, last) {
            for col in index((min.0 - within) / cell, last)..=index((max.0 + within) / cell, last) {
                let (x, y) = (float(col) * cell, float(row) * cell);
                // the boxes are no nearer to each other than the polygons are, and the polygon is inside its box: a
                // cell the box puts further away than `within` is no cell of the polygon
                let gap = (min.0 - (x + cell))
                    .max(x - max.0)
                    .max(min.1 - (y + cell))
                    .max(y - max.1);
                if gap > reach {
                    continue;
                }
                let v = row * self.size + col;
                let corners = [v, v + 1, v + self.size, v + self.size + 1];
                let square = [(x, y), (x + cell, y), (x + cell, y + cell), (x, y + cell)];
                if picked(corners) && within_reach(polygon, &square, reach) {
                    found(corners);
                }
            }
        }
    }

    /// The points of a convex polygon where the terrain can be highest or lowest over it: its corners, where its
    /// sides cross the sides and diagonals of the cells, and the vertices inside.
    fn bends(self, polygon: &[Point]) -> Vec<Point> {
        let cell = self.cell;
        let mut found: Vec<Point> = polygon.to_vec();
        for (a, b) in edges(polygon) {
            // the lines x = k cell, y = k cell and x + y = k cell
            for (from, to) in [(a.0, b.0), (a.1, b.1), (a.0 + a.1, b.0 + b.1)] {
                let (low, high) = (from.min(to), from.max(to));
                let mut k = (low / cell).ceil();
                while k * cell <= high && high > low {
                    let t = (k * cell - from) / (to - from);
                    found.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
                    k += 1.0;
                }
            }
        }
        let (min, max) = around(polygon);
        let mut y = (min.1 / cell).ceil() * cell;
        while y <= max.1 {
            let mut x = (min.0 / cell).ceil() * cell;
            while x <= max.0 {
                if inside(polygon, (x, y)) {
                    found.push((x, y));
                }
                x += cell;
            }
            y += cell;
        }
        found
    }
}

/// Whether `p` is inside the convex polygon or within `reach` of it: [`distance`] no more than `reach`, stopped at the
/// first side that close.
fn within_polygon(polygon: &[Point], p: Point, reach: f64) -> bool {
    if polygon.len() > 2 && inside(polygon, p) {
        return true;
    }
    edges(polygon).any(|(a, b)| within_side(p, a, b, reach))
}

/// Whether `p` is no further than `reach` from the side from `a` to `b`. The square of the distance says it, without
/// the root of [`segment_distance`]: the same answer, as it is only compared with `reach` and not used as a length.
fn within_side(p: Point, a: Point, b: Point, reach: f64) -> bool {
    let way = (b.0 - a.0, b.1 - a.1);
    let to = (p.0 - a.0, p.1 - a.1);
    let square = way.0 * way.0 + way.1 * way.1;
    let at = if square > 0.0 {
        ((to.0 * way.0 + to.1 * way.1) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (to.0 - at * way.0, to.1 - at * way.1);
    dx * dx + dy * dy <= reach * reach
}

/// Whether two convex polygons overlap or come within `reach` of each other: the [`distance`] between them is no more
/// than `reach`, and the search stops as soon as one side is that close.
fn within_reach(a: &[Point], b: &[Point], reach: f64) -> bool {
    // how far apart they are across a side is never more than their distance: a side that parts them by more than
    // `reach` ends it, but for the last digits
    let surely = reach + 1e-6;
    let mut overlap = true;
    for (p, q) in edges(a).chain(edges(b)) {
        let axis = (p.1 - q.1, q.0 - p.0);
        let span = |points: &[Point]| {
            points
                .iter()
                .map(|v| v.0 * axis.0 + v.1 * axis.1)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                    (lo.min(d), hi.max(d))
                })
        };
        let (one, other) = (span(a), span(b));
        let apart = (one.0 - other.1).max(other.0 - one.1);
        if apart > 0.0 {
            if apart * apart > surely * surely * (axis.0 * axis.0 + axis.1 * axis.1) {
                return false;
            }
            overlap = false;
        }
    }
    overlap
        || a.iter().any(|&p| within_polygon(b, p, reach))
        || b.iter().any(|&q| within_polygon(a, q, reach))
}

/// Points inside the polygon, about [`SAMPLE_M`] apart, for the mean.
fn spread(polygon: &[Point], mut found: impl FnMut(Point)) {
    let (min, max) = around(polygon);
    let mut any = false;
    let mut y = min.1 + SAMPLE_M / 2.0;
    while y < max.1 {
        let mut x = min.0 + SAMPLE_M / 2.0;
        while x < max.0 {
            if inside(polygon, (x, y)) {
                any = true;
                found((x, y));
            }
            x += SAMPLE_M;
        }
        y += SAMPLE_M;
    }
    if !any {
        for &p in polygon {
            found(p);
        }
    }
}

/// The height the game reads at `p`, with `height` for that of a vertex.
fn read(hm: &Heightmap, p: Point, height: &impl Fn(usize) -> f64) -> f64 {
    hm.game_triangle(p.0, p.1).map_or(f64::NAN, |triangle| {
        triangle
            .iter()
            .filter(|(_, weight)| *weight != 0.0)
            .map(|&(v, weight)| weight * height(v))
            .sum()
    })
}

/// The lowest and highest ground over a polygon; NaN where there is no data.
fn extremes(
    grid: Grid,
    hm: &Heightmap,
    polygon: &[Point],
    height: &impl Fn(usize) -> f64,
) -> (f64, f64) {
    grid.bends(polygon)
        .into_iter()
        .map(|p| read(hm, p, height))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), h| {
            if h.is_nan() {
                (f64::NAN, f64::NAN)
            } else if low.is_nan() {
                (low, high)
            } else {
                (low.min(h), high.max(h))
            }
        })
}

/// A vertex of the pad or the slope while a building is tried.
#[derive(Debug, Clone, Copy)]
struct Want {
    /// The lowest height the vertex may have, over the zero: `-down - SLOPE e`.
    under: f64,
    /// The highest: `up + SLOPE e`.
    over: f64,
}

/// What the vertices seen so far ask of the zero `z`. A vertex that has to lie between `z - d` and `z + u` is moved
/// from where it is now by `max(z - (now + d), (now - u) - z)`, at least 0. So the largest move of all is made of
/// the same two terms, and convex in `z`. How far a vertex may go from the terrain is a range of `z` as well.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Limits {
    /// The zeros that held ground and neighbours leave.
    held: (f64, f64),
    /// The zeros that move no vertex too far.
    earth: (f64, f64),
    /// The smallest `now + d`.
    cut: f64,
    /// The largest `now - u`.
    fill: f64,
}

impl Limits {
    fn new() -> Limits {
        Limits {
            held: (f64::NEG_INFINITY, f64::INFINITY),
            earth: (f64::NEG_INFINITY, f64::INFINITY),
            cut: f64::INFINITY,
            fill: f64::NEG_INFINITY,
        }
    }

    /// Takes in a vertex at height `now` that may be between `lo` and `hi`, wants `want`, and may end up between
    /// `bottom` and `top`.
    fn add(&mut self, now: f64, (lo, hi): (f64, f64), want: Want, (bottom, top): (f64, f64)) {
        self.held = (
            self.held.0.max(lo - want.over),
            self.held.1.min(hi - want.under),
        );
        self.earth = (
            self.earth.0.max(bottom - want.over),
            self.earth.1.min(top - want.under),
        );
        self.cut = self.cut.min(now - want.under);
        self.fill = self.fill.max(now - want.over);
    }

    fn largest(&self, z: f64) -> f64 {
        (z - self.cut).max(self.fill - z).max(0.0)
    }

    /// Takes in a cell whose ground cannot change: the lowest and highest of it under the building hold the zero.
    fn seal(&mut self, sealed: Sealed, up: f64) {
        self.held = (
            self.held.0.max(sealed.highest - up),
            self.held.1.min(sealed.lowest + sealed.down),
        );
    }

    /// The zeros there are.
    fn zeros(&self) -> Result<(f64, f64), NoHeight> {
        if self.held.0 > self.held.1 + SAME_M {
            return Err(NoHeight::Fixed);
        }
        let low = self.held.0.max(self.earth.0);
        let high = self.held.1.max(self.held.0).min(self.earth.1);
        if low > high + SAME_M {
            return Err(NoHeight::TooMuchEarth);
        }
        Ok((low, high.max(low)))
    }

    /// The zero with the smallest largest move; of those within [`SAME_EARTH_M`] of it the nearest to `mean`.
    fn best(&self, mean: f64) -> Result<f64, NoHeight> {
        let (low, high) = self.zeros()?;
        let middle = f64::midpoint(self.cut, self.fill).max(low).min(high);
        let allowed = self.largest(middle) + SAME_EARTH_M;
        Ok(mean
            .max((self.fill - allowed).max(low))
            .min((self.cut + allowed).min(high)))
    }
}

/// The vertices a zero changes or looks at: their range and new height.
struct Spread {
    seen: BTreeMap<usize, (f64, f64, f64)>,
    changed: bool,
}

/// What a part asks of the vertices around it.
struct Pad {
    /// The vertices that keep the bounds at `e = 0`, with how far down each may be.
    flat: BTreeMap<usize, f64>,
    /// The hull around the pad, from which the slope back to the terrain starts.
    rim: Vec<Point>,
    /// The hull around the ground the building stands on, from which the slope beside it starts.
    core: Vec<Point>,
    /// The cells whose ground cannot change: their ground under the building holds the zero.
    sealed: Vec<Sealed>,
    /// The corners of those cells that no cell with ground which may change touches.
    quiet: BTreeSet<usize>,
}

/// The ground in a cell that cannot change, under the part of the building in it.
#[derive(Debug, Clone, Copy)]
struct Sealed {
    /// The lowest ground there.
    lowest: f64,
    /// The highest.
    highest: f64,
    /// How far down the zero may be below the lowest.
    down: f64,
}

/// The cells the ground around a part may have to change in, with how far down their vertices may be.
fn pad_cells(grid: Grid, shape: &Shape) -> BTreeMap<[usize; 4], f64> {
    let down = shape.bounds.down;
    let mut cells: BTreeMap<[usize; 4], f64> = BTreeMap::new();
    grid.cells(&shape.outline, PAD_M, |c| {
        cells
            .entry(c)
            .and_modify(|d| *d = d.min(down))
            .or_insert(down);
    });
    for front in &shape.fronts {
        grid.cells(&front.polygon, 0.0, |c| {
            cells
                .entry(c)
                .and_modify(|d| *d = d.min(front.down))
                .or_insert(front.down);
        });
    }
    cells
}

/// The cells a part stands on: those its outline and the ground in front of its entrances touch.
fn on_ground(grid: Grid, shape: &Shape) -> BTreeSet<[usize; 4]> {
    let mut on: BTreeSet<[usize; 4]> = BTreeSet::new();
    grid.cells(&shape.outline, 0.0, |c| {
        on.insert(c);
    });
    for front in &shape.fronts {
        grid.cells(&front.polygon, 0.0, |c| {
            on.insert(c);
        });
    }
    on
}

/// The corners of the cells, for a hull.
fn corners_of(grid: Grid, cells: &BTreeSet<[usize; 4]>) -> Vec<Point> {
    cells
        .iter()
        .flat_map(|c| c.iter().map(|&v| grid.position(v)))
        .collect()
}

impl Pad {
    /// The bounds of a vertex, without the zero. `held`: the vertex may take only the height it has, so a cell beside
    /// the building measures the slope from the ground the building stands on, and not from the pad.
    fn want(&self, grid: Grid, shape: &Shape, v: usize, held: bool) -> Want {
        let (down, out) = match self.flat.get(&v) {
            Some(&down) => (down, 0.0),
            None => (
                shape.bounds.down,
                SLOPE * distance(if held { &self.core } else { &self.rim }, grid.position(v)),
            ),
        };
        Want {
            under: -down - out,
            over: shape.bounds.up + out,
        }
    }
}

/// The widest gap under a foundation over the given ground.
fn gap(
    grid: Grid,
    hm: &Heightmap,
    shapes: &[Shape],
    zero: f64,
    height: &impl Fn(usize) -> f64,
) -> f64 {
    shapes
        .iter()
        .map(|s| zero - s.depth_m - extremes(grid, hm, &s.outline, height).0)
        .fold(0.0, f64::max)
}

/// The highest entrance step over the given ground.
fn step(
    grid: Grid,
    hm: &Heightmap,
    shapes: &[Shape],
    zero: f64,
    height: &impl Fn(usize) -> f64,
) -> f64 {
    shapes
        .iter()
        .flat_map(|s| &s.fronts)
        .filter(|f| !f.stairs)
        .map(|f| zero + f.sill - extremes(grid, hm, &f.polygon, height).0)
        .fold(0.0, f64::max)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "heights are far inside the f32 range"
)]
fn narrow(v: f64) -> f32 {
    v as f32
}

impl<'a> Ground<'a> {
    /// The ground of `base`. `fixed`: one flag per vertex, in the order of [`Heightmap::h`]: road, rail, water, lot,
    /// or shaped by the user; a vertex without a flag counts as fixed.
    #[must_use]
    pub fn new(base: &'a Heightmap, fixed: &[bool]) -> Ground<'a> {
        let (lo, hi) = base
            .h
            .iter()
            .enumerate()
            .map(|(i, &h)| {
                if fixed.get(i).copied().unwrap_or(true) {
                    (h, h)
                } else {
                    (f32::NEG_INFINITY, f32::INFINITY)
                }
            })
            .unzip();
        // the heights are the ranges as they are now, which `held_height` reads: fill them in one pass over them
        let mut ground = Ground {
            base,
            lo,
            hi,
            height: Vec::new(),
            shaped: 0,
        };
        ground.height = (0..ground.base.h.len())
            .map(|v| ground.held_height(v))
            .collect();
        ground
    }

    /// The height `v` has now, read from the terrain and the ranges as they are.
    fn held_height(&self, v: usize) -> f64 {
        let h = self.base_at(v);
        if h.is_finite() {
            let (lo, hi) = self.range(v);
            h.max(lo).min(hi)
        } else {
            h
        }
    }

    fn base_at(&self, v: usize) -> f64 {
        self.base.h.get(v).map_or(f64::NAN, |&h| f64::from(h))
    }

    /// The heights a vertex may still take.
    fn range(&self, v: usize) -> (f64, f64) {
        (
            self.lo.get(v).map_or(f64::NEG_INFINITY, |&h| f64::from(h)),
            self.hi.get(v).map_or(f64::INFINITY, |&h| f64::from(h)),
        )
    }

    /// The height a vertex has now.
    fn now(&self, v: usize) -> f64 {
        self.height.get(v).copied().unwrap_or(f64::NAN)
    }

    /// Whether a vertex is held: road, rail, water, lot, or taken by a neighbour.
    fn held(&self, v: usize) -> bool {
        let (lo, hi) = self.range(v);
        lo.is_finite() || hi.is_finite()
    }

    /// Whether a vertex may take one height only, so that the ground in its cell cannot change.
    fn still(&self, v: usize) -> bool {
        let (lo, hi) = self.range(v);
        lo.is_finite() && hi - lo <= SAME_M
    }

    /// The parts on the map. The floor wins also across them: none asks for ground nearer to the zero than the
    /// part that lets it stand lowest.
    fn shapes(parts: &[Placed]) -> Option<Vec<Shape>> {
        let mut shapes = parts
            .iter()
            .map(Shape::of)
            .collect::<Option<Vec<_>>>()
            .filter(|s| !s.is_empty())?;
        let up = shapes
            .iter()
            .map(|s| s.bounds.up)
            .fold(f64::INFINITY, f64::min);
        for shape in &mut shapes {
            shape.bounds.down = shape.bounds.down.max(ROOM_M - up);
            for front in &mut shape.fronts {
                front.down = front.down.max(ROOM_M - up);
            }
        }
        Some(shapes)
    }

    /// What a part asks of the ground around it (see the module).
    fn pad(&self, grid: Grid, shape: &Shape) -> Pad {
        let cells = pad_cells(grid, shape);
        let corners: Vec<Point> = cells
            .keys()
            .flat_map(|c| c.iter().map(|&v| grid.position(v)))
            .collect();
        let rim = hull(&corners);
        // free ground all around: the pad is every corner of every cell, and the cells ask nothing more
        if !cells.keys().flatten().any(|&v| self.held(v)) {
            return Pad {
                flat: self.pad_flat(&cells, &BTreeSet::new(), &BTreeSet::new()),
                rim: rim.clone(),
                core: rim,
                sealed: Vec::new(),
                quiet: BTreeSet::new(),
            };
        }
        let on = on_ground(grid, shape);
        // the cells the building stands on whose ground cannot change, and the corners of those that a cell with
        // ground which may change touches
        let sealed_cells: BTreeSet<[usize; 4]> = cells
            .iter()
            .filter(|(c, _)| on.contains(*c) && c.iter().all(|&v| self.still(v)))
            .map(|(&c, _)| c)
            .collect();
        let mut mixed: BTreeSet<usize> = BTreeSet::new();
        for &c in on.difference(&sealed_cells) {
            mixed.extend(c);
        }
        let mut quiet: BTreeSet<usize> = BTreeSet::new();
        for &c in &sealed_cells {
            for v in c {
                if self.held(v) && !mixed.contains(&v) {
                    quiet.insert(v);
                }
            }
        }
        Pad {
            flat: self.pad_flat(&cells, &on, &sealed_cells),
            rim,
            core: hull(&corners_of(grid, &on)),
            sealed: self.sealed(grid, shape, &sealed_cells, &on),
            quiet,
        }
    }

    /// The ground in the cells the building stands on whose ground cannot change.
    fn sealed(
        &self,
        grid: Grid,
        shape: &Shape,
        sealed_cells: &BTreeSet<[usize; 4]>,
        on: &BTreeSet<[usize; 4]>,
    ) -> Vec<Sealed> {
        let mut sealed: Vec<Sealed> = Vec::new();
        for &c in sealed_cells {
            let low = grid.position(c.first().copied().unwrap_or(0));
            let square = grid.square(c);
            let mut parts: Vec<(&[Point], f64)> = Vec::new();
            if on.contains(&c) && within_reach(&shape.outline, &square, 1e-9) {
                parts.push((&shape.outline, shape.bounds.down));
            }
            for front in &shape.fronts {
                if within_reach(&front.polygon, &square, 1e-9) {
                    parts.push((&front.polygon, front.down));
                }
            }
            for (polygon, down) in parts {
                let inside = in_cell(polygon, low, grid.cell);
                let (lowest, highest) = extremes(grid, self.base, &inside, &|v| self.now(v));
                if lowest.is_finite() && highest.is_finite() {
                    sealed.push(Sealed {
                        lowest,
                        highest,
                        down,
                    });
                }
            }
        }
        sealed
    }

    /// The vertices that keep the bounds at `e = 0`, with how far down each may be: every free one of a cell within
    /// the pad's reach, and every one of a cell the building stands on whose ground may change. A held corner of a
    /// cell whose ground cannot change is left out, and so is a held one beside the building.
    fn pad_flat(
        &self,
        cells: &BTreeMap<[usize; 4], f64>,
        on: &BTreeSet<[usize; 4]>,
        sealed: &BTreeSet<[usize; 4]>,
    ) -> BTreeMap<usize, f64> {
        let mut flat: BTreeMap<usize, f64> = BTreeMap::new();
        for (&c, &down) in cells {
            if sealed.contains(&c) {
                continue;
            }
            let touched = on.contains(&c);
            for v in c {
                if !touched && self.held(v) {
                    continue;
                }
                flat.entry(v)
                    .and_modify(|d: &mut f64| *d = d.min(down))
                    .or_insert(down);
            }
        }
        flat
    }

    /// The height for the parts of one building, and the ground it asks for.
    ///
    /// # Errors
    ///
    /// [`NoHeight`] when held ground or a neighbour is in the way, or a free vertex would end further than
    /// `max_move_m` from the terrain (where a neighbour has already taken it further: further still) or further than
    /// [`SLOPE_REACH_M`] from the pad would change. [`NoHeight::Sea`] where the sea reaches the ground under it.
    pub fn seat(&self, parts: &[Placed], max_move_m: f64) -> Result<Seat, NoHeight> {
        let seat = self.seat_with(parts, max_move_m, true)?;
        if self.in_the_sea(parts) {
            return Err(NoHeight::Sea);
        }
        Ok(seat)
    }

    /// Whether the sea reaches the ground under one of the parts, by [`SEA_M`].
    fn in_the_sea(&self, parts: &[Placed]) -> bool {
        let (Some(grid), Some(shapes)) = (Grid::of(self.base), Self::shapes(parts)) else {
            return false;
        };
        let now = |v| self.now(v);
        shapes
            .iter()
            .any(|shape| extremes(grid, self.base, &shape.outline, &now).0 < SEA_M)
    }

    /// [`Ground::seat`] without the early refusal of the ground that cannot change: the way it was before it, for the
    /// tests that hold the two against each other.
    #[cfg(test)]
    fn seat_late(&self, parts: &[Placed], max_move_m: f64) -> Result<Seat, NoHeight> {
        self.seat_with(parts, max_move_m, false)
    }

    /// The height for the parts of one building; with `early`, the ground that cannot change refuses before the mean and
    /// the pads are worked out, and a slope too steep before the pads, which is the same answer as refusing after them.
    /// Where both reasons hold, which of them is given may differ.
    fn seat_with(&self, parts: &[Placed], max_move_m: f64, early: bool) -> Result<Seat, NoHeight> {
        let grid = Grid::of(self.base).ok_or(NoHeight::Fixed)?;
        let shapes = Self::shapes(parts).ok_or(NoHeight::Fixed)?;
        if !shapes.iter().all(|s| grid.on_map(&s.outline)) {
            return Err(NoHeight::Fixed);
        }
        if early && self.sealed_range(grid, &shapes).is_none() {
            return Err(NoHeight::Fixed);
        }
        let now = |v| self.now(v);
        // the zero the ground under the building leaves room for, and its mean
        let (mut from, mut to) = (f64::NEG_INFINITY, f64::INFINITY);
        for shape in &shapes {
            let (low, high) = extremes(grid, self.base, &shape.outline, &now);
            if !low.is_finite() || !high.is_finite() {
                return Err(NoHeight::Fixed);
            }
            from = from.max(high - shape.bounds.up);
            to = to.min(low + shape.bounds.down);
            for front in &shape.fronts {
                let (low, _) = extremes(grid, self.base, &front.polygon, &now);
                // no data in front of a door says nothing
                if low.is_finite() {
                    to = to.min(low + front.down);
                }
            }
        }
        let as_it_is = from <= to + SAME_M;
        if early && !as_it_is && self.too_steep(grid, &shapes, max_move_m) {
            return Err(NoHeight::TooMuchEarth);
        }
        let (mut sum, mut samples) = (0.0, 0.0);
        for shape in &shapes {
            spread(&shape.outline, |p| {
                sum += read(self.base, p, &now);
                samples += 1.0;
            });
        }
        let mean = sum / samples;
        if as_it_is {
            let zero = mean.max(from).min(to.max(from));
            return Ok(Seat {
                zero_m: zero,
                shaped: false,
                gap_m: gap(grid, self.base, &shapes, zero, &now),
                step_m: step(grid, self.base, &shapes, zero, &now),
                ranges: self.kept(grid, &shapes, zero),
            });
        }
        self.shape(grid, &shapes, mean, max_move_m)
    }

    /// Whether the free ground at the corners of the parts alone, a little way out, lies too far apart for one zero with
    /// earth moved by at most `max_move_m`. These vertices are a part of the pad that [`Ground::shape`] works out, with
    /// bounds no tighter than it has for them, so it would refuse the building too; this is much cheaper, and most places
    /// on a slope are refused here.
    fn too_steep(&self, grid: Grid, shapes: &[Shape], max_move_m: f64) -> bool {
        // inside the reach of the pad, so that the cell there is one of it
        let out_m = 0.9 * PAD_M;
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        for shape in shapes {
            let (min, max) = around(&shape.outline);
            let centre = (f64::midpoint(min.0, max.0), f64::midpoint(min.1, max.1));
            for &corner in &shape.outline {
                let way = (corner.0 - centre.0, corner.1 - centre.1);
                let far = way.0.hypot(way.1);
                let k = if far > 0.0 { out_m / far } else { 0.0 };
                let (x, y) = (corner.0 + way.0 * k, corner.1 + way.1 * k);
                let (col, row) = (
                    index(x / grid.cell, grid.size - 2),
                    index(y / grid.cell, grid.size - 2),
                );
                let v = row * grid.size + col;
                for v in [v, v + 1, v + grid.size, v + grid.size + 1] {
                    if self.held(v) || !self.base_at(v).is_finite() {
                        continue;
                    }
                    let (bottom, top) = self.reach(v, max_move_m);
                    low = low.max(bottom - shape.bounds.up);
                    high = high.min(top + shape.bounds.down);
                }
            }
        }
        low > high + SAME_M
    }

    /// The range the zero may take from the ground that cannot change alone: the cells under the parts whose every corner
    /// is held to one height. `None` when that ground alone leaves no zero, which no mean and no pad can undo — the cells
    /// are a part of what [`Ground::shape`] takes in, so the range is no wider than the one it ends with.
    fn sealed_range(&self, grid: Grid, shapes: &[Shape]) -> Option<(f64, f64)> {
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        for shape in shapes {
            let still = |cell: [usize; 4]| cell.iter().all(|&v| self.still(v));
            grid.cells_that(&shape.outline, 0.0, still, |cell| {
                let corner = grid.position(cell.first().copied().unwrap_or(0));
                let inside = in_cell(&shape.outline, corner, grid.cell);
                let (lowest, highest) = extremes(grid, self.base, &inside, &|v| self.now(v));
                if !lowest.is_finite() || !highest.is_finite() {
                    return;
                }
                low = low.max(highest - shape.bounds.up);
                high = high.min(lowest + shape.bounds.down);
            });
        }
        (low <= high + SAME_M).then_some((low, high))
    }

    /// The ranges of a building that leaves the ground as it is: each cell it stands on stays within the bounds, or,
    /// where a corner of it is beyond them, as it is.
    fn kept(&self, grid: Grid, shapes: &[Shape], zero: f64) -> Vec<(usize, f32, f32)> {
        let mut ranges: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
        for shape in shapes {
            let (up, down) = (shape.bounds.up, shape.bounds.down);
            let mut keep = |cell: [usize; 4], down: f64| {
                let (lo, hi) = (zero - down - SAME_M, zero + up + SAME_M);
                let within = cell.iter().all(|&v| (lo..=hi).contains(&self.now(v)));
                for v in cell {
                    let now = self.now(v);
                    if !now.is_finite() {
                        continue;
                    }
                    let (lo, hi) = if within { (lo, hi) } else { (now, now) };
                    let range = ranges.entry(v).or_insert((lo, hi));
                    *range = (range.0.max(lo), range.1.min(hi));
                }
            };
            grid.cells(&shape.outline, 0.0, |c| keep(c, down));
            for front in &shape.fronts {
                grid.cells(&front.polygon, 0.0, |c| keep(c, front.down));
            }
        }
        ranges
            .into_iter()
            .map(|(v, (lo, hi))| (v, narrow(lo), narrow(hi)))
            .collect()
    }

    /// Steps 2 and 3: the zero from the ranges of the pad, then the ground.
    fn shape(
        &self,
        grid: Grid,
        shapes: &[Shape],
        mean: f64,
        max_move_m: f64,
    ) -> Result<Seat, NoHeight> {
        let pads: Vec<Pad> = shapes.iter().map(|s| self.pad(grid, s)).collect();
        let want = |v: usize| {
            let held = self.held(v);
            shapes.iter().zip(&pads).fold(
                Want {
                    under: f64::NEG_INFINITY,
                    over: f64::INFINITY,
                },
                |all, (shape, pad)| {
                    let one = pad.want(grid, shape, v, held);
                    Want {
                        under: all.under.max(one.under),
                        over: all.over.min(one.over),
                    }
                },
            )
        };
        let flat: BTreeMap<usize, Want> = pads
            .iter()
            .flat_map(|pad| pad.flat.keys())
            .map(|&v| (v, want(v)))
            .collect();
        // the corners of cells that cannot change say nothing of the zero; the ground in those cells holds it
        let quiet: BTreeSet<usize> = pads
            .iter()
            .flat_map(|pad| pad.quiet.iter().copied())
            .filter(|v| !flat.contains_key(v))
            .collect();
        // further out than this the ground stays as it is
        let beyond = |v: usize| {
            !flat.contains_key(&v)
                && pads
                    .iter()
                    .all(|pad| distance(&pad.rim, grid.position(v)) > SLOPE_REACH_M)
        };
        let mut limits = Limits::new();
        for (shape, pad) in shapes.iter().zip(&pads) {
            for &sealed in &pad.sealed {
                limits.seal(sealed, shape.bounds.up);
            }
        }
        for (&v, &w) in &flat {
            if !self.base_at(v).is_finite() {
                return Err(NoHeight::Fixed);
            }
            limits.add(self.now(v), self.range(v), w, self.reach(v, max_move_m));
        }
        // the slope reaches further or less far with another zero, and what it meets counts too: look again until
        // nothing new is asked
        let mut zero = limits.best(mean)?;
        let spread = loop {
            let before = limits;
            let spread = self.spread(
                grid,
                &flat,
                &want,
                &beyond,
                &quiet,
                zero,
                &mut limits,
                max_move_m,
            )?;
            if limits == before {
                break spread;
            }
            zero = limits.best(mean)?;
        };
        let height = |v| spread.seen.get(&v).map_or_else(|| self.now(v), |s| s.2);
        Ok(Seat {
            zero_m: zero,
            shaped: spread.changed,
            gap_m: gap(grid, self.base, shapes, zero, &height),
            step_m: step(grid, self.base, shapes, zero, &height),
            ranges: spread
                .seen
                .iter()
                .map(|(&v, &(lo, hi, _))| (v, narrow(lo), narrow(hi)))
                .collect(),
        })
    }

    /// The heights a vertex may end up at: within `max_move_m` of the terrain, or as far from it as it already is.
    fn reach(&self, v: usize, max_move_m: f64) -> (f64, f64) {
        let base = self.base_at(v);
        let far = max_move_m.max((self.now(v) - base).abs());
        (base - far, base + far)
    }

    /// Outwards from the pad, as far as the ground changes with this zero. What every vertex met asks of the zero
    /// goes into `limits`; the error says that no zero can give them all. The vertices in `quiet` stand in cells that
    /// cannot change and are held for the zero by those cells: the search walks past them and asks them nothing.
    #[expect(
        clippy::too_many_arguments,
        reason = "one step of the search for the zero"
    )]
    fn spread(
        &self,
        grid: Grid,
        flat: &BTreeMap<usize, Want>,
        want: &impl Fn(usize) -> Want,
        beyond: &impl Fn(usize) -> bool,
        quiet: &BTreeSet<usize>,
        zero: f64,
        limits: &mut Limits,
        max_move_m: f64,
    ) -> Result<Spread, NoHeight> {
        let mut queue: VecDeque<usize> = flat.keys().copied().collect();
        let mut waiting: BTreeSet<usize> = flat.keys().copied().collect();
        let mut found = Spread {
            seen: BTreeMap::new(),
            changed: false,
        };
        while let Some(v) = queue.pop_front() {
            let base = self.base_at(v);
            if !base.is_finite() {
                continue;
            }
            if quiet.contains(&v) {
                around_vertex(grid, v, &mut queue, &mut waiting);
                continue;
            }
            let w = flat.get(&v).copied().unwrap_or_else(|| want(v));
            let (lo, hi) = self.range(v);
            let now = self.now(v);
            let before = *limits;
            let far = beyond(v);
            let reach = if far {
                (now, now)
            } else {
                self.reach(v, max_move_m)
            };
            limits.add(now, (lo, hi), w, reach);
            if *limits != before {
                // ends the search where the slope would run up a mountain
                limits.zeros()?;
            }
            let (lo, hi) = (lo.max(zero + w.under), hi.min(zero + w.over));
            let hi = hi.max(lo);
            let new = base.max(lo).min(hi);
            found.seen.insert(v, (lo, hi, new));
            if (new - now).abs() > SAME_M && !far {
                found.changed = true;
                around_vertex(grid, v, &mut queue, &mut waiting);
            }
        }
        Ok(found)
    }

    /// For what the user put there: never fails. Its free ground is shaped as for a landmark, by at most
    /// [`MOVE_MAX_LANDMARK_M`]. Where no height satisfies the bounds within that, it stands just high enough that no
    /// ground shows inside and the ground stays as it is: `shaped` is false, and `step_m` and `gap_m` tell the step at
    /// the doors and the foundation in the air. Without data there the zero is 0. The sea keeps nothing of the user's away.
    #[must_use]
    pub fn seat_anyway(&self, parts: &[Placed]) -> Seat {
        self.seat_with(parts, MOVE_MAX_LANDMARK_M, true)
            .unwrap_or_else(|_| self.seat_as_it_is(parts))
    }

    fn seat_as_it_is(&self, parts: &[Placed]) -> Seat {
        let shapes = Self::shapes(parts).unwrap_or_default();
        let grid = Grid::of(self.base);
        let now = |v| self.now(v);
        let zero = grid
            .into_iter()
            .flat_map(|grid| {
                shapes.iter().map(move |shape| {
                    grid.bends(&shape.outline)
                        .into_iter()
                        .map(|p| read(self.base, p, &now))
                        .filter(|h| h.is_finite())
                        .fold(f64::NEG_INFINITY, f64::max)
                        - shape.bounds.up
                })
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let zero = if zero.is_finite() { zero } else { 0.0 };
        let mut ranges = BTreeMap::new();
        if let Some(grid) = grid {
            for shape in &shapes {
                let mut pin = |cell: [usize; 4]| {
                    for v in cell {
                        let now = self.now(v);
                        if now.is_finite() {
                            ranges.insert(v, narrow(now));
                        }
                    }
                };
                grid.cells(&shape.outline, 0.0, &mut pin);
                for front in &shape.fronts {
                    grid.cells(&front.polygon, 0.0, &mut pin);
                }
            }
        }
        Seat {
            zero_m: zero,
            shaped: false,
            gap_m: grid.map_or(0.0, |grid| gap(grid, self.base, &shapes, zero, &now)),
            step_m: grid.map_or(0.0, |grid| step(grid, self.base, &shapes, zero, &now)),
            ranges: ranges.into_iter().map(|(v, h)| (v, h, h)).collect(),
        }
    }

    /// Holds the ground to what `seat` asks for. The seat must be one found since the last `take`.
    pub fn take(&mut self, seat: &Seat) {
        for &(v, lo, hi) in &seat.ranges {
            if let Some(slot) = self.lo.get_mut(v) {
                *slot = slot.max(lo);
            }
            if let Some(slot) = self.hi.get_mut(v) {
                *slot = slot.min(hi);
            }
            let now = self.held_height(v);
            if let Some(slot) = self.height.get_mut(v) {
                *slot = now;
            }
        }
        self.shaped += usize::from(seat.shaped);
    }

    /// The terrain with every height held to its range, and what that moved.
    #[must_use]
    pub fn finish(self) -> (Heightmap, EarthReport) {
        let area = f64::from(self.base.cell_m) * f64::from(self.base.cell_m);
        let mut report = EarthReport {
            pads: self.shaped,
            ..EarthReport::default()
        };
        let h = self
            .base
            .h
            .iter()
            .zip(self.lo.iter().zip(&self.hi))
            .map(|(&h, (&lo, &hi))| {
                if !h.is_finite() {
                    return h;
                }
                let new = h.max(lo).min(hi);
                let moved = f64::from(new) - f64::from(h);
                report.cut_m3 += (-moved).max(0.0) * area;
                report.fill_m3 += moved.max(0.0) * area;
                report.worst_m = report.worst_m.max(moved.abs());
                new
            })
            .collect();
        (
            Heightmap {
                size: self.base.size,
                cell_m: self.base.cell_m,
                h,
            },
            report,
        )
    }
}

/// On the finished terrain, over every cell the outline of a part touches: ground above the floor, foundation in the
/// air. None: fine.
#[must_use]
pub fn check(hm: &Heightmap, parts: &[Placed], zero_m: f64) -> Option<GroundFault> {
    let (Some(grid), Some(shapes)) = (Grid::of(hm), Ground::shapes(parts)) else {
        return Some(GroundFault::NoData);
    };
    if !zero_m.is_finite() {
        return Some(GroundFault::NoData);
    }
    let height = |v: usize| hm.h.get(v).map_or(f64::NAN, |&h| f64::from(h));
    for shape in &shapes {
        if !grid.on_map(&shape.outline) {
            return Some(GroundFault::NoData);
        }
        let (low, high) = extremes(grid, hm, &shape.outline, &height);
        if !low.is_finite() || !high.is_finite() {
            return Some(GroundFault::NoData);
        }
        let over = high - zero_m - shape.floor_m;
        if over > TOLERANCE_M {
            return Some(GroundFault::Buried { over_m: over });
        }
        let gap = zero_m - shape.depth_m.max(shape.bounds.down) - low;
        if gap > TOLERANCE_M {
            return Some(GroundFault::Hanging { gap_m: gap });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::{BuildingModel, Category, Shape, Style};
    use super::{Ground, NoHeight, Placed, Point, distance, edges, hull, narrow, within_reach};
    use crate::flat::Rect;
    use crate::heightmap::Heightmap;

    /// The distance between two convex polygons, 0 where they overlap: the plain way, as it was, for
    /// [`within_reach`] to be held against.
    fn apart(a: &[Point], b: &[Point]) -> f64 {
        let overlap = edges(a).chain(edges(b)).all(|(p, q)| {
            let axis = (p.1 - q.1, q.0 - p.0);
            let span = |points: &[Point]| {
                points
                    .iter()
                    .map(|v| v.0 * axis.0 + v.1 * axis.1)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                        (lo.min(d), hi.max(d))
                    })
            };
            let (a, b) = (span(a), span(b));
            a.0 <= b.1 && b.0 <= a.1
        });
        if overlap {
            return 0.0;
        }
        let from = |points: &[Point], other: &[Point]| {
            points
                .iter()
                .map(|&p| distance(other, p))
                .fold(f64::INFINITY, f64::min)
        };
        from(a, b).min(from(b, a))
    }

    /// Numbers from a fixed seed, for input that is not made up by hand.
    struct Rolls(u64);

    impl Rolls {
        /// The next 24 bits of the seed.
        fn bits(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from(self.0 >> 40).unwrap_or(0)
        }

        /// A whole number from 0 up to `to`, `to` itself not.
        fn below(&mut self, to: u32) -> u32 {
            self.bits() % to.max(1)
        }

        /// A number from 0 up to 1, 1 itself not.
        fn fraction(&mut self) -> f64 {
            f64::from(self.bits()) / f64::from(1_u32 << 24)
        }

        /// A convex polygon of three to eight corners within 20 m of where it starts.
        fn polygon(&mut self) -> Vec<Point> {
            let corners = 3 + usize::try_from(self.below(6)).unwrap_or(0);
            let points: Vec<Point> = (0..corners)
                .map(|_| (20.0 * self.fraction(), 20.0 * self.fraction()))
                .collect();
            hull(&points)
        }
    }

    /// A house of `long` x `wide` metres with a foundation `depth` deep.
    fn house(long: f64, wide: f64, depth: f64) -> BuildingModel {
        let (a, b) = (long / 2.0, wide / 2.0);
        BuildingModel {
            path: "a.p3d".to_string(),
            shape: Shape {
                rect: Rect {
                    centre: (0.0, 0.0),
                    along: (1.0, 0.0),
                    half: (a, b),
                },
                outline: vec![(-a, -b), (a, -b), (a, b), (-a, b)],
                height: 6.0,
                depth,
                floor: Some(0.6),
                entrances: Vec::new(),
                enterable: true,
            },
            category: Category::House,
            style: Style::Any,
            weight: 1.0,
            storeys: 1,
            palace: None,
            set: None,
            places: Vec::new(),
            climate: None,
            purpose: None,
            usage: Vec::new(),
            loot: false,
            archive: "a.pbo".to_string(),
        }
    }

    #[test]
    fn the_early_refusal_answers_as_the_late_one() {
        // ground with strips it holds, and houses all over it: refusing before the mean and the pads are worked out
        // answers what refusing after them answered, value for value; where ground is both held and too steep either
        // reason is right
        let mut rolls = Rolls(11);
        let size = 26_u32;
        let cell = 8.0_f32;
        let map = Heightmap {
            size,
            cell_m: cell,
            h: (0..size * size)
                .map(|_| narrow(5.0 + 12.0 * rolls.fraction()))
                .collect(),
        };
        // the ground in two bands holds every vertex: a road and a water, to refuse a house on them
        let fixed: Vec<bool> = (0..map.h.len())
            .map(|v| {
                let col = u32::try_from(v).unwrap_or(0) % size;
                (8..11).contains(&col) || (17..19).contains(&col)
            })
            .collect();
        let ground = Ground::new(&map, &fixed);
        let models = [house(10.0, 8.0, 1.8), house(6.0, 5.0, 0.9)];
        let (mut shaped, mut refused, mut steep) = (0, 0, 0);
        for _ in 0..2000 {
            let model = models
                .get(usize::try_from(rolls.below(2)).unwrap_or(0))
                .unwrap_or(&models[0]);
            let at = (
                f64::from(cell) * f64::from(rolls.below(size - 2)),
                f64::from(cell) * f64::from(rolls.below(size - 2)),
            );
            let parts = [Placed {
                model,
                at,
                yaw: 0.3 * f64::from(rolls.below(10)),
            }];
            let early = ground.seat(&parts, 2.5);
            let late = ground.seat_late(&parts, 2.5);
            match (early, late) {
                (Ok(one), Ok(other)) => {
                    shaped += usize::from(one.shaped);
                    assert_eq!(one, other, "the seat at {at:?} is the same");
                }
                (Err(one), Err(other)) => {
                    refused += 1;
                    steep += usize::from(one == NoHeight::TooMuchEarth);
                    assert!(
                        one == other || (one, other) == (NoHeight::TooMuchEarth, NoHeight::Fixed),
                        "the reason at {at:?}: {one:?} against {other:?}"
                    );
                }
                (one, other) => panic!("the answer at {at:?}: {one:?} against {other:?}"),
            }
        }
        assert!(shaped > 0, "no house of the run was shaped");
        assert!(refused > 0, "no house of the run was refused");
        assert!(steep > 0, "no house of the run stood too steep");
    }

    #[test]
    fn the_near_polygons_are_the_ones_apart_finds() {
        // no tolerance: the cheap test answers what the plain distance asked, for every cell of a map and every
        // building that may stand on it
        let mut rolls = Rolls(7);
        for _ in 0..2000 {
            let polygon = rolls.polygon();
            let (x, y) = (
                4.0 * f64::from(rolls.below(10)) - 4.0,
                4.0 * f64::from(rolls.below(10)) - 4.0,
            );
            let square = [(x, y), (x + 4.0, y), (x + 4.0, y + 4.0), (x, y + 4.0)];
            for reach in [1e-9, 0.5, 1.5, 4.0, 12.0] {
                assert_eq!(
                    within_reach(&polygon, &square, reach),
                    apart(&polygon, &square) <= reach,
                    "polygon {polygon:?} and the cell at ({x}, {y}), within {reach} m"
                );
            }
        }
    }
}
