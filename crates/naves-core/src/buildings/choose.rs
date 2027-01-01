// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who of a village or a town stays (design 6.4): the ground that the budget of a group is made of, and the choice
//! itself.
//!
//! The map is smaller than the ground it shows, but a building keeps its real size, so a town has room for only a part
//! of its buildings. The choice is made in the map frame: the outlines of the provisional models stand at their scaled
//! places and in their real size, and every distance between two buildings is the map's. What is real is the area of a
//! building ([`Site::area_m2`]) and its front, which are the same on the map as in reality.

use std::collections::BTreeMap;

use super::sides::{Foot, SideId};
use super::{BuildingId, BuildingModel, Role, Site};
use crate::flat::{LIMIT, Point, Rect, push};
use crate::smooth::WaterTest;

/// The side of a cell of the grid the ground is measured on, in map metres. At 2 m a 10 x 10 m house comes out 5.2 %
/// small, more than the 5 % the figures of the design are compared within, so the cells are 1 m: they are then 4.7 %
/// small, and the work stays linear in the cells.
const CELL_M: f64 = 1.0;
/// A building grows by this much, in real metres, before the grounds of a group are joined.
const GROW_M: f64 = 25.0;
/// The joined ground shrinks by this much, in real metres.
const SHRINK_M: f64 = 15.0;
/// The grid reaches this far beyond the box of the buildings of a group, in map metres: one more than the growth, and
/// one cell beyond that, so that the cells just outside the grown ground are on the grid. Without the last cell the
/// grown ground reaches the edge of the grid, where nothing outside it is left to shrink it from.
const MARGIN_M: f64 = 26.0;
/// The most cells the grid of a group may have. A group whose box wants more is measured with coarser cells, which
/// keeps the largest group in the tens of megabytes.
const MOST_CELLS: usize = 4_194_304;
/// The cost of a cell that is no source: more than any squared distance on a grid of [`MOST_CELLS`] cells, so a value
/// that came from one never wins against a real one, and no difference of two infinities turns into a value that is no
/// number. A finite one is used for that reason, not `f64::INFINITY`.
const NO_SOURCE: f64 = 1.0e12;

/// The built-up ground of the buildings `members` of `sites`, in square map metres: the rectangles of the real
/// buildings at their scaled places and in their real size, each grown by 25 m, joined, the whole shrunk by 15 m, less
/// the water (design 6.4, rule 1).
///
/// Measured on a grid of cells 1 m a side over the box of the buildings grown by 26 m and one cell more, with two exact
/// Euclidean distance transforms in cells: a cell is of the grown ground when its middle is at most 25 m from the
/// nearest cell of a building, and of the built-up ground when it is more than 15 m from the nearest cell outside the
/// grown ground. A cell whose middle is in water is none of it. The cells are coarsened where a box would need more
/// than four million of them.
///
/// 0 for no building, for members that are no site, and for a box of buildings that is not on the map or that no grid
/// can hold. A building that is a whole map wide is measured, not refused: the cells are coarsened until they fit.
#[must_use]
pub fn built_up_m2(sites: &[Site], members: &[usize], water: WaterTest<'_>) -> f64 {
    let Some(grid) = Grid::of(sites, members) else {
        return 0.0;
    };
    let mut ground = vec![NO_SOURCE; grid.len()];
    for &i in members {
        if let Some(site) = sites.get(i) {
            grid.mark(&site.rect, &mut ground);
        }
    }
    // the ground of the buildings, grown, and then what of it stays when it is shrunk again: the sources of the second
    // transform are the cells outside it
    distance_sq(&mut ground, grid.wide, grid.tall);
    let grown = (GROW_M / grid.cell).powi(2);
    for cost in &mut ground {
        *cost = if *cost <= grown { NO_SOURCE } else { 0.0 };
    }
    distance_sq(&mut ground, grid.wide, grid.tall);
    let kept = (SHRINK_M / grid.cell).powi(2);
    let mut cells = 0_usize;
    for (at, cost) in ground.iter().enumerate() {
        if *cost > kept && !water(grid.middle(at)) {
            cells += 1;
        }
    }
    to_f64(cells) * grid.cell * grid.cell
}

/// The grid a group is measured on.
struct Grid {
    /// Where the first cell starts, in map metres.
    low: Point,
    /// The side of a cell, in map metres.
    cell: f64,
    /// The cells across and up.
    wide: usize,
    tall: usize,
}

impl Grid {
    /// The grid over the box of the buildings `members`, grown by [`MARGIN_M`], with cells coarsened until they fit
    /// [`MOST_CELLS`]. None for no building on the map.
    fn of(sites: &[Site], members: &[usize]) -> Option<Grid> {
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut any = false;
        for &i in members {
            let Some(site) = sites.get(i) else {
                continue;
            };
            let corners = site.rect.corners();
            if !corners.iter().all(|p| on_map(*p)) {
                continue;
            }
            for &(x, y) in &corners {
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            any = true;
        }
        if !any {
            return None;
        }
        let (across, up) = (
            high.0 - low.0 + 2.0 * MARGIN_M + 2.0 * CELL_M,
            high.1 - low.1 + 2.0 * MARGIN_M + 2.0 * CELL_M,
        );
        let mut cell = CELL_M;
        loop {
            let (wide, tall) = (count(across, cell)?, count(up, cell)?);
            if wide
                .checked_mul(tall)
                .is_some_and(|cells| cells <= MOST_CELLS)
            {
                return Some(Grid {
                    low: (low.0 - MARGIN_M - CELL_M, low.1 - MARGIN_M - CELL_M),
                    cell,
                    wide,
                    tall,
                });
            }
            cell *= 2.0;
            if !cell.is_finite() {
                return None;
            }
        }
    }

    fn len(&self) -> usize {
        self.wide * self.tall
    }

    /// Where cell `at` of the grid is, counted along the rows.
    fn middle(&self, at: usize) -> Point {
        let wide = self.wide.max(1);
        let (col, row) = (to_f64(at % wide), to_f64(at / wide));
        (
            self.low.0 + (col + 0.5) * self.cell,
            self.low.1 + (row + 0.5) * self.cell,
        )
    }

    /// Marks the cells the rectangle stands on as sources: those whose middle is inside it, and for a rectangle
    /// smaller than a cell the one its middle is in.
    fn mark(&self, rect: &crate::flat::Rect, ground: &mut [f64]) {
        let corners = rect.corners();
        if !corners.iter().all(|p| on_map(*p)) {
            return;
        }
        // the box of the corners: a turned rectangle reaches further than its half sides
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in &corners {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let first = (self.column(low.0), self.row(low.1));
        let last = (self.column(high.0), self.row(high.1));
        let mut inside = false;
        for col in first.0..=last.0 {
            for row in first.1..=last.1 {
                let at = row * self.wide + col;
                if rect.contains(self.middle(at))
                    && let Some(cost) = ground.get_mut(at)
                {
                    *cost = 0.0;
                    inside = true;
                }
            }
        }
        if !inside {
            let at = self.row(rect.centre.1) * self.wide + self.column(rect.centre.0);
            if let Some(cost) = ground.get_mut(at) {
                *cost = 0.0;
            }
        }
    }

    /// The column of the map metre `x`.
    fn column(&self, x: f64) -> usize {
        index((x - self.low.0) / self.cell, self.wide)
    }

    /// The row of the map metre `y`.
    fn row(&self, y: f64) -> usize {
        index((y - self.low.1) / self.cell, self.tall)
    }
}

/// Whether a point is on the map at all, as every coordinate of the input has to be.
fn on_map((x, y): Point) -> bool {
    x.is_finite() && y.is_finite() && x.abs() <= LIMIT && y.abs() <= LIMIT
}

/// How many cells of `cell` metres hold `extent` metres, at least one. None for a value that is no number or that no
/// grid of any length can hold.
fn count(extent: f64, cell: f64) -> Option<usize> {
    let cells = (extent / cell).ceil();
    if !cells.is_finite() || cells < 1.0 || cells > 1.0e9 {
        return None;
    }
    let cells = index(cells, MOST_CELLS);
    (cells > 0).then_some(cells)
}

/// The cell of `offset` cells from the start, kept within `count` cells.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to a range far inside i64"
)]
fn index(offset: f64, count: usize) -> usize {
    let at = if offset.is_finite() {
        offset.floor().clamp(0.0, 1.0e9) as i64
    } else {
        0
    };
    let last = i64::try_from(count.saturating_sub(1)).unwrap_or(i64::MAX);
    usize::try_from(at.min(last)).unwrap_or(0)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a cell index is at most MOST_CELLS, far inside the whole numbers of f64"
)]
fn to_f64(i: usize) -> f64 {
    i as f64
}

