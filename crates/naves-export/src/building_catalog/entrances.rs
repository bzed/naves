// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The doors and openings of a building model.
//!
//! The walls are cut at two heights and painted on a grid; a flood from outside, with all doors shut, tells
//! what is outside.

use std::collections::{BTreeMap, BTreeSet};

use naves_core::buildings::{Entrance, EntranceKind};
use naves_core::flat::{Point, smallest_rect};

use super::grid::{Grid, is_near};
use super::shape::{Part, Tread, area, at, extent};

/// Free cells around the model, so that the flood gets around it.
const MARGIN_M: f64 = 3.0;
/// Cells of the grid: the fine ones, and the coarse ones for a box of [`COARSE_FROM_M2`] or more.
const FINE_M: f64 = 0.15;
const COARSE_M: f64 = 0.25;
const COARSE_FROM_M2: f64 = 4000.0;
/// The walls are cut at these heights over a floor or a sill.
const WALL_CUTS_M: [f64; 2] = [0.6, 1.2];
/// Heights that are cut are rounded to this, so that a house has few different ones.
const LEVEL_M: f64 = 0.2;
/// A roof is looked for at these heights over the floor.
const ROOF_CUTS_M: [f64; 6] = [2.4, 2.8, 3.3, 4.0, 5.0, 6.5];

/// A door is at least this high and wide.
const MIN_DOOR_M: (f64, f64) = (1.4, 0.5);
/// Where the two sides of a door are looked at: distances from it, and parts of its width along it.
const DOOR_DISTANCES_M: [f64; 3] = [0.5, 0.75, 1.0];
const DOOR_PARTS: [f64; 3] = [-0.3, 0.0, 0.3];
/// More of those places than this must be outside.
const OUTSIDE_SHARE: f64 = 0.6;
/// Leaves of one door are at most this far apart: along the wall, across it, and in height.
const LEAF_GAP_M: (f64, f64, f64) = (0.2, 0.5, 0.5);

/// A floor that openings lead to lies between these heights over the zero.
const FLOOR_M: (f64, f64) = (-0.4, 1.6);
/// The lowest floor is the height under which there is this much floor; less is a step.
const MIN_FLOOR_M2: f64 = 1.0;
/// A narrower opening is none.
const MIN_OPENING_M: f64 = 0.8;
/// An opening leads in when there is floor this far behind it. Less is a niche, an eave or a beam.
const MIN_OPENING_DEPTH_M: f64 = 1.0;
/// The floor of an opening may end so many cells before the roof.
const EDGE_CELLS: usize = 2;
/// Within so many cells the way out of an opening is looked for.
const WAY_OUT_CELLS: isize = 3;

/// A floor this near to the entrance, inside, makes it lead into the building.
const INSIDE_M: f64 = 1.5;
/// A floor belongs to an entrance when its height differs at most this much from the sill.
const FLOOR_AT_SILL_M: f64 = 0.6;
/// Stairs are looked for this near to an entrance.
const STAIRS_WITHIN_M: f64 = 2.0;
/// Stairs are at least this high.
const MIN_STAIRS_M: f64 = 0.15;

/// What is known of a building before its entrances.
pub(super) struct Building<'a> {
    /// The lowest and the highest value on each axis.
    pub(super) bounds: ([f64; 3], [f64; 3]),
    /// The parts of the body, seen from above.
    pub(super) body: &'a [Vec<Point>],
    /// All parts, the doors too.
    pub(super) parts: Vec<Part>,
    pub(super) road: Vec<Tread>,
    /// The vertices of each door selection.
    pub(super) doors: &'a BTreeMap<String, BTreeSet<u32>>,
    pub(super) points: &'a [[f64; 3]],
}

/// What is read from the walls, doors and floors.
pub(super) struct Found {
    /// The doors, then the openings.
    pub(super) entrances: Vec<Entrance>,
    /// The height of the lowest floor.
    pub(super) floor: Option<f64>,
    /// Whether an entrance leads to a floor.
    pub(super) enterable: bool,
}

/// The entrances of a building; None when it is too large for a grid.
pub(super) fn find(building: Building) -> Option<Found> {
    let (low, high) = building.bounds;
    let model = Model {
        grid: grid(low, high)?,
        walls: main_direction(building.body),
        parts: building.parts,
        road: building.road,
    };
    let (mut entrances, before_doors) = model.doors(building.doors, building.points);
    let mut enterable = entrances.iter().any(|e| model.leads_to_a_floor(e));
    let (openings, floor) = model.openings(&before_doors);
    let (deep, shallow): (Vec<Opening>, Vec<Opening>) = openings.into_iter().partition(|o| o.deep);
    enterable |= !deep.is_empty();
    entrances.extend(deep.into_iter().map(|o| o.entrance));
    if entrances.is_empty() {
        // Nothing leads in, but a niche for a door that does not open still tells where the front is.
        entrances.extend(shallow.into_iter().map(|o| o.entrance));
    }
    Some(Found {
        entrances,
        floor,
        enterable,
    })
}

