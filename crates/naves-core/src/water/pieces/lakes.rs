// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The planes of the lakes: the plan of the squares, and the ground they raise.

use std::collections::BTreeMap;

use super::{
    LAKE_GROUND_ABOVE_M, LAKE_PLANE_MIN_SIDE_M, LAKE_PLANE_OVERLAP_M, LAKE_PLANE_SIDE_M,
    LAKE_RAISE_MAX_M,
};
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, Lake};

/// One plane of a lake: a square of the game's `lake_50x50`, turned and scaled.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    /// The lake it belongs to.
    pub lake: String,
    /// Its centre, in map metres.
    pub centre: Pt,
    /// Its turn in radians: the yaw that lays the square's local x axis along the narrowest rectangle's across side.
    pub yaw: f64,
    /// Its side, in metres.
    pub side_m: f64,
}

impl Plane {
    /// Whether the map point `p` lies in its square.
    #[must_use]
    pub fn holds(&self, p: Pt) -> bool {
        let half = self.side_m / 2.0;
        if !(half.is_finite() && half >= 0.0) {
            return false;
        }
        let (sin, cos) = self.yaw.sin_cos();
        let (rx, ry) = (p.0 - self.centre.0, p.1 - self.centre.1);
        // the frame of the square: its own x axis first
        let x = rx * cos - ry * sin;
        let y = rx * sin + ry * cos;
        x.abs() <= half && y.abs() <= half
    }
}

/// The planes of the lakes of a map, and the ground they raise: what [`crate::water::beds::carve`] digs the lake's bed
/// with (ruling 9).
///
/// The plan is made before the heights are solved, because the ground inside a plane and outside the outline must end
/// above the water, which is the carve's work. The carve applies [`LakePlanes::raised`] to every vertex that is not in
/// a channel, and reports the places that still lie under the water.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LakePlanes {
    /// The planes of every lake, in the order of the network's lakes and then of the squares.
    pub planes: Vec<Plane>,
    /// Every vertex a plane raises, by its index in [`Heightmap::h`], with the height it is raised to, in ascending
    /// vertex order.
    pub raised: BTreeMap<usize, f64>,
}

impl LakePlanes {
    /// The squares of `lake`, in the order of the plan.
    pub fn of_lake<'a>(&'a self, lake: &'a str) -> impl Iterator<Item = &'a Plane> {
        self.planes.iter().filter(move |plane| plane.lake == lake)
    }

    /// Whether it holds no plane at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.planes.is_empty()
    }
}

/// A square of the plane plan, in map metres: `lake_50x50` turned by `yaw` and scaled to `side`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Square {
    /// Its centre.
    centre: Pt,
    /// Its turn, in radians: the compass angle of its own x axis.
    yaw: f64,
    /// Its side.
    side_m: f64,
}

impl Square {
    /// Whether the map point `p` lies in it.
    fn holds(&self, p: Pt) -> bool {
        let half = self.side_m / 2.0;
        if !(half.is_finite() && half >= 0.0) {
            return false;
        }
        let (sin, cos) = self.yaw.sin_cos();
        let (rx, ry) = (p.0 - self.centre.0, p.1 - self.centre.1);
        // the frame of the square: its own x axis first
        let x = rx * cos - ry * sin;
        let y = rx * sin + ry * cos;
        x.abs() <= half && y.abs() <= half
    }

    /// The box of the grid this square covers, clamped to the map's vertices, as (first column, last column, first row,
    /// last row).
    fn grid_box(&self, base: &Heightmap) -> Option<(u32, u32, u32, u32)> {
        let cell = f64::from(base.cell_m);
        let last = base.size.saturating_sub(1);
        if !(cell.is_finite() && cell > 0.0) {
            return None;
        }
        let (sin, cos) = self.yaw.sin_cos();
        let half = self.side_m.abs() / 2.0;
        // the square's own corners, so that the box holds all of it whatever its turn
        let reach_x = half * (cos.abs() + sin.abs());
        let reach_y = half * (sin.abs() + cos.abs());
        let clamp = |value: f64| -> u32 {
            let col = (value / cell).round();
            if !col.is_finite() {
                return 0;
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a column of the grid, clamped to the grid's own size"
            )]
            let col = col.clamp(0.0, f64::from(last)) as u32;
            col.min(last)
        };
        let first_col = clamp(self.centre.0 - reach_x);
        let last_col = clamp(self.centre.0 + reach_x);
        let first_row = clamp(self.centre.1 - reach_y);
        let last_row = clamp(self.centre.1 + reach_y);
        Some((first_col, last_col, first_row, last_row))
    }
}