/// The exact squared Euclidean distance transform of a sampled function, in cells, after Felzenszwalb and Huttenlocher
/// ("Distance Transforms of Sampled Functions", 2012): a pass over the columns and one over the rows, each in time
/// linear in the line, so the whole in time linear in the cells.
///
/// `f` holds the cost of a source at each of the `wide * tall` cells, [`NO_SOURCE`] where there is none, and gets the
/// least cost of a source plus the squared distance to it, in cells.
#[expect(
    clippy::indexing_slicing,
    reason = "every index is a cell of a line whose length bounds it"
)]
fn distance_sq(f: &mut [f64], wide: usize, tall: usize) {
    if wide == 0 || tall == 0 || f.len() < wide * tall {
        return;
    }
    let longest = wide.max(tall);
    let mut line = vec![0.0; longest];
    let mut out = vec![0.0; longest];
    let mut where_of = vec![0_usize; longest];
    let mut meets = vec![0.0; longest + 1];
    for col in 0..wide {
        for row in 0..tall {
            line[row] = f[row * wide + col];
        }
        transform_1d(&line[..tall], &mut out[..tall], &mut where_of, &mut meets);
        for row in 0..tall {
            f[row * wide + col] = out[row];
        }
    }
    for row in 0..tall {
        let at = row * wide;
        line[..wide].copy_from_slice(&f[at..at + wide]);
        transform_1d(&line[..wide], &mut out[..wide], &mut where_of, &mut meets);
        f[at..at + wide].copy_from_slice(&out[..wide]);
    }
}

/// The transform of one line, in place into `out`: `out[q]` is the least cost of a source plus the squared distance to
/// it, over the line.
#[expect(
    clippy::indexing_slicing,
    reason = "every index is a cell of a line whose length bounds it"
)]
fn transform_1d(costs: &[f64], out: &mut [f64], where_of: &mut [usize], meets: &mut [f64]) {
    let len = costs.len();
    if len == 0 || out.len() < len || where_of.len() < len || meets.len() < len + 1 {
        return;
    }
    // the parabolas of the lower envelope, from the left
    let mut top = 0;
    where_of[0] = 0;
    meets[0] = f64::NEG_INFINITY;
    meets[1] = f64::INFINITY;
    for at in 1..len {
        let mut cross = meet(costs[where_of[top]], where_of[top], costs[at], at);
        while top > 0 && cross <= meets[top] {
            top -= 1;
            cross = meet(costs[where_of[top]], where_of[top], costs[at], at);
        }
        top += 1;
        where_of[top] = at;
        meets[top] = cross;
        meets[top + 1] = f64::INFINITY;
    }
    let mut top = 0;
    for (at, slot) in out.iter_mut().enumerate().take(len) {
        while meets[top + 1] < to_f64(at) {
            top += 1;
        }
        let apart = to_f64(at) - to_f64(where_of[top]);
        *slot = apart * apart + costs[where_of[top]];
    }
}

/// Where the parabolas `f[p] + (x - p)²` and `f[q] + (x - q)²` meet.
fn meet(fp: f64, p: usize, fq: f64, q: usize) -> f64 {
    let (p, q) = (to_f64(p), to_f64(q));
    ((fq + q * q) - (fp + p * p)) / (2.0 * q - 2.0 * p)
}

// ---- who stays (design 6.4, rules 1 to 9) ---------------------------------------------------------------------------

/// The share of the budget that is for main buildings; the rest is for outbuildings (design 6.4, rule 4).
const MAIN_PART: f64 = 0.8;
/// The gap the rules keep between two main buildings of a side, in real metres (design 6.4, rule 5 and 6.3 rule 4 (d)).
pub const GAP_M: f64 = 4.0;
/// How near another main building or a landmark must stand for a main building to be allowed to go for the budget
/// (rule 2), in metres between their outlines at their scaled places.
const CROWDED_M: f64 = 10.0;
/// How near a main building that stays must stand for an outbuilding to stay beside it (rule 6), in metres between
/// their outlines.
const BESIDE_M: f64 = 25.0;
/// How many outbuildings of one main building stay (rule 6).
const BESIDE_EACH: usize = 2;
/// What two lengths may differ by and still be called the same, in metres.
const SAME_M: f64 = 1e-9;

/// The side of the outline of a building that faces its street, in real metres: its long one, as a row of design 6.7
/// stands them (the side of a model's rectangle along the street).
#[must_use]
pub fn front_m(rect: &Rect) -> f64 {
    2.0 * rect.half.0.max(rect.half.1)
}