/// What the entrances are looked for with.
struct Model {
    grid: Grid,
    parts: Vec<Part>,
    road: Vec<Tread>,
    /// The direction of most walls.
    walls: Point,
}

/// The cells at one height, with all doors shut.
struct Level {
    y: f64,
    walls: Vec<bool>,
    /// What a flood from outside reaches.
    outside: Vec<bool>,
}

impl Model {
    /// The parts cut at each of `heights`, as a mask of the grid.
    fn cut(&self, heights: &[f64]) -> Vec<bool> {
        let mut mask = vec![false; self.grid.cells()];
        for y in heights {
            for part in &self.parts {
                self.grid
                    .paint(&part.cut(*y), |cell, _| set(&mut mask, cell));
            }
        }
        mask
    }

    fn level(&self, y: f64) -> Level {
        let walls = self.cut(&WALL_CUTS_M.map(|over| y + over));
        let outside = self.grid.flood(&walls);
        Level { y, walls, outside }
    }

    /// Whether the cell of `p` is in `outside`; so is all that lies beside the grid.
    fn is_in(&self, outside: &[bool], p: Point) -> bool {
        let cell = self.grid.cell_at(p);
        cell.is_none_or(|cell| is_set(outside, cell))
    }

    /// The doors that lead outside, the leaves of one door together, and the places just before them.
    fn doors(
        &self,
        doors: &BTreeMap<String, BTreeSet<u32>>,
        points: &[[f64; 3]],
    ) -> (Vec<Entrance>, Vec<Point>) {
        let mut found: Vec<(usize, Leaf)> = doors
            .values()
            .filter_map(|door| Leaf::new(door, points))
            .enumerate()
            .collect();
        // Doors of one height one after the other: so only one level is in memory at a time.
        found.sort_by(|a, b| a.1.level().total_cmp(&b.1.level()));
        let mut level: Option<Level> = None;
        let mut entrances = Vec::new();
        for (order, leaf) in found {
            let y = leaf.level();
            let level = match level.take() {
                Some(same) if same.y.total_cmp(&y).is_eq() => level.insert(same),
                _ => level.insert(self.level(y)),
            };
            let is_outside = |side: f64| {
                let all = leaf.places(side);
                let outside = all.iter().filter(|p| self.is_in(&level.outside, **p));
                let count = |n: usize| u32::try_from(n).map_or(0.0, f64::from);
                count(outside.count()) > OUTSIDE_SHARE * count(all.len())
            };
            let side = match (is_outside(1.0), is_outside(-1.0)) {
                (true, false) => 1.0,
                (false, true) => -1.0,
                // a gate, or a door between two rooms
                _ => continue,
            };
            let mut entrance = leaf.entrance(side);
            entrance.stairs = self.has_stairs(&entrance, &level.outside);
            entrances.push((order, entrance, leaf.places(side)));
        }
        entrances.sort_by_key(|(order, ..)| *order);
        let before = entrances.iter().flat_map(|(.., places)| *places).collect();
        let leaves = entrances.into_iter().map(|(_, entrance, _)| entrance);
        (joined(leaves), before)
    }

