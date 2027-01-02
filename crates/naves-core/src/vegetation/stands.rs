// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The character of a forest stand (design 9.9): its size, whether it is a monoculture or mixed, its age and its
//! closeness, all drawn from the vegetation seed and the stand's own key, so that the result is a pure function of
//! the seed and the place (no global state, no trigonometry, the same on every platform).
//!
//! A connected wood under [`SMALL_WOOD_BELOW_HA`] is one stand. A larger forest is split by a jittered grid of
//! [`STAND_GRID_REAL_M`] whose borders are bent by two value noises.

use super::bands::{horizontal, unit_of, value_noise};
use super::forest::Wood;
use crate::fill::rng::{HashPrefix, hash_of};
use crate::project::Scale;

/// A connected wood under this area (real hectares) is one stand.
pub const SMALL_WOOD_BELOW_HA: f64 = 5.0;
/// The cell of the grid of the stands, in real metres.
pub const STAND_GRID_REAL_M: f64 = 190.0;
/// The closest `k` of the crown spacing.
pub const CLOSEST: f64 = 0.65;
/// The loosest `k` of the crown spacing.
pub const LOOSEST: f64 = 0.85;

/// How far the points of the grid wander from the middle of their cell, in cells.
const JITTER: f64 = 0.4;
/// How far the noise bends the borders, in real metres.
const WARP_M: f64 = 25.0;
/// The wavelength of the bending noise, in real metres.
const WARP_WAVE_M: f64 = 80.0;
/// The lattices of the bending noises (the tree line and the bands use 0 and 1 and 3 to 9, the forest edge 32 to 35).
const WARP_LATTICE_X: u32 = 30;
const WARP_LATTICE_Y: u32 = 31;
/// The cell of the grid on which the patches of the dwarf-pine belt draw their factor (real metres): a patch is 20 to
/// 80 m, so that neighbouring patches fall into different cells.
const PATCH_GRID_REAL_M: f64 = 80.0;
/// The lattices of the bending noises of that grid (its own, so that the stands do not move).
const PATCH_LATTICE_X: u32 = 38;
const PATCH_LATTICE_Y: u32 = 39;
/// The least and the most that the plants of a patch of the belt are multiplied by (measured density design 10).
const PATCH_FACTOR_MIN: f64 = 2.4;
pub(super) const PATCH_FACTOR_MAX: f64 = 4.8;
/// The share of the main species in a monoculture; the rest goes to the other species.
const MAIN_SHARE: f64 = 0.95;
/// A spruce counts this many times when the main species is drawn.
const SPRUCE_WEIGHT: f64 = 3.0;
/// Where the draw of the kind of stand falls: the share of monocultures.
const MONOCULTURE_SHARE: f64 = 0.5;
/// The draw of the age: young below this, middle below the next.
const YOUNG_BELOW: f64 = 0.20;
const MIDDLE_BELOW: f64 = 0.55;
/// The factor of a species in a mixed stand, from this to this.
const FACTOR_MIN: f64 = 0.3;
const FACTOR_SPAN: f64 = 1.4;
/// What a hash part is for.
const PART: &str = "stand";

/// The age of a stand, which decides the size classes of its trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    /// 20 % of the stands.
    Young,
    /// 35 % of the stands.
    Middle,
    /// 45 % of the stands.
    Old,
}

impl Age {
    /// The size classes of the trees of this age and their shares (summing to 1).
    #[must_use]
    pub fn sizes(self) -> &'static [(u8, f64)] {
        match self {
            Age::Young => &[(1, 0.80), (2, 0.20)],
            Age::Middle => &[(1, 0.15), (2, 0.70), (3, 0.15)],
            Age::Old => &[(1, 0.05), (2, 0.25), (3, 0.70)],
        }
    }
}

/// One stand: its key and what it drew.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    /// Identifies the stand (spread over the whole of `u64`); what the fill sorts and seeds by.
    pub key: u64,
    /// Whether 95 % of the trees are one species.
    pub monoculture: bool,
    /// The age of the stand.
    pub age: Age,
    /// The draw of the main species of a monoculture, 0 to 1.
    main_roll: f64,
    /// The draw of the closeness, 0 to 1.
    close_roll: f64,
}