/// The ground the outline of a building covers, in square metres of the map.
fn outline_m2(rect: &Rect) -> f64 {
    4.0 * rect.half.0.max(0.0) * rect.half.1.max(0.0)
}

/// How long fronts stand side by side with the gaps between them, in map metres: what the length of a side of a street
/// holds (design 6.4, rules 5 and 8).
fn row_length(fronts: impl Iterator<Item = f64>, gap_m: f64) -> f64 {
    let mut count = 0_usize;
    let mut sum = 0.0;
    for front in fronts {
        sum += front;
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        sum + gap_m * to_f64(count.saturating_sub(1))
    }
}

/// A building of a village or a town that may stay or go (design 6.4).
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// The index of the building in the sites of the group.
    pub site: usize,
    /// The part it plays.
    pub role: Role,
    /// Whether the user asked for it: such a one always stays (rule 1).
    pub wanted: bool,
    /// The rectangle of its provisional model (design 6.5) at its scaled place: a map position, real metres around it.
    pub outline: Rect,
    /// The side of it along the street it stands beside, in real metres.
    pub front_m: f64,
    /// The side of the street it stands on; `None` for the yard of its block.
    pub foot: Option<Foot>,
}

/// Who of a village or a town stays (design 6.4). One call is one group.
///
/// Landmarks and the buildings the user asked for always stay, and count against `budget_m2` first (rule 1). Of what is
/// left, 80 % is for main buildings and 20 % for outbuildings (rule 4). A main building may go for the budget only
/// while another main building or a landmark that stays stands within 10 m of it (rule 2). Each side of a street gets as
/// much of the main budget as its real ground area is of the group's, but never more than its length holds and never
/// more than it needs; what it cannot use goes to the others in proportion (rule 3). Within a side the one whose loss
/// costs least goes, `sqrt(real area)` times the free length it would leave (rule 4); a side longer than its street
/// thins by the same cost even where nobody is crowded and even under the budget (rule 5). An outbuilding stays beside a
/// main building that stays, at most two of it, the nearest first, until 20 % of the budget is used (rule 6). When the
/// group is under its budget, nothing goes for it (rule 7).
///
/// The budget counts the outlines of the provisional models, in square metres of the map; the shares of the sides and
/// the cost of a loss count the real ground of the buildings. A building of which a number is not finite, or beyond
/// [`LIMIT`], goes unless it is a landmark or the user asked for it (rule 9), and the answer does not depend on the
/// order of `cands`.
#[must_use]
pub fn choose(
    cands: &[Candidate],
    sites: &[Site],
    budget_m2: f64,
    side_len_m: &BTreeMap<SideId, f64>,
    min_gap_m: f64,
) -> Vec<bool> {
    let mut choice = Choice::new(cands, sites, min_gap_m, vec![true; cands.len()]);
    choice.thin(budget_m2, side_len_m);
    choice.keeps
}

/// The same for a group whose sides changed after [`choose`] (design 6.4, rule 8): first a side longer than its street
/// loses by rule 5, then what is free of the main budget goes back to the main buildings that are out, the one whose
/// loss costs most first, as long as the budget and the length of its side hold it; then the outbuildings are chosen
/// once more by rule 6.
///
/// `chosen` is what [`choose`] answered. A building of no ground is left out: it changes no figure, and the handing out
/// would not end.
pub fn settle(
    chosen: &mut [bool],
    cands: &[Candidate],
    sites: &[Site],
    budget_m2: f64,
    side_len_m: &BTreeMap<SideId, f64>,
    min_gap_m: f64,
) {
    let keeps: Vec<bool> = (0..cands.len())
        .map(|i| chosen.get(i).copied().unwrap_or(true))
        .collect();
    let mut choice = Choice::new(cands, sites, min_gap_m, keeps);
    choice.hand_out(budget_m2, side_len_m);
    for (i, slot) in chosen.iter_mut().enumerate().take(cands.len()) {
        if let Some(kept) = choice.keeps.get(i) {
            *slot = *kept;
        }
    }
}

/// The side of a street, or the yard of a block: what a group is thinned by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Side {
    /// One side of one stretch, by [`SideId`].
    Street(SideId),
    /// The main buildings and landmarks of a group that stand beside no street.
    Yard,
}

/// A side and the buildings that stand on it.
struct Standing {
    key: Side,
    /// The candidates of the side, in the order along the street from its start; the yard has none.
    members: Vec<usize>,
    /// How long the side is, in map metres; `None` when it has no length or its length is unknown.
    len: Option<f64>,
}

/// Who of a group stays: what the rules of design 6.4 work on.
struct Choice<'a> {
    cands: &'a [Candidate],
    sites: &'a [Site],
    /// The gap the rules keep between two buildings of a side, in metres.
    gap_m: f64,
    /// For each candidate, whether it stays.
    keeps: Vec<bool>,
    /// For each candidate, the main buildings and landmarks within [`CROWDED_M`] of it.
    near: Vec<Vec<usize>>,
    /// How many of those still stay.
    crowd: Vec<usize>,
    sides: Vec<Standing>,
    /// Where each candidate stands: its side, and its place in the order of that side.
    where_of: Vec<Option<(usize, usize)>>,
}

impl<'a> Choice<'a> {
    /// The choice of a group whose buildings are `cands`, of which `keeps` stay.
    fn new(cands: &'a [Candidate], sites: &'a [Site], gap_m: f64, keeps: Vec<bool>) -> Self {
        let mut choice = Choice {
            cands,
            sites,
            gap_m: if gap_m.is_finite() && gap_m > 0.0 {
                gap_m
            } else {
                0.0
            },
            keeps,
            near: vec![Vec::new(); cands.len()],
            crowd: vec![0; cands.len()],
            sides: Vec::new(),
            where_of: vec![None; cands.len()],
        };
        choice.stand();
        choice.find_near();
        choice.count_crowd();
        choice.drop_broken();
        choice
    }

    /// Puts the main buildings and landmarks of the group on their sides, each side in the order of its street.
    fn stand(&mut self) {
        let mut keys: BTreeMap<Side, Vec<usize>> = BTreeMap::new();
        for (i, cand) in self.cands.iter().enumerate() {
            if cand.role == Role::Outbuilding {
                continue;
            }
            let key = cand
                .foot
                .as_ref()
                .map_or(Side::Yard, |foot| Side::Street(foot.side.clone()));
            keys.entry(key).or_default().push(i);
        }
        for (key, mut members) in keys {
            if matches!(key, Side::Street(_)) {
                members.sort_by(|&a, &b| {
                    self.along(a)
                        .total_cmp(&self.along(b))
                        .then(self.id(a).cmp(&self.id(b)))
                });
            }
            let at = self.sides.len();
            for (place, &i) in members.iter().enumerate() {
                if let Some(slot) = self.where_of.get_mut(i) {
                    *slot = Some((at, place));
                }
            }
            self.sides.push(Standing {
                key,
                members,
                len: None,
            });
        }
    }