    /// The openings without a door, and the height of the lowest floor. `before_doors` are the places just
    /// before the doors that lead outside.
    fn openings(&self, before_doors: &[Point]) -> (Vec<Opening>, Option<f64>) {
        let floors: Vec<&Tread> = self
            .road
            .iter()
            .filter(|t| {
                let middle = f64::midpoint(t.low, t.high);
                t.is_level() && middle > FLOOR_M.0 && middle < FLOOR_M.1
            })
            .collect();
        let whole: f64 = floors.iter().map(|t| area(&t.plan)).sum();
        if whole <= 0.0 {
            return (Vec::new(), None);
        }
        let mean = floors
            .iter()
            .map(|t| f64::midpoint(t.low, t.high) * area(&t.plan))
            .sum::<f64>()
            / whole;

        let level = self.level(rounded(mean));
        let roof = self.cut(&ROOF_CUTS_M.map(|over| mean + over));
        let sky = self.grid.flood(&roof);
        // Under a roof is also what a ring of walls or roof encloses.
        let covered = |cell| !is_set(&sky, cell) && !is_set(&level.walls, cell);
        // The highest floor of each cell: some models have a second one just under it.
        let mut heights: Vec<Option<f64>> = vec![None; self.grid.cells()];
        for tread in floors {
            self.grid.paint(&tread.plan, |cell, p| {
                if let Some(height) = heights.get_mut(cell) {
                    let here = tread.height(p);
                    *height = Some(height.map_or(here, |other| other.max(here)));
                }
            });
        }
        let height = |cell: usize| heights.get(cell).copied().flatten();

        let cells = 0..self.grid.cells();
        let reached: Vec<bool> = cells
            .clone()
            .map(|cell| height(cell).is_some() && is_set(&level.outside, cell) && covered(cell))
            .collect();
        let open: Vec<bool> = cells
            .clone()
            .map(|cell| is_set(&level.outside, cell) && !covered(cell))
            .collect();
        let rooms = cells
            .clone()
            .filter(|cell| covered(*cell) && !is_set(&level.outside, *cell))
            .count();
        let before_doors: BTreeSet<usize> = before_doors
            .iter()
            .filter_map(|p| self.grid.cell_at(*p))
            .collect();
        let mut openings = Vec::new();
        let mut inside: Vec<f64> = cells
            .filter(|cell| covered(*cell) && !is_set(&level.outside, *cell))
            .filter_map(height)
            .collect();
        let mut in_front = Vec::new();
        for place in self.grid.groups(&reached) {
            // A covered place that is smaller than the closed rooms may be a porch or lie under an eave.
            let is_small = place.len() < rooms;
            let floor = if is_small { &mut in_front } else { &mut inside };
            floor.extend(place.iter().copied().filter_map(height));
            if is_small && place.iter().any(|cell| before_doors.contains(cell)) {
                continue;
            }
            for (cell, mut opening) in self.edges(&place, &level.outside, &open) {
                opening.entrance.sill = height(cell).unwrap_or(mean);
                opening.entrance.stairs = self.has_stairs(&opening.entrance, &level.outside);
                openings.push(opening);
            }
        }
        let floor = self
            .lowest_floor(inside)
            .or_else(|| self.lowest_floor(in_front));
        (openings, floor)
    }

    /// The height under which there is [`MIN_FLOOR_M2`] of floor; `heights` has one value per cell.
    fn lowest_floor(&self, mut heights: Vec<f64>) -> Option<f64> {
        heights.sort_by(f64::total_cmp);
        let mut size = 0.0;
        heights.into_iter().find(|_| {
            size += self.grid.step * self.grid.step;
            size >= MIN_FLOOR_M2
        })
    }

