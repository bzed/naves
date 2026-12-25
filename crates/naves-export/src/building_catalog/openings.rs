// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The openings without a door: where one walks from the open under a roof and onto a floor.
//!
//! The shortest ways from the open air to every covered cell are measured. The first cell of floor on such a way
//! is an exit, and it leads in when ways go on over the floor behind it for a metre. Exits on one line are one
//! opening, also with posts between them. All shortest ways count, not one of them, so that the order in which the
//! cells are looked at does not matter.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap};

use naves_core::buildings::{Entrance, EntranceKind};
use naves_core::flat::{Point, dot, segment_distance};

use super::grid::{Budget, Grid, count, is_set};
use super::shape::TooMuchWork;

/// A narrower opening is none.
const MIN_OPENING_M: f64 = 0.8;
/// An opening leads in when there is floor this far behind it. Less is a niche, an eave or a beam.
const MIN_DEPTH_M: f64 = 1.0;
/// So much floor is enough on a part of an opening, as in front of a partition.
const MIN_PARTLY_M: f64 = 0.6;
/// The floor may begin this far behind the edge of the roof.
const MAX_BARE_M: f64 = 2.0;
/// The exits of one opening are at most this far apart: so wide is a post.
const POST_M: f64 = 1.0;
/// The exits of an opening are on a line that is at least this long. The jambs may be up to a cell further out.
const MIN_LINE_M: f64 = 0.4;
/// The end of an opening is a wall this near to its last exit.
const JAMB_M: f64 = 0.75;
/// An opening is no second one when its middle is this near to a wider one that faces about the same way.
const SAME_OPENING_M: f64 = 0.8;
/// Cells within so many steps from a line belong to it.
const LINE_CELLS: f64 = 1.25;
/// Openings face one of so many directions. Those along the axes, so along most walls, are preferred: the others
/// need a line that is longer by this factor.
const DIRECTIONS: u32 = 24;
const SLANTED: f64 = 0.8;
/// The way out of an exit differs less than 60 degrees from the direction of its opening.
const FACING: f64 = 0.5;
/// Where the jambs of an opening are looked for: so many cells before and behind the exits.
const JAMB_ROWS: [f64; 7] = [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
/// More steps than any post is wide.
const MAX_STEPS: u32 = 20;
/// The costs of a step to the next cell and across a corner, about 1 to the root of 2.
const STRAIGHT: u32 = 5;
const DIAGONAL: u32 = 7;
/// The work for one exit and direction, see [`Budget`].
const LINE_WORK: usize = 40;

/// An opening without a door.
pub(super) struct Opening {
    pub(super) entrance: Entrance,
    /// Whether there is floor behind it, or only a niche.
    pub(super) leads_in: bool,
}

/// The outlines of the walls over the floors from this height on.
pub(super) type WallsOver = (f64, Vec<Vec<Point>>);

/// A cell where the floor begins.
struct Exit {
    cell: usize,
    at: Point,
    /// The unit vector to the open.
    out: Point,
    /// How far the floor goes on behind it.
    depth: f64,
}

/// All exits of a building.
pub(super) struct Exits<'a> {
    grid: &'a Grid<'a>,
    budget: &'a Budget,
    walls: &'a [WallsOver],
    is_wall: &'a [bool],
    heights: &'a [Option<f64>],
    /// By cell.
    cells: Vec<Option<Exit>>,
}

/// What is known of the shortest ways from the open to a cell.
#[derive(Clone, Copy)]
struct Way {
    /// The length.
    cost: u32,
    /// Where they begin, on average.
    from: Point,
    /// Whether all of them have crossed a floor before the cell.
    on_floor: bool,
    /// The length of the longest shortest way that goes through the cell.
    onwards: u32,
}