/// The narrowest rectangle around `outline`, turned to it: (the across side's direction, the across extent, the along
/// extent), both extents in metres. The direction is the compass angle of the rectangle's across side.
fn narrowest_rectangle(outline: &[Pt]) -> Option<(f64, f64, f64)> {
    if outline.len() < 3 {
        return None;
    }
    let mut best: Option<(f64, f64, f64, f64)> = None;
    // a degree of turn is fine enough for a lake: the squares are 6.5 m at the smallest and the overlap is 0.5 m
    for step in 0..90 {
        let yaw = f64::from(step) * std::f64::consts::PI / 180.0;
        let (sin, cos) = yaw.sin_cos();
        let mut across = (f64::INFINITY, f64::NEG_INFINITY);
        let mut along = (f64::INFINITY, f64::NEG_INFINITY);
        for &(x, y) in outline {
            let u = x * cos - y * sin;
            let v = x * sin + y * cos;
            if u.is_finite() && v.is_finite() {
                across = (across.0.min(u), across.1.max(u));
                along = (along.0.min(v), along.1.max(v));
            }
        }
        let (width, height) = (across.1 - across.0, along.1 - along.0);
        if !(width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0) {
            continue;
        }
        let (short, long) = if width <= height {
            (width, height)
        } else {
            (height, width)
        };
        let area = short * long;
        if best.is_none_or(|(have, _, _, _)| area < have) {
            best = Some((area, yaw, short, long));
        }
    }
    best.map(|(_, yaw, short, long)| (yaw, short, long))
}

/// The squares of `side` metres that cover a rectangle of `across` by `along` metres at one level, overlapping
/// [`LAKE_PLANE_OVERLAP_M`], as centres in the rectangle's own frame (0, 0 at its centre).
fn cover_squares(across: f64, along: f64, side: f64) -> Vec<(f64, f64)> {
    let step = (side - LAKE_PLANE_OVERLAP_M).max(side / 2.0);
    let count = |extent: f64| -> u32 {
        if !(extent.is_finite() && extent > 0.0 && step.is_finite() && step > 0.0) {
            return 1;
        }
        let needed = ((extent - LAKE_PLANE_OVERLAP_M) / step).ceil();
        if needed.is_finite() && needed >= 1.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a count of squares over one lake, bounded by the map's own size"
            )]
            let count = needed.min(f64::from(u32::MAX)) as u32;
            count
        } else {
            1
        }
    };
    let columns = count(across);
    let rows = count(along);
    let mut squares = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let place = |index: u32, whole: u32, extent: f64| -> f64 {
                if whole <= 1 {
                    0.0
                } else {
                    // the squares are spread evenly over the extent, so that the overhang is the same on both sides
                    let spread = (extent - f64::from(whole) * step) / 2.0
                        + f64::from(index) * step
                        + side / 2.0;
                    spread - extent / 2.0
                }
            };
            squares.push((place(column, columns, across), place(row, rows, along)));
        }
    }
    squares
}

/// The ground a lake's planes raise: every vertex inside one of `squares` and outside the water of `lake` that lies
/// under the level plus [`LAKE_GROUND_ABOVE_M`], with the height it is raised to.
///
/// The worst raise it needs is in `worst.0`, and where it is over [`LAKE_RAISE_MAX_M`] the square is split into four
/// (ruling 9).
fn raise_of(
    base: &Heightmap,
    lake: &Lake,
    level: f64,
    squares: &[Square],
    raised: &mut BTreeMap<usize, f64>,
) -> (f64, Option<Pt>) {
    let cell = f64::from(base.cell_m);
    let mut worst = 0.0_f64;
    let mut place: Option<Pt> = None;
    if !(cell.is_finite() && cell > 0.0) {
        return (0.0, None);
    }
    for square in squares {
        let Some((first_col, last_col, first_row, last_row)) = square.grid_box(base) else {
            continue;
        };
        let mut row = first_row;
        while row <= last_row {
            let mut col = first_col;
            while col <= last_col {
                let index = usize::try_from(u64::from(row) * u64::from(base.size) + u64::from(col))
                    .unwrap_or(usize::MAX);
                if let Some(&ground) = base.h.get(index) {
                    let ground = f64::from(ground);
                    let p = (f64::from(col) * cell, f64::from(row) * cell);
                    if ground.is_finite() && square.holds(p) && !lake.in_water(p) {
                        let target = level + LAKE_GROUND_ABOVE_M;
                        let need = target - ground;
                        if need > 0.0 {
                            if need > worst {
                                worst = need;
                                place = Some(p);
                            }
                            let entry = raised.entry(index).or_insert(target);
                            if target > *entry {
                                *entry = target;
                            }
                        }
                    }
                }
                col = col.saturating_add(1);
                if col < first_col {
                    break;
                }
            }
            row = row.saturating_add(1);
            if row < first_row {
                break;
            }
        }
    }
    (worst, place)
}

