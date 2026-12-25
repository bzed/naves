// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The doors and openings of a building model.
//!
//! The walls are painted on a grid; a flood from outside, with all doors shut, tells
//! what is outside. The model is turned first so that its walls run along the grid: how it lies in its file must
//! not matter.

use std::collections::{BTreeMap, BTreeSet};

use naves_core::buildings::{Entrance, EntranceKind};
use naves_core::flat::{Point, dot, smallest_rect};

use super::grid::{Budget, Grid, is_near};
use super::openings::{Exits, Opening, count};
use super::shape::{MAX_EXTENT_M, Part, TooMuchWork, Tread, area, at, extent, solid};

/// Free cells around the model, so that the flood gets around it.
const MARGIN_M: f64 = 3.0;
/// Cells of the grid: the fine ones, and the coarse ones for a box of [`COARSE_FROM_M2`] or more.
const FINE_M: f64 = 0.15;
const COARSE_M: f64 = 0.25;
const COARSE_FROM_M2: f64 = 4000.0;
/// What is between these heights over a floor or a sill is a wall. One steps over less; a window is no way in.
const WALL_M: (f64, f64) = (0.4, 1.2);
/// Doors whose sills differ less than this share one cut.
const SAME_LEVEL_M: f64 = 0.1;
/// What is between these heights over the floor is a roof.
const ROOF_M: (f64, f64) = (2.4, 6.5);

/// A door is at least this high and wide.
const MIN_DOOR_M: (f64, f64) = (1.4, 0.5);
/// Where the two sides of a door are looked at: distances from it, and parts of its width along it.
const DOOR_DISTANCES_M: [f64; 3] = [0.5, 0.75, 1.0];
const DOOR_PARTS: [f64; 3] = [-0.3, 0.0, 0.3];
/// More of those places than this must be outside, of at least so many that are not in a wall.
const OUTSIDE_SHARE: f64 = 0.6;
const MIN_FREE_PLACES: usize = 3;
/// Leaves of one door are at most this far apart: along the wall, across it, and in height.
const LEAF_GAP_M: (f64, f64, f64) = (0.2, 0.5, 0.5);

/// A floor that openings lead to lies between these heights over the zero.
const FLOOR_M: (f64, f64) = (-0.4, 1.6);
/// The lowest floor is the height under which there is this much floor; less is a step.
const MIN_FLOOR_M2: f64 = 1.0;
/// A floor this near to the entrance, inside, makes it lead into the building.
const INSIDE_M: f64 = 1.5;
/// A floor belongs to an entrance when its height differs at most this much from the sill.
const FLOOR_AT_SILL_M: f64 = 0.6;
/// Stairs are looked for this near to an entrance.
const STAIRS_WITHIN_M: f64 = 2.0;
/// Stairs have a place to stand on that is at least this far over the zero and under the sill. Less is a slab.
const MIN_STEP_M: f64 = 0.15;

/// A turn of the plane around zero.
#[derive(Debug, Clone, Copy)]
pub(super) struct Turn(Point);

impl Turn {
    /// The turn that lays the unit vector `along` on the x axis.
    pub(super) fn to(along: Point) -> Turn {
        Turn(along)
    }

    pub(super) fn plane(self, p: Point) -> Point {
        (dot(p, self.0), dot(p, (-self.0.1, self.0.0)))
    }

    pub(super) fn space(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let (x, z) = self.plane((x, z));
        [x, y, z]
    }

    fn back(self) -> Turn {
        Turn((self.0.0, -self.0.1))
    }
}

/// What is known of a building before its entrances.
pub(super) struct Building<'a> {
    /// Lays most of its walls on the axes.
    pub(super) turn: Turn,
    /// All parts, the doors too.
    pub(super) parts: Vec<Part>,
    pub(super) road: Vec<Tread>,
    /// The vertices of each door selection.
    pub(super) doors: &'a BTreeMap<String, BTreeSet<u32>>,
    pub(super) points: Vec<[f64; 3]>,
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