    /// Pairs every main building and landmark with those within [`CROWDED_M`] of it. A sweep along the map: a group
    /// has over a thousand of them, and no pair that is far apart in either direction is looked at twice.
    fn find_near(&mut self) {
        let boxes: Vec<Option<(f64, f64, f64, f64)>> = self
            .cands
            .iter()
            .map(|cand| {
                let corners = cand.outline.corners();
                if !corners.iter().all(|&p| on_map(p)) {
                    return None;
                }
                let mut low = (f64::INFINITY, f64::INFINITY);
                let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
                for &(x, y) in &corners {
                    low = (low.0.min(x), low.1.min(y));
                    high = (high.0.max(x), high.1.max(y));
                }
                Some((low.0, low.1, high.0, high.1))
            })
            .collect();
        let mut standing: Vec<usize> = (0..self.cands.len())
            .filter(|&i| {
                self.cands
                    .get(i)
                    .is_some_and(|c| c.role != Role::Outbuilding)
            })
            .collect();
        standing.sort_by(|&a, &b| {
            let low = |i: usize| {
                boxes
                    .get(i)
                    .copied()
                    .flatten()
                    .map_or(f64::INFINITY, |b| b.0)
            };
            low(a).total_cmp(&low(b)).then(a.cmp(&b))
        });
        for (at, &i) in standing.iter().enumerate() {
            let (Some((_, low_y, high_x, high_y)), Some(rest)) =
                (boxes.get(i).copied().flatten(), standing.get(at + 1..))
            else {
                continue;
            };
            for &j in rest {
                let Some((other_low_x, other_low_y, _, other_high_y)) =
                    boxes.get(j).copied().flatten()
                else {
                    continue;
                };
                // the sweep holds the order of the west side; a box further east than the reach ends it
                if other_low_x > high_x + CROWDED_M {
                    break;
                }
                // a box apart in either direction is nowhere near, and one that is apart in both far more so
                if other_low_y > high_y + CROWDED_M || other_high_y < low_y - CROWDED_M {
                    continue;
                }
                let (Some(one), Some(other)) = (self.cands.get(i), self.cands.get(j)) else {
                    continue;
                };
                if apart(&one.outline, &other.outline) <= CROWDED_M {
                    if let Some(list) = self.near.get_mut(i) {
                        list.push(j);
                    }
                    if let Some(list) = self.near.get_mut(j) {
                        list.push(i);
                    }
                }
            }
        }
    }

    /// How many of the buildings near each candidate stay: a group that comes with some of them already out starts
    /// with fewer.
    fn count_crowd(&mut self) {
        for (i, list) in self.near.iter().enumerate() {
            let stays = list
                .iter()
                .filter(|&&j| self.keeps.get(j).copied().unwrap_or(false))
                .count();
            if let Some(slot) = self.crowd.get_mut(i) {
                *slot = stays;
            }
        }
    }

    /// Rule 9: what has no number, or stands off the map, goes unless it is a landmark or the user asked for it.
    fn drop_broken(&mut self) {
        for i in 0..self.cands.len() {
            if self.keeps.get(i).copied().unwrap_or(false) && !self.ok(i) && !self.always(i) {
                self.take_out(i);
            }
        }
    }

    /// Whether every number of `i` is finite and on the map.
    fn ok(&self, i: usize) -> bool {
        let Some(cand) = self.cands.get(i) else {
            return false;
        };
        let (half_long, half_wide) = cand.outline.half;
        let centre = cand.outline.centre;
        let numbers = [
            centre.0,
            centre.1,
            half_long,
            half_wide,
            cand.outline.along.0,
            cand.outline.along.1,
            cand.front_m,
        ];
        let foot = cand.foot.as_ref().is_none_or(|foot| {
            foot.along_m.is_finite() && foot.along_m.abs() <= LIMIT && foot.away_m.is_finite()
        });
        numbers
            .into_iter()
            .all(|v| v.is_finite() && v.abs() <= LIMIT)
            && foot
            && self
                .area_of(i)
                .is_some_and(|m2| m2.is_finite() && m2.abs() <= LIMIT)
    }

    /// The real ground of `i` as its site has it, before [`Self::real_m2`] turns a value that is no number into zero.
    fn area_of(&self, i: usize) -> Option<f64> {
        let site = self.cands.get(i)?.site;
        Some(self.sites.get(site)?.area_m2)
    }

    /// Whether `i` is a landmark or the user asked for it: it always stays (rule 1).
    fn always(&self, i: usize) -> bool {
        self.cands
            .get(i)
            .is_some_and(|cand| cand.role == Role::Landmark || cand.wanted)
    }

    /// Whether `i` is a main building that may go for the budget: neither a landmark nor one the user asked for.
    fn may_go(&self, i: usize) -> bool {
        self.cands
            .get(i)
            .is_some_and(|cand| cand.role == Role::Main)
            && !self.always(i)
    }

    /// The real ground of `i`, in square metres; 0 for a value that is no number.
    fn real_m2(&self, i: usize) -> f64 {
        self.cands
            .get(i)
            .and_then(|cand| self.sites.get(cand.site))
            .map_or(0.0, |site| {
                if site.area_m2.is_finite() {
                    site.area_m2.max(0.0)
                } else {
                    0.0
                }
            })
    }

    /// The ground of the outline of `i`, in square metres of the map.
    fn area(&self, i: usize) -> f64 {
        let area = self
            .cands
            .get(i)
            .map_or(0.0, |cand| outline_m2(&cand.outline));
        if area.is_finite() { area } else { 0.0 }
    }

    /// The front of `i`, in metres along its street; 0 for a value that is no number.
    fn front(&self, i: usize) -> f64 {
        self.cands.get(i).map_or(0.0, |cand| {
            if cand.front_m.is_finite() {
                cand.front_m.max(0.0)
            } else {
                0.0
            }
        })
    }

    /// Half the front of `i`.
    fn half(&self, i: usize) -> f64 {
        self.front(i) / 2.0
    }

    /// The place of `i` along its street, in map metres from its start.
    fn along(&self, i: usize) -> f64 {
        self.cands
            .get(i)
            .and_then(|cand| cand.foot.as_ref())
            .map_or(0.0, |foot| foot.along_m)
    }