fn cell_index(v: f64) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to a range that fits in an i32; NaN becomes 0"
    )]
    let i = v.floor().clamp(-1.0e9, 1.0e9) as i32;
    i
}

fn finite_or_zero(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// The roll of a stand for one purpose, 0 to 1.
fn roll(key: u64, purpose: &str) -> f64 {
    unit_of(hash_of(key, &[PART, purpose], (0, 0), 0))
}

pub(super) fn stand_of(key: u64) -> Stand {
    let age_roll = roll(key, "age");
    let age = if age_roll < YOUNG_BELOW {
        Age::Young
    } else if age_roll < MIDDLE_BELOW {
        Age::Middle
    } else {
        Age::Old
    };
    Stand {
        key,
        monoculture: roll(key, "mono") < MONOCULTURE_SHARE,
        age,
        main_roll: roll(key, "main"),
        close_roll: roll(key, "close"),
    }
}

/// The stand at a place: the wood's when it is under 5 ha real, else the cell of the bent, jittered grid.
///
/// `at` is in map metres; only the sizes of the stands are real metres times `scale.horizontal`
/// (`Wood::area_m2` is in map square metres). A scale of 0, NaN or negative counts as 1.
#[must_use]
pub fn stand_at(seed: u64, scale: &Scale, wood: Option<Wood>, at: (f64, f64)) -> Stand {
    stand_of(stand_key(seed, scale, wood, at))
}

/// The key of the [`stand_at`] a place, for a caller that needs the stand's rolls only for some keys.
pub(super) fn stand_key(seed: u64, scale: &Scale, wood: Option<Wood>, at: (f64, f64)) -> u64 {
    let h = horizontal(scale);
    let h = if h.is_finite() { h } else { 1.0 };
    if let Some(w) = wood {
        let real_ha = w.area_m2 / (h * h) / 10_000.0;
        if real_ha < SMALL_WOOD_BELOW_HA {
            let col = i32::try_from(w.first_cell.0).unwrap_or(i32::MAX);
            let row = i32::try_from(w.first_cell.1).unwrap_or(i32::MAX);
            return hash_of(seed, &[PART, "wood"], (col, row), 0);
        }
    }
    let at = (finite_or_zero(at.0), finite_or_zero(at.1));
    let grid = Grid {
        part: PART,
        warp_lattices: (WARP_LATTICE_X, WARP_LATTICE_Y),
        cell_m: STAND_GRID_REAL_M,
        bend_m: WARP_M,
    };
    let (cx, cy) = grid.cell(seed, h, at);
    hash_of(seed, &[PART, "grid"], (cx, cy), 0)
}

/// A cell of a [`Grid`]: its column and row.
type GridCell = (i32, i32);

/// A jittered grid whose borders two value noises bend.
struct Grid {
    /// What the hashes are for.
    part: &'static str,
    /// The lattices of the bending noises.
    warp_lattices: (u32, u32),
    /// The side of a cell (real metres).
    cell_m: f64,
    /// How far the noises bend the borders (real metres).
    bend_m: f64,
}

impl Grid {
    /// `at` once it is bent.
    fn bent(&self, seed: u64, h: f64, at: (f64, f64)) -> (f64, f64) {
        let warp = |lattice: u32| {
            (value_noise(seed, lattice, at, WARP_WAVE_M * h) - 0.5) * 2.0 * self.bend_m * h
        };
        (
            at.0 + warp(self.warp_lattices.0),
            at.1 + warp(self.warp_lattices.1),
        )
    }

    /// The two cells whose jittered points are nearest to `at` (map metres) once it is bent, the nearest first, and how
    /// far the border between them is (map metres).
    fn border(&self, seed: u64, h: f64, at: (f64, f64)) -> Option<(GridCell, GridCell, f64)> {
        let p = self.bent(seed, h, at);
        let cell = self.cell_m * h;
        let (ci, cj) = (cell_index(p.0 / cell), cell_index(p.1 / cell));
        let points = HashPrefix::new(seed, &[self.part, "point"]);
        let mut near: Vec<(f64, GridCell, (f64, f64))> = (-2..=2)
            .flat_map(|dx| (-2..=2).map(move |dy| (dx, dy)))
            .map(|(dx, dy)| {
                let (cx, cy) = (ci.saturating_add(dx), cj.saturating_add(dy));
                let hash = points.hash((cx, cy), 0);
                let place =
                    |c: i32, roll: f64| (f64::from(c) + 0.5 + (roll - 0.5) * 2.0 * JITTER) * cell;
                let q = (place(cx, unit_of(hash)), place(cy, unit_of(hash << 32)));
                let d = (q.0 - p.0) * (q.0 - p.0) + (q.1 - p.1) * (q.1 - p.1);
                (d, (cx, cy), q)
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let [(d1, a, qa), (d2, b, qb), ..] = near.as_slice() else {
            return None;
        };
        let apart = (qa.0 - qb.0).hypot(qa.1 - qb.1);
        (apart > 0.0).then(|| (*a, *b, (d2 - d1) / (2.0 * apart)))
    }

    /// The cell whose jittered point is nearest to `at` (map metres) once it is bent.
    fn cell(&self, seed: u64, h: f64, at: (f64, f64)) -> (i32, i32) {
        let p = self.bent(seed, h, at);
        let cell = self.cell_m * h;
        let (ci, cj) = (cell_index(p.0 / cell), cell_index(p.1 / cell));
        // nearest of the jittered points of the 5 x 5 cells; a cell whose points cannot be nearer than the best so far
        // is skipped before its hash is made
        let mut best: Option<(f64, i32, i32)> = None;
        let points = HashPrefix::new(seed, &[self.part, "point"]);
        // the square of the least distance along one axis to the points of the cells around `c`
        let near = |c: i32, v: f64| {
            [0_i32, -1, 1, -2, 2].map(|d| {
                let c = c.saturating_add(d);
                let lo = (f64::from(c) + 0.5 - JITTER) * cell;
                let hi = (f64::from(c) + 0.5 + JITTER) * cell;
                let distance = (lo - v).max(v - hi).max(0.0);
                (c, distance * distance)
            })
        };
        let columns = near(ci, p.0);
        for (cy, lby2) in near(cj, p.1) {
            // (a whole row at once)
            if best.is_some_and(|(d, _, _)| lby2 >= d) {
                continue;
            }
            for (cx, lbx2) in columns {
                let lower = lbx2 + lby2;
                if let Some((d, _, _)) = best
                    && lower >= d
                {
                    continue;
                }
                let hash = points.hash((cx, cy), 0);
                let jx = unit_of(hash);
                let jy = unit_of(hash << 32);
                let px = (f64::from(cx) + 0.5 + (jx - 0.5) * 2.0 * JITTER) * cell;
                let py = (f64::from(cy) + 0.5 + (jy - 0.5) * 2.0 * JITTER) * cell;
                let d = (px - p.0) * (px - p.0) + (py - p.1) * (py - p.1);
                if best.is_none_or(|(b, _, _)| d < b) {
                    best = Some((d, cx, cy));
                }
            }
        }
        let (_, cx, cy) = best.unwrap_or((0.0, ci, cj));
        (cx, cy)
    }
}

/// The side of a cell of the grid whose borders are the gaps of the drawn thickets (real metres).
const GAP_GRID_REAL_M: f64 = 80.0;
/// The lattices of the noises that bend it.
const GAP_LATTICE_X: u32 = 40;
const GAP_LATTICE_Y: u32 = 41;
/// How far they bend it (real metres): little, as the width of a gap bends too.
const GAP_BEND_M: f64 = 8.0;
/// The part of the borders that are open.
const OPEN_BORDERS: f64 = 0.6;
/// No plant of a drawn thicket stands this near to an open border (map metres): with crowns of 1.5 to 2 m radius a gap of
/// about 1.5 m stays free.
const GAP_HALF_M: f64 = 2.5;

/// Whether `at` lies in a narrow gap between two drawn thickets of mountain pine (mountain forest design 2): along three
/// of five borders of a bent, jittered grid of 80 m real.
pub(super) fn in_thicket_gap(seed: u64, scale: &Scale, at: (f64, f64)) -> bool {
    let h = horizontal(scale);
    let h = if h.is_finite() { h } else { 1.0 };
    let grid = Grid {
        part: "pine_gap",
        warp_lattices: (GAP_LATTICE_X, GAP_LATTICE_Y),
        cell_m: GAP_GRID_REAL_M,
        bend_m: GAP_BEND_M,
    };
    let Some((a, b, distance_m)) = grid.border(seed, h, at) else {
        return false;
    };
    // (the same number from both sides)
    let (low, high) = (a.min(b), a.max(b));
    let roll = || {
        let borders = HashPrefix::new(seed, &["pine_gap", "border"]);
        let one = u32::try_from(borders.hash(low, 0) >> 32).unwrap_or(0);
        unit_of(borders.hash(high, one))
    };
    distance_m < GAP_HALF_M && roll() < OPEN_BORDERS
}

/// The factor of 2.4 to 4.8 on the plants of the patch of the dwarf-pine belt at `at` (measured density design 10), from
/// the seed and the cell of a jittered grid of 80 m real: a patch is a thresholded noise and has no identity, so the
/// factor belongs to the cell, and a patch that crosses a border has two.
pub(super) fn patch_factor(seed: u64, scale: &Scale, at: (f64, f64)) -> f64 {
    let h = horizontal(scale);
    let h = if h.is_finite() { h } else { 1.0 };
    let grid = Grid {
        part: "belt_patch",
        warp_lattices: (PATCH_LATTICE_X, PATCH_LATTICE_Y),
        cell_m: PATCH_GRID_REAL_M,
        bend_m: WARP_M,
    };
    let (cx, cy) = grid.cell(seed, h, at);
    let roll = unit_of(hash_of(seed, &["belt_patch", "factor"], (cx, cy), 0));
    PATCH_FACTOR_MIN + (PATCH_FACTOR_MAX - PATCH_FACTOR_MIN) * roll
}

fn usable(share: f64) -> f64 {
    if share.is_finite() && share > 0.0 {
        share
    } else {
        0.0
    }
}

fn is_spruce(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("picea")
}

fn starts_with_ci(name: &str, prefix: &str) -> bool {
    name.to_ascii_lowercase()
        .starts_with(&prefix.to_ascii_lowercase())
}

impl Stand {
    /// The closeness `k` of the crown spacing: `min(LOOSEST, CLOSEST + 0.4 * variation * roll)`; a variation that is
    /// not finite counts as 0, and one outside 0 to 1 is clamped.
    #[must_use]
    pub fn closeness(&self, variation: f64) -> f64 {
        let variation = if variation.is_finite() {
            variation.clamp(0.0, 1.0)
        } else {
            0.0
        };
        LOOSEST.min(CLOSEST + 0.4 * variation * self.close_roll)
    }

    /// The weights of `species` (prefix, share) in this stand, in the order of the input. A species with a share of
    /// 0 or not finite has weight 0.
    ///
    /// - A monoculture gives its main species 0.95 (1 when it is the only one) and the others the remaining 0.05 in
    ///   proportion to their shares. The main species is drawn from the list in proportion to the shares, a spruce
    ///   (`picea...`) counted three times.
    /// - A mixed stand gives every species its share (of the total) times a factor of 0.3 to 1.7 that comes from
    ///   the stand's key and the species' name.
    /// - `named` (from OpenStreetMap) replaces the drawn main species and makes the stand a monoculture of them: each
    ///   name takes an equal part of 0.95, the other 0.05 go to the species of the list that are not named. A list
    ///   entry whose prefix a name starts with is that species: it gets 0 and the name is appended at the end.
    /// - Zero total shares and no names give zeros.
    /// - Only the ratios count: a monoculture's and a named stand's weights sum to 1, but a mixed stand's do not
    ///   (share of the total times its factor), so a caller divides by the sum of the weights it uses.
    /// - A species listed twice gives a named species its part to the first entry only, 0 to later ones.
    #[must_use]
    pub fn weights(&self, species: &[(String, f64)], named: &[String]) -> Vec<(String, f64)> {
        let named: Vec<&str> = {
            let mut v: Vec<&str> = Vec::new();
            for n in named {
                if !n.is_empty() && !v.iter().any(|m| m.eq_ignore_ascii_case(n)) {
                    v.push(n);
                }
            }
            v
        };
        if !named.is_empty() {
            return Self::weights_named(species, &named);
        }
        let total: f64 = species.iter().map(|(_, s)| usable(*s)).sum();
        if total <= 0.0 {
            return species.iter().map(|(n, _)| (n.clone(), 0.0)).collect();
        }
        if !self.monoculture {
            return species
                .iter()
                .map(|(n, s)| {
                    let share = usable(*s) / total;
                    let r = unit_of(hash_of(self.key, &[PART, "factor", n], (0, 0), 0));
                    (n.clone(), share * (FACTOR_MIN + FACTOR_SPAN * r))
                })
                .collect();
        }
        // the main species: drawn in proportion to the shares, spruce times three
        let counted = |n: &str, s: f64| usable(s) * if is_spruce(n) { SPRUCE_WEIGHT } else { 1.0 };
        let drawn_total: f64 = species.iter().map(|(n, s)| counted(n, *s)).sum();
        let target = self.main_roll * drawn_total;
        let mut run = 0.0;
        let mut main = None;
        for (i, (n, s)) in species.iter().enumerate() {
            let c = counted(n, *s);
            if c <= 0.0 {
                continue;
            }
            run += c;
            main = Some(i);
            if target < run {
                break;
            }
        }
        let main_share = main.map_or(0.0, |i| species.get(i).map_or(0.0, |(_, s)| usable(*s)));
        let others = total - main_share;
        species
            .iter()
            .enumerate()
            .map(|(i, (n, s))| {
                let w = if Some(i) == main {
                    if others > 0.0 { MAIN_SHARE } else { 1.0 }
                } else if others > 0.0 {
                    (1.0 - MAIN_SHARE) * usable(*s) / others
                } else {
                    0.0
                };
                (n.clone(), w)
            })
            .collect()
    }

    fn weights_named(species: &[(String, f64)], named: &[&str]) -> Vec<(String, f64)> {
        let covered = |entry: &str| named.iter().any(|n| starts_with_ci(n, entry));
        let rest: f64 = species
            .iter()
            .filter(|(n, _)| !covered(n))
            .map(|(_, s)| usable(*s))
            .sum();
        let (named_total, rest_total) = if rest > 0.0 {
            (MAIN_SHARE, 1.0 - MAIN_SHARE)
        } else {
            (1.0, 0.0)
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of names; far below 2^52"
        )]
        let each = named_total / named.len() as f64;
        let mut out: Vec<(String, f64)> = Vec::with_capacity(species.len() + named.len());
        let mut placed = vec![false; named.len()];
        for (n, s) in species {
            let exact = named.iter().position(|m| m.eq_ignore_ascii_case(n));
            let w = if let Some(k) = exact {
                // a species listed twice gives the name its part to the first entry only
                match placed.get_mut(k) {
                    Some(p) if !*p => {
                        *p = true;
                        each
                    }
                    _ => 0.0,
                }
            } else if covered(n) {
                0.0
            } else {
                rest_total * usable(*s) / rest.max(f64::MIN_POSITIVE)
            };
            out.push((n.clone(), w));
        }
        for (m, done) in named.iter().zip(&placed) {
            if !done {
                out.push(((*m).to_owned(), each));
            }
        }
        out
    }
}