impl<'a> Exits<'a> {
    /// `walls` are the outlines of the walls, by the height of the floor they stand on, and their cells, `outside`
    /// what is reached with all doors shut, `covered` what is under a roof, and `heights` the heights of the floors;
    /// all but the outlines have a value for each cell.
    pub(super) fn new(
        grid: &'a Grid<'a>,
        budget: &'a Budget,
        (walls, is_wall): (&'a [WallsOver], &'a [bool]),
        outside: &[bool],
        covered: &[bool],
        heights: &'a [Option<f64>],
    ) -> Result<Exits<'a>, TooMuchWork> {
        budget.spend(grid.cells() * 3 * 8)?;
        let has_floor = |cell: usize| heights.get(cell).is_some_and(Option::is_some);
        let is_open = |cell: usize| is_set(outside, cell) && !is_set(covered, cell);
        let (order, mut ways) = shortest_ways(grid, outside, is_open);

        // From the open inwards: where the ways come from.
        let mut is_exit = vec![false; ways.len()];
        for &cell in &order {
            let Some(cost) = cost(&ways, cell) else {
                continue;
            };
            let mut count = 0.0;
            let mut from = (0.0, 0.0);
            let mut on_floor = true;
            for (before, step) in neighbours(grid, outside, cell) {
                let Some(way) = ways.get(before).copied().flatten() else {
                    continue;
                };
                if way.cost + step == cost {
                    count += 1.0;
                    from = (from.0 + way.from.0, from.1 + way.from.1);
                    on_floor &= way.on_floor || has_floor(before) && !is_open(before);
                }
            }
            if count > 0.0
                && let Some(Some(way)) = ways.get_mut(cell)
            {
                way.from = (from.0 / count, from.1 / count);
                way.on_floor = on_floor;
                if let Some(exit) = is_exit.get_mut(cell) {
                    *exit = has_floor(cell) && !on_floor;
                }
            }
        }
        // And back: how far they go on. Only over a floor, as an eave without one leads nowhere.
        for &cell in order.iter().rev() {
            let Some(way) = ways.get(cell).copied().flatten() else {
                continue;
            };
            if !has_floor(cell) {
                continue;
            }
            for (before, step) in neighbours(grid, outside, cell) {
                if let Some(Some(other)) = ways.get_mut(before)
                    && other.cost + step == way.cost
                {
                    other.onwards = other.onwards.max(way.onwards);
                }
            }
        }