    /// The OpenStreetMap id of `i`, for the order of two that are otherwise alike.
    fn id(&self, i: usize) -> BuildingId {
        self.cands
            .get(i)
            .and_then(|cand| self.sites.get(cand.site))
            .map_or(BuildingId::Relation(i64::MAX), |site| site.id)
    }

    /// Whether another main building or a landmark that stays stands within [`CROWDED_M`] of `i` (rule 2).
    fn crowded(&self, i: usize) -> bool {
        self.crowd.get(i).is_some_and(|&n| n > 0)
    }

    /// Takes `i` out of the group.
    fn take_out(&mut self, i: usize) {
        let Some(slot) = self.keeps.get_mut(i) else {
            return;
        };
        if !std::mem::replace(slot, false) {
            return;
        }
        let near = &self.near;
        let crowd = &mut self.crowd;
        for &j in near.get(i).map_or(&[][..], Vec::as_slice) {
            if let Some(count) = crowd.get_mut(j) {
                *count = count.saturating_sub(1);
            }
        }
    }

    /// Puts `i` back into the group.
    fn put_in(&mut self, i: usize) {
        let Some(slot) = self.keeps.get_mut(i) else {
            return;
        };
        if std::mem::replace(slot, true) {
            return;
        }
        let near = &self.near;
        let crowd = &mut self.crowd;
        for &j in near.get(i).map_or(&[][..], Vec::as_slice) {
            if let Some(count) = crowd.get_mut(j) {
                *count += 1;
            }
        }
    }

    /// What the loss of `i` costs (rule 4): the square root of its real ground times the free length its side would
    /// have where it stands once it is gone.
    fn cost(&self, i: usize) -> f64 {
        let real = self.real_m2(i);
        let root = if real.is_finite() && real >= 0.0 {
            real.sqrt()
        } else {
            f64::INFINITY
        };
        root * self.free_m(i)
    }

    /// The free length a side would have where `i` stands once `i` is gone, in map metres: between the two buildings
    /// that stand beside it, or from the end of the side, twice that to the nearest building for a yard.
    fn free_m(&self, i: usize) -> f64 {
        let Some(&(at, _)) = self.where_of.get(i).and_then(Option::as_ref) else {
            return f64::INFINITY;
        };
        let Some(side) = self.sides.get(at) else {
            return f64::INFINITY;
        };
        if side.key == Side::Yard {
            return 2.0 * self.nearest_still_in(i);
        }
        let (along, half) = (self.along(i), self.half(i));
        if !along.is_finite() {
            return f64::INFINITY;
        }
        let mut from: f64 = 0.0;
        let mut to: f64 = side.len.unwrap_or(along + half);
        let at_of = |j: usize| {
            self.where_of
                .get(j)
                .and_then(Option::as_ref)
                .map_or(0, |&(_, p)| p)
        };
        for &j in &side.members {
            if j == i || !self.keeps.get(j).copied().unwrap_or(false) {
                continue;
            }
            let (other, other_half) = (self.along(j), self.half(j));
            if at_of(j) < at_of(i) {
                from = from.max(other + other_half);
            } else {
                to = to.min(other - other_half);
            }
        }
        (along - half - from).max(0.0) + (to - (along + half)).max(0.0)
    }

    /// How far the nearest main building or landmark that stays is from `i`, in metres; infinite when there is none.
    fn nearest_still_in(&self, i: usize) -> f64 {
        let Some(own) = self.cands.get(i) else {
            return f64::INFINITY;
        };
        let mut least = f64::INFINITY;
        for (j, cand) in self.cands.iter().enumerate() {
            if j == i
                || cand.role == Role::Outbuilding
                || !self.keeps.get(j).copied().unwrap_or(false)
            {
                continue;
            }
            least = least.min(apart(&own.outline, &cand.outline));
        }
        least
    }

    /// How long the fronts of a side stand with the gaps between them, in map metres.
    fn length_of(&self, side: &Standing) -> f64 {
        row_length(
            side.members
                .iter()
                .filter(|&&i| self.keeps.get(i).copied().unwrap_or(false))
                .map(|&i| self.front(i)),
            self.gap_m,
        )
    }

    /// What the main buildings of a side that may go cover, in square metres of the map.
    fn used_m2(&self, side: &Standing) -> f64 {
        side.members
            .iter()
            .filter(|&&i| self.keeps.get(i).copied().unwrap_or(false) && self.may_go(i))
            .map(|&i| self.area(i))
            .sum()
    }

    /// What all the main buildings of a side cover, in real square metres: its share of the budget is by this
    /// (rule 3).
    fn weight(&self, side: &Standing) -> f64 {
        side.members
            .iter()
            .filter(|&&i| self.cands.get(i).is_some_and(|c| c.role == Role::Main))
            .map(|&i| self.real_m2(i))
            .sum()
    }

    /// What the length of a side holds of main buildings, in square metres of the map (rule 3): what has to stay
    /// anyway takes its fronts and gaps first, then the smallest fronts of those that may go, as long as the length
    /// reaches. Never more than the side needs.
    fn cap(&self, side: &Standing) -> f64 {
        let need = self.used_m2(side);
        let Some(len) = side.len else {
            return need;
        };
        let mut count = 0_usize;
        let mut fronts = 0.0;
        for &i in &side.members {
            if !self.keeps.get(i).copied().unwrap_or(false) || self.may_go(i) {
                continue;
            }
            fronts += self.front(i);
            count += 1;
        }
        let mut held = if count == 0 {
            0.0
        } else {
            fronts + self.gap_m * to_f64(count.saturating_sub(1))
        };
        let mut may_go: Vec<usize> = side
            .members
            .iter()
            .copied()
            .filter(|&i| self.keeps.get(i).copied().unwrap_or(false) && self.may_go(i))
            .collect();
        may_go.sort_by(|&a, &b| {
            self.front(a)
                .total_cmp(&self.front(b))
                .then(self.id(a).cmp(&self.id(b)))
        });
        let mut area = 0.0;
        for &i in &may_go {
            let add = self.front(i) + if count == 0 { 0.0 } else { self.gap_m };
            if held + add > len + SAME_M {
                break;
            }
            held += add;
            count += 1;
            area += self.area(i);
        }
        area.min(need)
    }