/// The entrances of a building; None when it is longer or wider than any building.
pub(super) fn find(building: Building, budget: &Budget) -> Result<Option<Found>, TooMuchWork> {
    let Building {
        turn,
        mut parts,
        mut road,
        doors,
        mut points,
    } = building;
    for part in &mut parts {
        part.turned(turn);
    }
    for tread in &mut road {
        tread.turned(turn);
    }
    for point in &mut points {
        *point = turn.space(*point);
    }
    let Some(grid) = extent(points.iter()).and_then(|(low, high)| grid(low, high, budget)) else {
        return Ok(None);
    };
    let model = Model {
        grid,
        parts,
        road,
        budget,
    };

    let (mut entrances, before_doors) = model.doors(doors, &points)?;
    let mut enterable = false;
    for door in &entrances {
        enterable |= model.leads_to_a_floor(door)?;
    }
    let (openings, floor) = model.openings(&before_doors, entrances.is_empty())?;
    enterable |= openings.iter().any(|o| o.leads_in);
    entrances.extend(openings.into_iter().map(|o| o.entrance));
    for entrance in &mut entrances {
        entrance.at = turn.back().plane(entrance.at);
        entrance.dir = turn.back().plane(entrance.dir);
    }
    Ok(Some(Found {
        entrances,
        floor,
        enterable,
    }))
}

/// What the entrances are looked for with, turned so that most walls run along the axes.
struct Model<'a> {
    grid: Grid<'a>,
    parts: Vec<Part>,
    road: Vec<Tread>,
    budget: &'a Budget,
}

/// The cells at one height, with all doors shut.
struct Level {
    y: f64,
    /// The walls as they were cut.
    cuts: Vec<Vec<Point>>,
    walls: Vec<bool>,
    /// What a flood from outside reaches.
    outside: Vec<bool>,
}