        let length = |cost: u32| f64::from(cost) / f64::from(STRAIGHT) * grid.step;
        let exits = ways.iter().zip(is_exit).enumerate();
        let exits = exits.map(|(cell, (way, is_exit))| {
            let way = way.filter(|way| is_exit && length(way.cost) <= MAX_BARE_M)?;
            let at = grid.centre(cell);
            let out = (way.from.0 - at.0, way.from.1 - at.1);
            let far = out.0.hypot(out.1);
            // A strip that is open to both sides has no way out that is the nearest.
            (far > grid.step / 2.0).then(|| Exit {
                cell,
                at,
                out: (out.0 / far, out.1 / far),
                depth: length(way.onwards.saturating_sub(way.cost)),
            })
        });
        Ok(Exits {
            cells: exits.collect(),
            grid,
            budget,
            walls,
            is_wall,
            heights,
        })
    }

    /// The openings of `places`, which are connected cells of floor, that lead in.
    pub(super) fn leading_in(&self, places: &[Vec<usize>]) -> Result<Vec<Opening>, TooMuchWork> {
        self.openings(places, (MIN_PARTLY_M, MIN_DEPTH_M), true)
    }

    /// The openings of `places` that end at a wall, however shallow they are.
    pub(super) fn niches(&self, places: &[Vec<usize>]) -> Result<Vec<Opening>, TooMuchWork> {
        self.openings(places, (0.0, 0.0), false)
    }

    /// All exits of an opening have the first of the two depths behind them, and one has the second.
    fn openings(
        &self,
        places: &[Vec<usize>],
        (partly, deep): (f64, f64),
        leads_in: bool,
    ) -> Result<Vec<Opening>, TooMuchWork> {
        let mut openings = Vec::new();
        for place in places {
            let mut exits: Vec<&Exit> = place
                .iter()
                .filter_map(|cell| self.cells.get(*cell)?.as_ref())
                .filter(|exit| exit.depth >= partly - 1e-6)
                .filter(|exit| leads_in || self.ends_at_a_wall(exit))
                .collect();
            let mut found: Vec<Entrance> = Vec::new();
            // The longest line of exits first, then the longest of what is left.
            while let Some(line) = self.longest_line(&exits)? {
                let used: BTreeSet<usize> = line.exits.iter().map(|exit| exit.cell).collect();
                exits.retain(|exit| !used.contains(&exit.cell));
                // One is enough: all ways into a room beside the opening go around the same corner.
                if !line.exits.iter().any(|e| e.depth >= deep - 1e-6) {
                    continue;
                }
                let entrance = self.entrance(&line)?;
                if entrance.width >= MIN_OPENING_M && !found.iter().any(|e| is_same(e, &entrance)) {
                    found.push(entrance);
                }
            }
            openings.extend(
                found
                    .into_iter()
                    .map(|entrance| Opening { entrance, leads_in }),
            );
        }
        Ok(openings)
    }

    /// Whether the way in ends at a wall. It does not under a beam.
    fn ends_at_a_wall(&self, exit: &Exit) -> bool {
        (1..=3).map(f64::from).any(|cells| {
            let way = exit.depth + cells * self.grid.step;
            let p = (exit.at.0 - way * exit.out.0, exit.at.1 - way * exit.out.1);
            let cell = self.grid.cell_at(p);
            cell.is_some_and(|cell| is_set(self.is_wall, cell))
        })
    }

    /// The line of exits that is the longest and faces the open; None when all are too short for an opening.
    fn longest_line<'e>(&self, exits: &[&'e Exit]) -> Result<Option<Line<'e>>, TooMuchWork> {
        self.budget
            .spend(exits.len() * angles().count() * LINE_WORK)?;
        let step = self.grid.step;
        let mut best: Option<(f64, Line)> = None;
        for (dir, weight) in angles() {
            // Each exit is on all lines that it is near to: (number of the line, place on it, exit).
            let mut lines: Vec<(f64, f64, &Exit)> = Vec::new();
            for exit in exits.iter().filter(|e| dot(e.out, dir) >= FACING) {
                let to = self.grid.off_middle(exit.at);
                let (across, on) = (dot(to, dir) / step, dot(to, (-dir.1, dir.0)));
                for by in [-2.0, -1.0, 0.0, 1.0, 2.0] {
                    let line = across.round() + by;
                    if (across - line).abs() <= LINE_CELLS {
                        // plus zero, as a minus zero is sorted apart
                        lines.push((line + 0.0, on, *exit));
                    }
                }
            }
            lines.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            for line in lines.chunk_by(|a, b| a.0.total_cmp(&b.0).is_eq()) {
                for part in line.chunk_by(|a, b| self.is_one_opening(a, b, dir)) {
                    let (Some(first), Some(last)) = (part.first(), part.last()) else {
                        continue;
                    };
                    let length = last.1 - first.1 + step;
                    let longer = best
                        .as_ref()
                        .is_none_or(|(score, _)| length * weight > *score + 1e-6);
                    if length >= MIN_LINE_M && longer {
                        let exits = part.iter().map(|(.., exit)| *exit).collect();
                        best = Some((length * weight, Line { dir, exits }));
                    }
                }
            }
        }
        Ok(best.map(|(_, line)| line))
    }

    /// Whether nothing or only a post is between two exits that follow each other on a line: one can walk from the
    /// one to the other behind it.
    fn is_one_opening(&self, a: &(f64, f64, &Exit), b: &(f64, f64, &Exit), dir: Point) -> bool {
        let step = self.grid.step;
        let gap = b.1 - a.1;
        if gap <= 1.5 * step {
            return true;
        }
        let (from, to) = (a.2.at, b.2.at);
        let steps = |length: f64| {
            (0..=MAX_STEPS)
                .map(f64::from)
                .take_while(move |i| i * step <= length)
        };
        gap <= POST_M
            && steps(POST_M).any(|behind| {
                steps(gap).all(|i| {
                    let part = i * step / gap;
                    let p = (
                        from.0 + part * (to.0 - from.0) - behind * step * dir.0,
                        from.1 + part * (to.1 - from.1) - behind * step * dir.1,
                    );
                    let cell = self.grid.cell_at(p);
                    cell.is_some_and(|cell| !is_set(self.is_wall, cell))
                })
            })
    }

    /// The opening with these exits, still without stairs.
    fn entrance(&self, line: &Line) -> Result<Entrance, TooMuchWork> {
        let dir = line.dir;
        let along = (-dir.1, dir.0);
        let on: Vec<f64> = line.exits.iter().map(|e| dot(e.at, along)).collect();
        let depth = line.exits.iter().map(|e| dot(e.at, dir)).sum::<f64>() / count(on.len());
        let mut sills: Vec<f64> = line
            .exits
            .iter()
            .filter_map(|e| self.heights.get(e.cell).copied().flatten())
            .collect();
        sills.sort_by(f64::total_cmp);
        let sill = sills.get(sills.len() / 2).copied().unwrap_or_default();
        // The walls over the floor of the opening.
        let over = self.walls.partition_point(|(height, _)| *height <= sill);
        let walls = self.walls.get(over.saturating_sub(1));
        let walls = walls.map_or(&[][..], |(_, walls)| walls);
        let low = self.jamb(&on, -1.0, (depth, dir), walls)?;
        let high = self.jamb(&on, 1.0, (depth, dir), walls)?;
        let middle = f64::midpoint(low, high);
        Ok(Entrance {
            at: (
                middle * along.0 + depth * dir.0,
                middle * along.1 + depth * dir.1,
            ),
            dir,
            width: high - low,
            sill,
            stairs: false,
            kind: EntranceKind::Opening,
        })
    }

    /// Where an opening ends on one `side` (-1 or 1): at the wall that leaves the least room, or half a cell after
    /// the last exit. The cells alone do not tell, as walls are painted half a cell too thick. `on` are the places
    /// of the exits along the wall, ascending; `depth` is where they are in the direction `dir`.
    fn jamb(
        &self,
        on: &[f64],
        side: f64,
        (depth, dir): (f64, Point),
        walls: &[Vec<Point>],
    ) -> Result<f64, TooMuchWork> {
        let step = self.grid.step;
        // From here on in units towards the side: the last exits without a post between them.
        let mut last: Vec<f64> = on.iter().map(|v| v * side).collect();
        last.sort_by(|a, b| b.total_cmp(a));
        let end = last.first().copied().unwrap_or_default();
        let pairs = last.iter().zip(last.iter().skip(1));
        let start = pairs
            .take_while(|(a, b)| *a - *b <= 1.5 * step)
            .last()
            .map_or(end, |(_, b)| *b);
        let from = f64::midpoint(start, end);

        let along = (-dir.1 * side, dir.0 * side);
        let corners: usize = walls.iter().map(Vec::len).sum();
        self.budget.spend(corners * JAMB_ROWS.len())?;
        let mut nearest = f64::INFINITY;
        for row in JAMB_ROWS {
            let out = depth + row * step;
            let p = (from * along.0 + out * dir.0, from * along.1 + out * dir.1);
            for wall in walls {
                let at = way_to(wall, p, along).map_or(f64::INFINITY, |way| from + way);
                if (at - end).abs() <= JAMB_M {
                    nearest = nearest.min(at);
                }
            }
        }
        Ok(side
            * if nearest.is_finite() {
                nearest
            } else {
                end + step / 2.0
            })
    }
}