    /// The parts of `main_budget_m2` that each side gets: in proportion to the real ground of its main buildings,
    /// never more than its cap, and what a side cannot use goes to the others in proportion until none is over
    /// (rule 3).
    fn shares(&self, main_budget_m2: f64) -> Vec<f64> {
        let weights: Vec<f64> = self.sides.iter().map(|side| self.weight(side)).collect();
        let caps: Vec<f64> = self.sides.iter().map(|side| self.cap(side)).collect();
        let mut share = vec![0.0; self.sides.len()];
        let mut capped = vec![false; self.sides.len()];
        // each pass caps at least one more side, so `sides + 1` passes are all there can be
        for _ in 0..=self.sides.len() {
            let spent: f64 = (0..caps.len())
                .filter(|&at| capped.get(at).copied().unwrap_or(true))
                .map(|at| caps.get(at).copied().unwrap_or(0.0))
                .sum();
            let left = (main_budget_m2 - spent).max(0.0);
            let free: Vec<usize> = (0..self.sides.len())
                .filter(|&at| !capped.get(at).copied().unwrap_or(true))
                .collect();
            let total: f64 = free
                .iter()
                .map(|&at| weights.get(at).copied().unwrap_or(0.0))
                .sum();
            let mut over = false;
            for &at in &free {
                let part = if total > 0.0 {
                    left * weights.get(at).copied().unwrap_or(0.0) / total
                } else {
                    0.0
                };
                let cap = caps.get(at).copied().unwrap_or(0.0);
                if part >= cap {
                    if let Some(slot) = share.get_mut(at) {
                        *slot = cap;
                    }
                    if let Some(slot) = capped.get_mut(at) {
                        *slot = true;
                    }
                    over = true;
                } else if let Some(slot) = share.get_mut(at) {
                    *slot = part;
                }
            }
            if !over {
                break;
            }
        }
        share
    }

    /// The shares of the budget: what is for main buildings and what for outbuildings (rules 1, 4 and 7).
    fn budgets(&self, budget_m2: f64) -> (f64, f64) {
        let always = self.always_m2();
        // a budget that is no number is no limit
        let rest = if budget_m2.is_nan() {
            f64::INFINITY
        } else {
            (budget_m2 - always).max(0.0)
        };
        let main = MAIN_PART * rest;
        // the rest, not `rest` times a share that rounds: a thousand metres of rest is 200 for the outbuildings and
        // not 199.99999999999997, which would keep ten 20 m² sheds from filling the part
        (main, rest - main)
    }

    /// What the landmarks and the buildings the user asked for cover, in square metres of the map.
    fn always_m2(&self) -> f64 {
        (0..self.cands.len())
            .filter(|&i| self.keeps.get(i).copied().unwrap_or(false) && self.always(i))
            .map(|i| self.area(i))
            .sum()
    }

    /// What all the buildings cover, in square metres of the map.
    fn total_m2(&self) -> f64 {
        (0..self.cands.len())
            .filter(|&i| self.keeps.get(i).copied().unwrap_or(false))
            .map(|i| self.area(i))
            .sum()
    }

    /// How long each side is, from the lengths of the streets.
    fn lengths(&mut self, side_len_m: &BTreeMap<SideId, f64>) {
        for side in &mut self.sides {
            side.len = match &side.key {
                Side::Street(id) => side_len_m
                    .get(id)
                    .copied()
                    .filter(|len| len.is_finite() && *len >= 0.0),
                Side::Yard => None,
            };
        }
    }

    /// The choice itself: the sides thin to their shares, every side to its length, and the outbuildings by rule 6.
    fn thin(&mut self, budget_m2: f64, side_len_m: &BTreeMap<SideId, f64>) {
        self.lengths(side_len_m);
        // rule 7: under the budget nobody goes for it
        let under = self.total_m2() <= budget_m2;
        let (main, out) = self.budgets(budget_m2);
        if !under {
            let shares = self.shares(main);
            for (at, share) in shares.into_iter().enumerate() {
                self.thin_to(at, share);
            }
        }
        self.thin_length();
        self.outbuildings(if under { f64::INFINITY } else { out }, f64::INFINITY);
    }

    /// Takes the cheapest loss of a side until what is left of its main buildings fits its share (rule 4).
    fn thin_to(&mut self, at: usize, share_m2: f64) {
        loop {
            let Some(side) = self.sides.get(at) else {
                return;
            };
            if self.used_m2(side) <= share_m2 + SAME_M {
                return;
            }
            let Some(pick) = self.cheapest(at, true) else {
                return;
            };
            self.take_out(pick);
        }
    }

    /// Takes the cheapest loss of every side whose fronts and gaps are longer than its street (rule 5), where nobody
    /// has to be crowded for it.
    fn thin_length(&mut self) {
        for at in 0..self.sides.len() {
            while self.over_length(at) {
                let Some(pick) = self.cheapest(at, false) else {
                    break;
                };
                self.take_out(pick);
            }
        }
    }

    /// Whether the fronts and gaps of a side are longer than its street (rule 5).
    fn over_length(&self, at: usize) -> bool {
        let Some(side) = self.sides.get(at) else {
            return false;
        };
        let Some(len) = side.len else {
            return false;
        };
        self.length_of(side) > len + SAME_M
    }