    /// Where the covered `place` meets the `open`, wide enough to walk through, each with the cell nearest to its
    /// middle and still without a sill. The way out is square to most walls or along them.
    fn edges(&self, place: &[usize], outside: &[bool], open: &[bool]) -> Vec<(usize, Opening)> {
        let is_open = |cell: Option<usize>| cell.is_some_and(|cell| is_set(open, cell));
        // The floor may end a little before the roof does.
        let mut at_the_edge = open.to_vec();
        for _ in 0..EDGE_CELLS {
            at_the_edge = self.grid.grown(&at_the_edge, outside);
        }
        let (e, n) = self.walls;
        let mut sides =
            [(e, n), (-n, e), (-e, -n), (n, -e)].map(|dir| (dir, vec![false; self.grid.cells()]));
        for &cell in place.iter().filter(|cell| is_set(&at_the_edge, **cell)) {
            // The mean way to the open cells around: a slanted edge is a staircase of cells.
            let here = self.grid.centre(cell);
            let mut out = (0.0, 0.0);
            for dz in -WAY_OUT_CELLS..=WAY_OUT_CELLS {
                for dx in -WAY_OUT_CELLS..=WAY_OUT_CELLS {
                    let other = self.grid.offset(cell, dx, dz);
                    if let Some(there) = other.filter(|_| is_open(other)) {
                        let there = self.grid.centre(there);
                        out = (out.0 + there.0 - here.0, out.1 + there.1 - here.1);
                    }
                }
            }
            let best = sides
                .iter_mut()
                .max_by(|a, b| dot(a.0, out).total_cmp(&dot(b.0, out)));
            if let Some((_, mask)) = best {
                set(mask, cell);
            }
        }

        let mut edges = Vec::new();
        for (dir, mask) in &sides {
            let along = (-dir.1, dir.0);
            for group in self.grid.groups(mask) {
                let centres = group.iter().map(|cell| self.grid.centre(*cell));
                let on = centres.clone().map(|p| dot(p, along));
                let (low, high) = on.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
                    (l.min(v), h.max(v))
                });
                // The walls beside it were painted half a cell too thick, so this is up to a cell too narrow.
                let width = high - low + self.grid.step;
                if width < MIN_OPENING_M {
                    continue;
                }
                let depth = centres
                    .map(|p| dot(p, *dir))
                    .fold(f64::NEG_INFINITY, f64::max);
                let middle = f64::midpoint(low, high);
                let at = (
                    middle * along.0 + depth * dir.0,
                    middle * along.1 + depth * dir.1,
                );
                let far = |cell: &usize| {
                    let p = self.grid.centre(*cell);
                    (p.0 - at.0).hypot(p.1 - at.1)
                };
                let deep = (
                    at.0 - MIN_OPENING_DEPTH_M * dir.0,
                    at.1 - MIN_OPENING_DEPTH_M * dir.1,
                );
                let deep = self.grid.cell_at(deep);
                let deep = deep.is_some_and(|cell| place.contains(&cell));
                if let Some(cell) = group.iter().min_by(|a, b| far(a).total_cmp(&far(b))) {
                    let entrance = Entrance {
                        at,
                        dir: *dir,
                        width,
                        sill: 0.0,
                        stairs: false,
                        kind: EntranceKind::Opening,
                    };
                    edges.push((*cell, Opening { entrance, deep }));
                }
            }
        }
        edges
    }

    /// Whether the model has something to walk on in front of the entrance, between the zero and the sill:
    /// on the outer side and `outside` the shut building. The outline does not tell, as steps with a collision
    /// part of their own are inside it.
    fn has_stairs(&self, entrance: &Entrance, outside: &[bool]) -> bool {
        let near: Vec<&Tread> = self.near(entrance.at, STAIRS_WITHIN_M).collect();
        let steps = || (-8..=8).map(|i| f64::from(i) * STAIRS_WITHIN_M / 8.0);
        steps().any(|dx| {
            steps().any(|dz| {
                let p = (entrance.at.0 + dx, entrance.at.1 + dz);
                dx.hypot(dz) <= STAIRS_WITHIN_M
                    && dot((dx, dz), entrance.dir) > 0.0
                    && self.is_in(outside, p)
                    && near.iter().any(|tread| {
                        is_near(&tread.plan, p, 0.0)
                            && (MIN_STAIRS_M..entrance.sill).contains(&tread.height(p))
                    })
            })
        })
    }

    /// Whether there is a floor at the height of the sill just inside the entrance.
    fn leads_to_a_floor(&self, entrance: &Entrance) -> bool {
        let near: Vec<&Tread> = self.near(entrance.at, INSIDE_M).collect();
        (0..=6).map(|i| f64::from(i) * INSIDE_M / 6.0).any(|way| {
            let p = (
                entrance.at.0 - way * entrance.dir.0,
                entrance.at.1 - way * entrance.dir.1,
            );
            near.iter().any(|tread| {
                tread.is_level()
                    && is_near(&tread.plan, p, 0.0)
                    && (tread.height(p) - entrance.sill).abs() <= FLOOR_AT_SILL_M
            })
        })
    }

    fn near(&self, p: Point, within: f64) -> impl Iterator<Item = &Tread> {
        let near = move |t: &&Tread| is_near(&t.plan, p, within);
        self.road.iter().filter(near)
    }
}

/// An opening without a door.
struct Opening {
    entrance: Entrance,
    /// Whether it leads in, see [`MIN_OPENING_DEPTH_M`].
    deep: bool,
}

/// A door selection.
struct Leaf {
    centre: Point,
    along: Point,
    width: f64,
    sill: f64,
}