/// Exits side by side, ascending along the wall, that face `dir`.
struct Line<'e> {
    dir: Point,
    exits: Vec<&'e Exit>,
}

/// The directions that openings face, those along the axes first, each with its weight.
fn angles() -> impl Iterator<Item = (Point, f64)> {
    let axes = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    let slanted = (0..DIRECTIONS).filter(|i| i % (DIRECTIONS / 4) != 0);
    let slanted = slanted.map(|i| {
        let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / f64::from(DIRECTIONS)).sin_cos();
        ((cos, sin), SLANTED)
    });
    axes.map(|dir| (dir, 1.0)).into_iter().chain(slanted)
}

/// Whether `other`, the narrower one, is a part of the opening `wide` once more.
fn is_same(wide: &Entrance, other: &Entrance) -> bool {
    let along = (-wide.dir.1, wide.dir.0);
    let end = |by: f64| {
        (
            wide.at.0 + by * wide.width / 2.0 * along.0,
            wide.at.1 + by * wide.width / 2.0 * along.1,
        )
    };
    dot(wide.dir, other.dir) > FACING
        && segment_distance(other.at, end(-1.0), end(1.0)) <= SAME_OPENING_M
}

/// How far it is from `p` in the direction `dir` to the convex `polygon` (counter-clockwise); None when it is not
/// there.
fn way_to(polygon: &[Point], p: Point, dir: Point) -> Option<f64> {
    let (mut enter, mut leave) = (0.0_f64, f64::INFINITY);
    for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        // the way out of the polygon over this side
        let out = (b.1 - a.1, a.0 - b.0);
        let beyond = dot((p.0 - a.0, p.1 - a.1), out);
        let speed = dot(dir, out);
        if speed.abs() <= f64::EPSILON {
            if beyond > 0.0 {
                return None;
            }
        } else if speed < 0.0 {
            enter = enter.max(beyond / -speed);
        } else {
            leave = leave.min(-beyond / speed);
        }
    }
    (enter <= leave).then_some(enter)
}