    /// The one of a side whose loss costs least, of those that may go and, for the budget, only while another main
    /// building or a landmark that stays stands within [`CROWDED_M`] of it (rule 2). Two that cost the same: the higher
    /// id goes.
    fn cheapest(&self, at: usize, crowded_only: bool) -> Option<usize> {
        let side = self.sides.get(at)?;
        let mut best: Option<(f64, usize)> = None;
        for &i in &side.members {
            if !self.keeps.get(i).copied().unwrap_or(false) || !self.may_go(i) {
                continue;
            }
            if crowded_only && !self.crowded(i) {
                continue;
            }
            let cost = self.cost(i);
            if !cost.is_finite() {
                continue;
            }
            let better = best.is_none_or(|(least, other)| {
                cost.total_cmp(&least).is_lt()
                    || (cost.total_cmp(&least).is_eq() && self.id(i) > self.id(other))
            });
            if better {
                best = Some((cost, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// Keeps the outbuildings of rule 6: beside a main building that stays, within [`BESIDE_M`], at most
    /// [`BESIDE_EACH`] of it, the nearest first, until `share_m2` is used and while the whole group stays within
    /// `whole_m2` — the whole budget bounds what comes back, never what already stands, as a group over its budget
    /// keeps what it has (rule 7). One that is out is looked at too, so that it comes back beside a main building that
    /// is in.
    fn outbuildings(&mut self, share_m2: f64, whole_m2: f64) {
        let mains: Vec<usize> = (0..self.cands.len())
            .filter(|&i| {
                self.keeps.get(i).copied().unwrap_or(false)
                    && self
                        .cands
                        .get(i)
                        .is_some_and(|c| c.role != Role::Outbuilding)
            })
            .collect();
        let mut plan: Vec<(f64, usize, usize)> = Vec::new();
        for (i, cand) in self.cands.iter().enumerate() {
            if cand.role != Role::Outbuilding || self.always(i) {
                continue;
            }
            if !self.ok(i) {
                self.take_out(i);
                continue;
            }
            let mut best: Option<(f64, usize)> = None;
            for &m in &mains {
                let Some(other) = self.cands.get(m) else {
                    continue;
                };
                let gap = apart(&cand.outline, &other.outline);
                if gap > BESIDE_M {
                    continue;
                }
                let better = best.is_none_or(|(least, other)| {
                    gap < least || (gap.total_cmp(&least).is_eq() && self.id(m) < self.id(other))
                });
                if better {
                    best = Some((gap, m));
                }
            }
            match best {
                Some((gap, m)) => plan.push((gap, i, m)),
                None => self.take_out(i),
            }
        }
        // the nearest first, of two that are equally near the lower id
        plan.sort_by(|a, b| a.0.total_cmp(&b.0).then(self.id(a.1).cmp(&self.id(b.1))));
        let mut each: BTreeMap<usize, usize> = BTreeMap::new();
        let mut used = 0.0;
        // what the group covers now; one that goes frees its ground, so the sum only ever errs on the safe side
        let mut whole = self.total_m2();
        for (_, i, m) in plan {
            let count = each.entry(m).or_default();
            let stays = self.keeps.get(i).copied().unwrap_or(false);
            let add = if stays { 0.0 } else { self.area(i) };
            if *count < BESIDE_EACH
                && used + self.area(i) <= share_m2 + SAME_M
                && (stays || whole + add <= whole_m2 + SAME_M)
            {
                *count += 1;
                used += self.area(i);
                whole += add;
                self.put_in(i);
            } else {
                self.take_out(i);
            }
        }
    }

    /// Whether the side of `i` still holds `i` once it is in (rule 8): the fronts and the gaps of its street.
    fn side_holds(&self, i: usize) -> bool {
        let Some(&(at, _)) = self.where_of.get(i).and_then(Option::as_ref) else {
            return true;
        };
        let Some(side) = self.sides.get(at) else {
            return true;
        };
        let Some(len) = side.len else {
            return true;
        };
        let standing = side
            .members
            .iter()
            .filter(|&&j| j != i && self.keeps.get(j).copied().unwrap_or(false))
            .count();
        let add = self.front(i) + if standing == 0 { 0.0 } else { self.gap_m };
        self.length_of(side) + add <= len + SAME_M
    }

    /// Whether the place of `i` holds it once it is in (rule 8). A street side is a row that is moved along its
    /// stretch later, so its length decides. A yard has no order: there the outline of `i` has to keep the gap of
    /// [`Choice::gap_m`] to every main building and landmark that stays.
    fn place_holds(&self, i: usize) -> bool {
        let Some(cand) = self.cands.get(i) else {
            return false;
        };
        if cand.foot.is_some() {
            return self.side_holds(i);
        }
        for (j, other) in self.cands.iter().enumerate() {
            if j == i
                || other.role == Role::Outbuilding
                || !self.keeps.get(j).copied().unwrap_or(false)
            {
                continue;
            }
            if apart(&cand.outline, &other.outline) < self.gap_m - SAME_M {
                return false;
            }
        }
        true
    }

    /// Rule 8: a side longer than its street loses by rule 5, then the outbuildings beside the main buildings that
    /// stay, then the main buildings that are out come back, the one whose loss costs most first, while the whole
    /// group stays within its budget and the place of its side holds it, and then the outbuildings once more for the
    /// main buildings that came back. A group under its budget has no part limits (rule 7).
    fn hand_out(&mut self, budget_m2: f64, side_len_m: &BTreeMap<SideId, f64>) {
        self.lengths(side_len_m);
        // (a) rule 5
        self.thin_length();
        let (_, out) = self.budgets(budget_m2);
        // (b) the outbuildings beside the main buildings that stay, within the budget like (d)
        let share = if self.total_m2() <= budget_m2 {
            f64::INFINITY
        } else {
            out
        };
        self.outbuildings(share, budget_m2);
        // (c) the main buildings that are out come back while the whole group stays within the budget (rule 4: what
        // one part cannot use, the other may)
        loop {
            let free = budget_m2 - self.total_m2();
            if free.is_nan() || free <= 0.0 {
                break;
            }
            let mut best: Option<(f64, usize)> = None;
            for i in 0..self.cands.len() {
                if self.keeps.get(i).copied().unwrap_or(false) || !self.may_go(i) || !self.ok(i) {
                    continue;
                }
                // a building of no ground changes no figure, and the handing out would not end
                if self.area(i) <= 0.0 || self.area(i) > free + SAME_M || !self.place_holds(i) {
                    continue;
                }
                // an endless cost is the greatest there is: a building alone in its yard gives up the most
                let cost = self.cost(i);
                let better = best.is_none_or(|(most, other)| {
                    cost.total_cmp(&most).is_gt()
                        || (cost.total_cmp(&most).is_eq() && self.id(i) > self.id(other))
                });
                if better {
                    best = Some((cost, i));
                }
            }
            let Some((_, i)) = best else {
                break;
            };
            self.put_in(i);
        }
        // (d) the outbuildings once more, for the main buildings of (c), within the budget
        let (_, out) = self.budgets(budget_m2);
        let share = if self.total_m2() <= budget_m2 {
            f64::INFINITY
        } else {
            out
        };
        self.outbuildings(share, budget_m2);
    }
}

/// What is left of a group of a village or a town while the models of its chosen ones may change (design 6.5, rule 5):
/// the fronts and the gaps of every side against its street, and the ground the group covers against its budget.
///
/// [`settle`] leaves a group as this account starts from, and [`super::models::vary`] asks it before it takes another
/// model. A model that is larger than the one that stands is taken only when both still hold it, and what it takes is
/// booked, so that a second one of the group cannot take the same room.
pub struct Account<'a> {
    /// The candidates of the group, as [`settle`] left them.
    cands: &'a [Candidate],
    /// The side of each candidate, as an index into the sides of the account; `None` for the yard.
    side_of: Vec<Option<usize>>,
    /// The fronts and the gaps of each side as they stand now.
    side_total: Vec<f64>,
    /// How long the street of each side is; `None` when it is unknown.
    side_len: Vec<Option<f64>>,
    /// What the group covers now, and the budget it has, in square metres of the map.
    covered_m2: f64,
    budget_m2: f64,
    /// The candidate of each site that stands.
    of_site: BTreeMap<usize, usize>,
}

impl<'a> Account<'a> {
    /// The account of the group of `cands` as `keeps` leaves it, with the lengths of the sides of the roads in
    /// `side_len_m` and the budget of the group.
    #[must_use]
    pub fn new(
        cands: &'a [Candidate],
        keeps: &[bool],
        side_len_m: &BTreeMap<SideId, f64>,
        budget_m2: f64,
    ) -> Account<'a> {
        let mut members: BTreeMap<SideId, Vec<usize>> = BTreeMap::new();
        let mut fronts: Vec<f64> = Vec::with_capacity(cands.len());
        for (at, cand) in cands.iter().enumerate() {
            let front = front_m(&cand.outline);
            fronts.push(if front.is_finite() {
                front.max(0.0)
            } else {
                0.0
            });
            if let Some(foot) = &cand.foot {
                members.entry(foot.side.clone()).or_default().push(at);
            }
        }
        let mut side_of: Vec<Option<usize>> = vec![None; cands.len()];
        let mut side_len: Vec<Option<f64>> = Vec::with_capacity(members.len());
        let mut side_total: Vec<f64> = Vec::with_capacity(members.len());
        for (number, (key, list)) in members.iter().enumerate() {
            for &at in list {
                if let Some(slot) = side_of.get_mut(at) {
                    *slot = Some(number);
                }
            }
            side_len.push(side_len_m.get(key).copied());
            side_total.push(row_length(
                list.iter()
                    .filter(|&&at| keeps.get(at) == Some(&true))
                    .map(|&at| fronts.get(at).copied().unwrap_or(0.0)),
                GAP_M,
            ));
        }
        let mut covered_m2 = 0.0;
        let mut of_site: BTreeMap<usize, usize> = BTreeMap::new();
        for (at, cand) in cands.iter().enumerate() {
            if keeps.get(at) != Some(&true) {
                continue;
            }
            covered_m2 += outline_m2(&cand.outline);
            of_site.insert(cand.site, at);
        }
        Account {
            cands,
            side_of,
            side_total,
            side_len,
            covered_m2,
            budget_m2,
            of_site,
        }
    }

    /// Whether `other` may stand at `site` instead of the model it has (design 6.5, rule 5): the side of its street and
    /// the budget of its group still hold it. One that needs no more of either than the model that stands is always
    /// taken, also where a side or the budget is overdrawn by what always stays. What it takes is booked, so a yes
    /// means that the caller replaces the model.
    pub fn holds(&mut self, site: usize, other: &BuildingModel) -> bool {
        let Some(&at) = self.of_site.get(&site) else {
            return false;
        };
        let Some(cand) = self.cands.get(at) else {
            return false;
        };
        let now = front_m(&cand.outline);
        let then = {
            let front = front_m(&other.shape.rect);
            if front.is_finite() {
                front.max(0.0)
            } else {
                0.0
            }
        };
        let beside = self.side_of.get(at).copied().flatten();
        if let Some(number) = beside
            && let (Some(total), Some(Some(len))) = (
                self.side_total.get(number),
                self.side_len.get(number).copied(),
            )
            && then > now
            && total - now + then > len + SAME_M
        {
            return false;
        }
        let (was, is) = (outline_m2(&cand.outline), outline_m2(&other.shape.rect));
        let covered = self.covered_m2 - was + is;
        if is > was && covered > self.budget_m2 + SAME_M {
            return false;
        }
        // it is taken: what it needs is used up from now on
        if let Some(number) = beside
            && let Some(total) = self.side_total.get_mut(number)
        {
            *total = *total - now + then;
        }
        self.covered_m2 = covered;
        true
    }
}

/// The gap between two outlines at their scaled places, in map metres: 0 when they touch or one holds the other,
/// infinite for one that is not on the map.
fn apart(a: &Rect, b: &Rect) -> f64 {
    if !a.corners().iter().all(|&p| on_map(p)) || !b.corners().iter().all(|&p| on_map(p)) {
        return f64::INFINITY;
    }
    // `push` answers when the two are nearer than the gap, or overlap
    if push(a, b, 0.0).is_some() {
        return 0.0;
    }
    let mut least = f64::INFINITY;
    for corner in a.corners() {
        least = least.min(b.distance(corner));
    }
    for corner in b.corners() {
        least = least.min(a.distance(corner));
    }
    least
}

#[cfg(test)]
mod tests {
    use super::{NO_SOURCE, distance_sq, to_f64};

    /// The distances of every cell to every source, one by one.
    fn brute_force(f: &[f64], wide: usize, tall: usize) -> Vec<f64> {
        let mut out = Vec::with_capacity(f.len());
        for row in 0..tall {
            for col in 0..wide {
                let least = (0..tall)
                    .flat_map(|r| (0..wide).map(move |c| (c, r)))
                    .map(|(c, r)| {
                        let (dx, dy) = (to_f64(col) - to_f64(c), to_f64(row) - to_f64(r));
                        f[r * wide + c] + dx * dx + dy * dy
                    })
                    .fold(f64::INFINITY, f64::min);
                out.push(least);
            }
        }
        out
    }

    #[test]
    fn the_distance_transform_takes_the_nearest_source() {
        let (wide, tall) = (9, 7);
        let mut f = vec![NO_SOURCE; wide * tall];
        for (col, row) in [(0, 0), (3, 5), (8, 6), (4, 3)] {
            f[row * wide + col] = 0.0;
        }
        let want = brute_force(&f, wide, tall);
        distance_sq(&mut f, wide, tall);
        for (at, (got, want)) in f.iter().zip(&want).enumerate() {
            assert!((got - want).abs() < 1e-9, "cell {at}: {got} against {want}");
        }
    }

    #[test]
    fn the_distance_transform_takes_the_cheapest_source() {
        // a source that is near but costly against one that is far and cheap
        let (wide, tall) = (6, 4);
        let mut f = vec![NO_SOURCE; wide * tall];
        f[0] = 30.0;
        f[3 * wide + 5] = 0.0;
        let want = brute_force(&f, wide, tall);
        distance_sq(&mut f, wide, tall);
        for (at, (got, want)) in f.iter().zip(&want).enumerate() {
            assert!((got - want).abs() < 1e-9, "cell {at}: {got} against {want}");
        }
        // a line without a source stays without one
        let mut none = vec![NO_SOURCE; wide * tall];
        distance_sq(&mut none, wide, tall);
        assert!(none.iter().all(|cost| *cost >= NO_SOURCE));
    }
}