impl Leaf {
    /// None when it is too small for a door.
    fn new(door: &BTreeSet<u32>, points: &[[f64; 3]]) -> Option<Leaf> {
        /// A door may be a sheet without thickness: it gets one.
        const SHEET_M: f64 = 0.01;
        let corners: Vec<[f64; 3]> = door
            .iter()
            .filter_map(|i| points.get(usize::try_from(*i).ok()?).copied())
            .collect();
        let (low, high) = extent(corners.iter())?;
        let plan: Vec<Point> = corners
            .iter()
            .flat_map(|[x, _, z]| {
                [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                    .map(|(dx, dz)| (x + dx * SHEET_M, z + dz * SHEET_M))
            })
            .collect();
        let rect = smallest_rect(&plan)?;
        let width = 2.0 * (rect.half.0 - SHEET_M);
        (at(&high, 1) - at(&low, 1) >= MIN_DOOR_M.0 && width >= MIN_DOOR_M.1).then_some(Leaf {
            centre: rect.centre,
            along: rect.along,
            width,
            sill: at(&low, 1),
        })
    }

    fn level(&self) -> f64 {
        rounded(self.sill)
    }

    /// The way out on one `side` (1 or -1).
    fn dir(&self, side: f64) -> Point {
        (-side * self.along.1, side * self.along.0)
    }

    /// The places on one side that tell whether it is outside.
    fn places(&self, side: f64) -> [Point; 9] {
        let dir = self.dir(side);
        let mut places = [self.centre; 9];
        let mut each = places.iter_mut();
        for part in DOOR_PARTS {
            for (distance, p) in DOOR_DISTANCES_M.iter().zip(each.by_ref()) {
                let along = part * self.width;
                p.0 += along * self.along.0 + distance * dir.0;
                p.1 += along * self.along.1 + distance * dir.1;
            }
        }
        places
    }

    fn entrance(&self, side: f64) -> Entrance {
        Entrance {
            at: self.centre,
            dir: self.dir(side),
            width: self.width,
            sill: self.sill,
            stairs: false,
            kind: EntranceKind::Door,
        }
    }
}

/// The doors with the leaves of a double door made one. The files have a selection for each leaf, and some
/// also one for both.
fn joined(leaves: impl Iterator<Item = Entrance>) -> Vec<Entrance> {
    let mut doors: Vec<Entrance> = Vec::new();
    for mut leaf in leaves {
        // A leaf can join two doors that were apart before.
        while let Some(i) = doors.iter().position(|door| are_one_door(door, &leaf)) {
            leaf = one_door(&doors.remove(i), &leaf);
        }
        doors.push(leaf);
    }
    doors
}

/// Whether two doors stand side by side in one wall, or in one place.
fn are_one_door(a: &Entrance, b: &Entrance) -> bool {
    let way = (b.at.0 - a.at.0, b.at.1 - a.at.1);
    let (along, across, up) = LEAF_GAP_M;
    dot(a.dir, b.dir) > 0.95
        && dot(way, a.dir).abs() <= across
        && dot(way, (-a.dir.1, a.dir.0)).abs() <= f64::midpoint(a.width, b.width) + along
        && (a.sill - b.sill).abs() <= up
}

/// One door over the width of both, in the wall of the wider one.
fn one_door(a: &Entrance, b: &Entrance) -> Entrance {
    let (wide, other) = if b.width > a.width { (b, a) } else { (a, b) };
    let along = (-wide.dir.1, wide.dir.0);
    let offset = dot((other.at.0 - wide.at.0, other.at.1 - wide.at.1), along);
    let low = (-wide.width / 2.0).min(offset - other.width / 2.0);
    let high = (wide.width / 2.0).max(offset + other.width / 2.0);
    let middle = f64::midpoint(low, high);
    Entrance {
        at: (wide.at.0 + middle * along.0, wide.at.1 + middle * along.1),
        width: high - low,
        sill: wide.sill.min(other.sill),
        stairs: a.stairs || b.stairs,
        ..wide.clone()
    }
}

fn rounded(height: f64) -> f64 {
    (height / LEVEL_M).round() * LEVEL_M
}

fn dot(a: Point, b: Point) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn is_set(mask: &[bool], cell: usize) -> bool {
    mask.get(cell) == Some(&true)
}

fn set(mask: &mut [bool], cell: usize) {
    if let Some(cell) = mask.get_mut(cell) {
        *cell = true;
    }
}

fn grid(low: [f64; 3], high: [f64; 3]) -> Option<Grid> {
    let low = (at(&low, 0) - MARGIN_M, at(&low, 2) - MARGIN_M);
    let high = (at(&high, 0) + MARGIN_M, at(&high, 2) + MARGIN_M);
    let coarse = (high.0 - low.0) * (high.1 - low.1) >= COARSE_FROM_M2;
    Grid::new(low, high, if coarse { COARSE_M } else { FINE_M })
}

/// The direction that most sides of `polygons` run along or square to, by their length.
fn main_direction(polygons: &[Vec<Point>]) -> Point {
    // Four times the angle is the same for a side, its reverse and what is square to it.
    let mut sum = (0.0, 0.0);
    for polygon in polygons {
        for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            let (x, z) = (b.0 - a.0, b.1 - a.1);
            let length = x.hypot(z);
            let (sin, cos) = (4.0 * z.atan2(x)).sin_cos();
            sum = (sum.0 + length * cos, sum.1 + length * sin);
        }
    }
    let (sin, cos) = (sum.1.atan2(sum.0) / 4.0).sin_cos();
    (cos, sin)
}