/// The length of the shortest ways to a cell; None when there is none.
fn cost(ways: &[Option<Way>], cell: usize) -> Option<u32> {
    ways.get(cell)?.map(|way| way.cost)
}

/// The cells that one can step to from `cell` over `passable` ones, with the cost: across a corner only when both
/// cells beside it are free.
fn neighbours(grid: &Grid, passable: &[bool], cell: usize) -> impl Iterator<Item = (usize, u32)> {
    let free = |dx: isize, dz: isize| {
        let other = grid.offset(cell, dx, dz)?;
        is_set(passable, other).then_some(other)
    };
    let sides = [(1, 0), (0, 1), (-1, 0), (0, -1)].map(|(dx, dz)| Some((free(dx, dz)?, STRAIGHT)));
    let corners = [(1, 1), (-1, 1), (-1, -1), (1, -1)].map(|(dx, dz)| {
        let both = free(dx, 0).and(free(0, dz)).is_some();
        Some((free(dx, dz).filter(|_| both)?, DIAGONAL))
    });
    sides.into_iter().chain(corners).flatten()
}

/// The length of the shortest way from the open to each cell of `outside`, and the cells that are not open by that
/// length.
fn shortest_ways(
    grid: &Grid,
    outside: &[bool],
    is_open: impl Fn(usize) -> bool,
) -> (Vec<usize>, Vec<Option<Way>>) {
    let mut ways: Vec<Option<Way>> = vec![None; grid.cells()];
    let way = |cost: u32, cell: usize| Way {
        cost,
        from: grid.centre(cell),
        on_floor: false,
        onwards: cost,
    };
    let mut next = BinaryHeap::new();
    for cell in (0..grid.cells()).filter(|cell| is_open(*cell)) {
        if let Some(open) = ways.get_mut(cell) {
            *open = Some(way(0, cell));
        }
        if neighbours(grid, outside, cell).any(|(other, _)| !is_open(other)) {
            next.push(Reverse((0, cell)));
        }
    }
    let mut order = Vec::new();
    while let Some(Reverse((length, cell))) = next.pop() {
        if cost(&ways, cell) != Some(length) {
            continue;
        }
        if length > 0 {
            order.push(cell);
        }
        for (other, step) in neighbours(grid, outside, cell) {
            let length = length + step;
            if let Some(known) = ways.get_mut(other)
                && known.is_none_or(|way| length < way.cost)
            {
                *known = Some(way(length, other));
                next.push(Reverse((length, other)));
            }
        }
    }
    (order, ways)
}