/// Splits `square` into four of half its side where the ground under it would be raised by more than
/// [`LAKE_RAISE_MAX_M`], down to [`LAKE_PLANE_MIN_SIDE_M`], and adds the squares that are left to `out` (ruling 9).
fn refine_square(
    base: &Heightmap,
    lake: &Lake,
    level: f64,
    square: Square,
    out: &mut Vec<Square>,
    raised: &mut BTreeMap<usize, f64>,
) {
    let (worst, _) = raise_of(base, lake, level, std::slice::from_ref(&square), raised);
    let half = square.side_m / 2.0;
    if worst > LAKE_RAISE_MAX_M
        && half * 2.0 > LAKE_PLANE_MIN_SIDE_M
        && half.is_finite()
        && half > 0.0
    {
        // each quarter is a square of half the side plus the overlap, centred a quarter of the parent out: the four of
        // them cover their parent and no more than that
        let child = half + LAKE_PLANE_OVERLAP_M;
        let quarter = half / 2.0;
        for (dx, dy) in [
            (-quarter, -quarter),
            (quarter, -quarter),
            (-quarter, quarter),
            (quarter, quarter),
        ] {
            let (sin, cos) = square.yaw.sin_cos();
            let child_square = Square {
                centre: (
                    square.centre.0 + dx * cos - dy * sin,
                    square.centre.1 + dx * sin + dy * cos,
                ),
                yaw: square.yaw,
                side_m: child,
            };
            refine_square(base, lake, level, child_square, out, raised);
        }
        return;
    }
    out.push(square);
}

/// The planes of the lakes of `net`: the squares that cover every lake that holds water, turned to its narrowest
/// rectangle, all at one level, and the ground they raise out of the water (ruling 9).
///
/// A lake OpenStreetMap draws intermittent, and an area of a river, which has no level of its own, get no plane. The plan
/// is made on `base`, the ground before the beds are dug, because the carve raises the ground inside a plane with it.
#[must_use]
pub fn lake_planes(base: &Heightmap, net: &FlowNetwork, levels: &Levels) -> LakePlanes {
    let mut plan = LakePlanes::default();
    for lake in &net.lakes {
        if lake.intermittent || !lake.has_level() || lake.outline.len() < 4 {
            continue;
        }
        let Some(&level) = levels.lake_level.get(&lake.id) else {
            continue;
        };
        if !level.is_finite() {
            continue;
        }
        let Some((yaw, across, along)) = narrowest_rectangle(&lake.outline) else {
            continue;
        };
        // the rectangle's centre: the middle of its own extents
        let (sin, cos) = yaw.sin_cos();
        let mut extents = (
            (f64::INFINITY, f64::NEG_INFINITY),
            (f64::INFINITY, f64::NEG_INFINITY),
        );
        for &(x, y) in &lake.outline {
            let u = x * cos - y * sin;
            let v = x * sin + y * cos;
            if u.is_finite() && v.is_finite() {
                extents.0 = (extents.0.0.min(u), extents.0.1.max(u));
                extents.1 = (extents.1.0.min(v), extents.1.1.max(v));
            }
        }
        let centre = (
            f64::midpoint(extents.0.0, extents.0.1) * cos
                + f64::midpoint(extents.1.0, extents.1.1) * sin,
            -f64::midpoint(extents.0.0, extents.0.1) * sin
                + f64::midpoint(extents.1.0, extents.1.1) * cos,
        );
        let squares: Vec<Square> = cover_squares(across, along, LAKE_PLANE_SIDE_M)
            .into_iter()
            .map(|(u, v)| Square {
                centre: (centre.0 + u * cos - v * sin, centre.1 + u * sin + v * cos),
                yaw,
                side_m: LAKE_PLANE_SIDE_M,
            })
            .collect();
        let mut kept: Vec<Square> = Vec::new();
        for square in squares {
            refine_square(base, lake, level, square, &mut kept, &mut plan.raised);
        }
        for square in kept {
            plan.planes.push(Plane {
                lake: lake.id.clone(),
                centre: square.centre,
                yaw: square.yaw,
                side_m: square.side_m,
            });
        }
    }
    plan
}