impl Model<'_> {
    /// The cells of `polygons`.
    fn painted(&self, polygons: &[Vec<Point>]) -> Result<Vec<bool>, TooMuchWork> {
        let mut mask = vec![false; self.grid.cells()];
        for polygon in polygons {
            self.grid.paint(polygon, |cell, _| set(&mut mask, cell))?;
        }
        Ok(mask)
    }

    /// The outlines of what the parts have between two heights.
    fn between(&self, low: f64, high: f64) -> Result<Vec<Vec<Point>>, TooMuchWork> {
        let mut cuts = Vec::new();
        for part in &self.parts {
            self.budget.spend(part.size())?;
            cuts.push(part.between(low, high));
        }
        cuts.retain(|polygon| !polygon.is_empty());
        Ok(cuts)
    }

    fn level(&self, y: f64) -> Result<Level, TooMuchWork> {
        let cuts = self.between(y + WALL_M.0, y + WALL_M.1)?;
        let walls = self.painted(&cuts)?;
        let outside = self.grid.walk(&walls)?;
        Ok(Level {
            y,
            cuts,
            walls,
            outside,
        })
    }

    /// Whether the cell of `p` is in `mask`.
    fn is_in(&self, mask: &[bool], p: Point) -> bool {
        let cell = self.grid.cell_at(p);
        cell.is_some_and(|cell| is_set(mask, cell))
    }

    /// The doors that lead outside, the leaves of one door together, and the places just before them with the
    /// height of the sill.
    #[expect(clippy::type_complexity, reason = "two plain lists")]
    fn doors(
        &self,
        doors: &BTreeMap<String, BTreeSet<u32>>,
        points: &[[f64; 3]],
    ) -> Result<(Vec<Entrance>, Vec<(Point, f64)>), TooMuchWork> {
        let mut found: Vec<(usize, Leaf)> = doors
            .values()
            .filter_map(|door| Leaf::new(door, points))
            .enumerate()
            .collect();
        // every leaf is compared with every other one below
        self.budget.spend(found.len().saturating_mul(found.len()))?;
        // From the lowest door up: so only one level is in memory at a time.
        found.sort_by(|a, b| a.1.sill.total_cmp(&b.1.sill));
        let mut level: Option<Level> = None;
        let mut entrances = Vec::new();
        for (order, leaf) in found {
            let level = match level.take() {
                Some(same) if leaf.sill - same.y < SAME_LEVEL_M => level.insert(same),
                _ => level.insert(self.level(leaf.sill)?),
            };
            // Places in the wall beside a narrow recess tell nothing.
            let is_outside = |side: f64| {
                let all = leaf.places(side);
                let free: Vec<Point> = all
                    .into_iter()
                    .filter(|p| !self.is_in(&level.walls, *p))
                    .collect();
                let outside = free.iter().filter(|p| self.is_in(&level.outside, **p));
                free.len() >= MIN_FREE_PLACES
                    && count(outside.count()) > OUTSIDE_SHARE * count(free.len())
            };
            let side = match (is_outside(1.0), is_outside(-1.0)) {
                (true, false) => 1.0,
                (false, true) => -1.0,
                // a gate, or a door between two rooms
                _ => continue,
            };
            let mut entrance = leaf.entrance(side);
            entrance.stairs = self.has_stairs(&entrance, &level.outside)?;
            entrances.push((order, entrance, leaf.places(side)));
        }
        entrances.sort_by_key(|(order, ..)| *order);
        let before = entrances
            .iter()
            .flat_map(|(_, entrance, places)| places.map(|p| (p, entrance.sill)))
            .collect();
        let leaves = entrances.into_iter().map(|(_, entrance, _)| entrance);
        Ok((joined(leaves), before))
    }

    /// The openings without a door that lead in, and the height of the lowest floor. `before_doors` are the places
    /// just before the doors that lead outside, with the height of the sill. When nothing leads in, and
    /// `or_a_niche`, the niches: one for a door that does not open still tells where the front is.
    fn openings(
        &self,
        before_doors: &[(Point, f64)],
        or_a_niche: bool,
    ) -> Result<(Vec<Opening>, Option<f64>), TooMuchWork> {
        let middle = |t: &Tread| f64::midpoint(t.low, t.high);
        let floors: Vec<&Tread> = self
            .road
            .iter()
            .filter(|t| t.is_level() && middle(t) > FLOOR_M.0 && middle(t) < FLOOR_M.1)
            .collect();
        let whole: f64 = floors.iter().map(|t| area(&t.plan)).sum();
        if whole <= 0.0 {
            return Ok((Vec::new(), None));
        }
        let mean = floors
            .iter()
            .map(|t| middle(t) * area(&t.plan))
            .sum::<f64>()
            / whole;

        let level = self.level(mean)?;
        let roof = self.between(mean + ROOF_M.0, mean + ROOF_M.1)?;
        let sky = self.grid.flood(&self.painted(&roof)?)?;
        // Under a roof is also what a ring of walls or roof encloses.
        let covered: Vec<bool> = sky
            .iter()
            .zip(&level.walls)
            .map(|(sky, wall)| !sky && !wall)
            .collect();
        // The highest floor of each cell: some models have a second one just under it.
        let mut heights: Vec<Option<f64>> = vec![None; self.grid.cells()];
        for tread in floors {
            self.grid.paint(&tread.plan, |cell, p| {
                if let Some(height) = heights.get_mut(cell) {
                    let here = tread.height(p);
                    *height = Some(height.map_or(here, |other| other.max(here)));
                }
            })?;
        }
        let height = |cell: usize| heights.get(cell).copied().flatten();

        let rooms: Vec<usize> = (0..self.grid.cells())
            .filter(|cell| is_set(&covered, *cell) && !is_set(&level.outside, *cell))
            .collect();
        // Before a door of the same floor. One upstairs says nothing about a carport under it.
        let before_doors: BTreeSet<usize> = before_doors
            .iter()
            .filter_map(|(p, sill)| {
                let cell = self.grid.cell_at(*p)?;
                ((height(cell)? - sill).abs() <= FLOOR_AT_SILL_M).then_some(cell)
            })
            .collect();
        let reached: Vec<bool> = (0..self.grid.cells())
            .map(|cell| {
                height(cell).is_some() && is_set(&level.outside, cell) && is_set(&covered, cell)
            })
            .collect();
        let mut inside: Vec<f64> = rooms.iter().copied().filter_map(height).collect();
        let mut in_front = Vec::new();
        let mut places = self.grid.groups(&reached)?;
        places.retain(|place| {
            // A covered place that is smaller than the closed rooms may be a porch or lie under an eave.
            let is_small = place.len() < rooms.len();
            let floor = if is_small { &mut in_front } else { &mut inside };
            floor.extend(place.iter().copied().filter_map(height));
            !(is_small && place.iter().any(|cell| before_doors.contains(cell)))
        });

        let exits = Exits::new(
            &self.grid,
            self.budget,
            (&level.cuts, &level.walls),
            &level.outside,
            &covered,
            &heights,
        )?;
        let mut openings = exits.leading_in(&places)?;
        if openings.is_empty() && or_a_niche {
            openings = exits.niches(&places)?;
        }
        for Opening { entrance, .. } in &mut openings {
            entrance.stairs = self.has_stairs(entrance, &level.outside)?;
        }
        let floor = self
            .lowest_floor(inside)
            .or_else(|| self.lowest_floor(in_front));
        Ok((openings, floor))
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

    /// Whether the model has something to stand on in front of the entrance, clearly over the zero and under the
    /// sill: on the outer side and `outside` the shut building. The outline does not tell, as steps with a
    /// collision part of their own are inside it.
    fn has_stairs(&self, entrance: &Entrance, outside: &[bool]) -> Result<bool, TooMuchWork> {
        let steps = MIN_STEP_M..=entrance.sill - MIN_STEP_M;
        let near = self.near(entrance.at, STAIRS_WITHIN_M)?;
        self.budget.spend(near.len() * 17 * 17 * 3)?;
        let offsets = || (-8..=8).map(|i| f64::from(i) * STAIRS_WITHIN_M / 8.0);
        Ok(offsets().any(|dx| {
            offsets().any(|dz| {
                let p = (entrance.at.0 + dx, entrance.at.1 + dz);
                dx.hypot(dz) <= STAIRS_WITHIN_M
                    && dot((dx, dz), entrance.dir) > 0.0
                    && self.is_in(outside, p)
                    && near
                        .iter()
                        .any(|t| is_near(&t.plan, p, 0.0) && steps.contains(&t.height(p)))
            })
        }))
    }

    /// Whether there is a floor at the height of the sill just inside the door.
    fn leads_to_a_floor(&self, door: &Entrance) -> Result<bool, TooMuchWork> {
        let near = self.near(door.at, INSIDE_M + door.width)?;
        self.budget.spend(near.len() * 7 * 3 * 3)?;
        let along = (-door.dir.1, door.dir.0);
        Ok(DOOR_PARTS.iter().any(|part| {
            (0..=6).map(|i| f64::from(i) * INSIDE_M / 6.0).any(|way| {
                let beside = part * door.width;
                let p = (
                    door.at.0 - way * door.dir.0 + beside * along.0,
                    door.at.1 - way * door.dir.1 + beside * along.1,
                );
                near.iter().any(|tread| {
                    tread.is_level()
                        && is_near(&tread.plan, p, 0.0)
                        && (tread.height(p) - door.sill).abs() <= FLOOR_AT_SILL_M
                })
            })
        }))
    }

    fn near(&self, p: Point, within: f64) -> Result<Vec<&Tread>, TooMuchWork> {
        self.budget.spend(self.road.len() * 3)?;
        let near = |t: &&Tread| is_near(&t.plan, p, within);
        Ok(self.road.iter().filter(near).collect())
    }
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
        let corners: Vec<[f64; 3]> = door
            .iter()
            .filter_map(|i| points.get(usize::try_from(*i).ok()?).copied())
            .collect();
        let (low, high) = extent(corners.iter())?;
        let plan: Vec<Point> = corners.iter().map(|[x, _, z]| (*x, *z)).collect();
        let rect = smallest_rect(&solid(&plan))?;
        let width = 2.0 * rect.half.0;
        (at(&high, 1) - at(&low, 1) >= MIN_DOOR_M.0 && width >= MIN_DOOR_M.1).then_some(Leaf {
            centre: rect.centre,
            along: rect.along,
            width,
            sill: at(&low, 1),
        })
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

pub(super) fn is_set(mask: &[bool], cell: usize) -> bool {
    mask.get(cell) == Some(&true)
}

fn set(mask: &mut [bool], cell: usize) {
    if let Some(cell) = mask.get_mut(cell) {
        *cell = true;
    }
}

/// The grid for a model of this extent; None when that is larger than any building.
fn grid(low: [f64; 3], high: [f64; 3], budget: &Budget) -> Option<Grid<'_>> {
    if (0..3).any(|axis| at(&high, axis) - at(&low, axis) > MAX_EXTENT_M) {
        return None;
    }
    let low = (at(&low, 0) - MARGIN_M, at(&low, 2) - MARGIN_M);
    let high = (at(&high, 0) + MARGIN_M, at(&high, 2) + MARGIN_M);
    let coarse = (high.0 - low.0) * (high.1 - low.1) >= COARSE_FROM_M2;
    Grid::new(low, high, if coarse { COARSE_M } else { FINE_M }, budget)
}
