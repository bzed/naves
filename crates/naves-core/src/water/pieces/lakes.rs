// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The planes of the lakes: which lakes get their water and how high it stands, the squares it is laid with, and the ground
//! they raise (water plan Task 6, ruling 9).
//!
//! **No edge of a plane shows.** What one sees of a lake is where the ground meets its water, never the edge of a square: the
//! [`shore`](super::shore) of the plan sees to it that the ground stands over the water all around, and lays the squares on
//! the terrain's own grid so that their edges run along that ground.
//!
//! **Lower and smaller before higher.** Where the shore of a lake lies too low, its level comes down first
//! ([`natural_levels`]), by [`LAKE_LOWER_FOR_SHORE_M`] at most; ground is raised by [`LAKE_RAISE_MAX_M`] at most; and where
//! that is not enough the lake ends before the low place.
//!
//! **A lake that would not look like one is left out** ([`LakePlanes::dropped`]): one of a few vertices, which the grid makes
//! a square hole of, and one whose water would have little in common with its outline. It gets no bed either.

use std::collections::{BTreeMap, BTreeSet};

use super::shore::{Around, Basin, PART_MIN};
use super::{
    LAKE_AGREEMENT_MIN, LAKE_KEPT_MIN, LAKE_LOWER_FOR_SHORE_M, LAKE_PLANES_MAX, LAKE_RAISE_MAX_M,
    LEAK_MIN_RISE_M, plane_pieces,
};
use crate::catalog::PieceCatalog;
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::validate::{Rule, Violation};
use crate::water::beds::ChannelAt;
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, Lake};
use crate::water::stands::Stand;
use crate::water::wet::WET_WIDTH_SHARE;

/// How much ground a lake may leave under its water outside its outline before it is reported, in square metres (fix
/// round 1, part B): a few vertices of a ragged shore are no finding.
pub const LAKE_LEAK_MIN_AREA_M2: f64 = 16.0;

/// The steps the level of a lake is tried in, in metres.
const LOWER_STEP_M: f64 = 0.25;

/// The part of a lake that keeps its water where its level needs no further lowering.
const WHOLE_SHARE: f64 = 0.98;

/// How much more of a lake a lower level must keep to be taken when none keeps the whole.
const BETTER_SHARE: f64 = 0.02;

/// How far the shore is raised at a level that suits the lake, in metres: what puts level ground over the water.
const LEVEL_SHORE_RAISE_M: f64 = 0.1;

/// The turn between the map and the frame of a plane: `yaw` radians. The frame's x axis is `(cos, -sin)` on the map and
/// its y axis `(sin, cos)`, as the model axes of a placed object are (`piece_transform`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    sin: f64,
    cos: f64,
}

impl Frame {
    /// The frame turned by `yaw` radians.
    #[must_use]
    pub fn new(yaw: f64) -> Frame {
        let (sin, cos) = yaw.sin_cos();
        Frame { sin, cos }
    }

    /// The place of the map point `p` in the frame.
    #[must_use]
    pub fn to_frame(self, p: Pt) -> Pt {
        (
            p.0 * self.cos - p.1 * self.sin,
            p.0 * self.sin + p.1 * self.cos,
        )
    }

    /// The map point of the place `q` of the frame: the inverse of [`Frame::to_frame`].
    #[must_use]
    pub fn to_map(self, q: Pt) -> Pt {
        (
            q.0 * self.cos + q.1 * self.sin,
            -q.0 * self.sin + q.1 * self.cos,
        )
    }
}

/// One plane of a lake: a square of the game's `lake_50x50`, turned and scaled.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    /// The lake it belongs to.
    pub lake: String,
    /// Its centre, in map metres.
    pub centre: Pt,
    /// Its turn in radians: none for the planes of a plan, which lie on the terrain's grid.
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
        let (x, y) = Frame::new(self.yaw).to_frame((p.0 - self.centre.0, p.1 - self.centre.1));
        x.abs() <= half && y.abs() <= half
    }

    /// The box of the map the square lies in, as (low corner, high corner).
    pub(crate) fn map_box(&self) -> (Pt, Pt) {
        let frame = Frame::new(self.yaw);
        let half = self.side_m.abs() / 2.0;
        let mut lo = (f64::INFINITY, f64::INFINITY);
        let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for corner in [(-half, -half), (half, -half), (half, half), (-half, half)] {
            let at = frame.to_map(corner);
            let at = (self.centre.0 + at.0, self.centre.1 + at.1);
            lo = (lo.0.min(at.0), lo.1.min(at.1));
            hi = (hi.0.max(at.0), hi.1.max(at.1));
        }
        (lo, hi)
    }
}

/// The planes of the lakes of a map, and the ground they raise: what [`crate::water::beds::carve`] digs the lake's bed
/// with (ruling 9).
///
/// The plan is made before the heights are solved, because the ground beside a lake must end above its water, which is the
/// carve's work. The carve applies [`LakePlanes::raised`] to every vertex that is not in a channel or in the water of a lake
/// and to no other.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LakePlanes {
    /// The planes, grouped by lake in the network's order and in the order they are laid in.
    pub planes: Vec<Plane>,
    /// Every vertex of a shore that is raised, by its index in [`Heightmap::h`], with the height it is raised to.
    pub raised: BTreeMap<usize, f64>,
    /// Every vertex of a shore that no road or other water makes, with the height the ground has to have there: the bed of a small
    /// stream that flows in gets a sill.
    pub shore: BTreeMap<usize, f64>,
    /// The vertices inside the outline of a lake that are not dug, by the lake: they are its shore, or a road beside them
    /// lies under its level.
    pub undug: BTreeMap<String, BTreeSet<usize>>,
    /// The lakes that get no water.
    pub dropped: BTreeMap<String, Dropped>,
    /// What a reader should know: a lake covered only as far as [`LAKE_PLANES_MAX`] allows, and a catalog with no plane model.
    pub warnings: Vec<String>,
}

/// A lake that gets no water.
#[derive(Debug, Clone, PartialEq)]
pub struct Dropped {
    /// A place in it.
    pub at: Pt,
    /// How many square metres its outline holds.
    pub area_m2: f64,
    /// Whether it is too small for the grid of the terrain; otherwise its shore is too low.
    pub small: bool,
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

/// The index of the vertex at `col` and `row` in [`Heightmap::h`].
fn vertex_of(base: &Heightmap, col: u32, row: u32) -> usize {
    usize::try_from(u64::from(row) * u64::from(base.size) + u64::from(col)).unwrap_or(usize::MAX)
}

/// The grid index of `value` metres, floored and clamped to 0 to `last`.
fn clamped_index(value: f64, last: u32) -> u32 {
    if !value.is_finite() {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a grid index, clamped to the grid's own size"
    )]
    let index = value.floor().clamp(0.0, f64::from(last)) as u32;
    index
}

/// Whether the grid of `base` can be read: it has cells and as many heights as its side says.
fn readable(base: &Heightmap) -> bool {
    let cell = f64::from(base.cell_m);
    base.size > 0
        && cell.is_finite()
        && cell > 0.0
        && base.h.len() == usize::try_from(base.size).unwrap_or(0).pow(2)
}

/// The vertices of the grid that lie in the box from `lo` to `hi`, as (first column, last column, first row, last row),
/// or `None` for a box wholly beside the grid.
fn vertex_box(base: &Heightmap, lo: Pt, hi: Pt) -> Option<(u32, u32, u32, u32)> {
    let finite = lo.0.is_finite() && lo.1.is_finite() && hi.0.is_finite() && hi.1.is_finite();
    if !(readable(base) && finite) {
        return None;
    }
    let cell = f64::from(base.cell_m);
    let last = base.size.saturating_sub(1);
    let reach = f64::from(last) * cell;
    if hi.0 < 0.0 || hi.1 < 0.0 || lo.0 > reach || lo.1 > reach {
        return None;
    }
    let first = |value: f64| clamped_index((value / cell).ceil(), last);
    let end = |value: f64| clamped_index((value / cell).floor(), last);
    Some((first(lo.0), end(hi.0), first(lo.1), end(hi.1)))
}

/// Which vertices of the grid lie in the water of a lake, even-odd over its outline and its islands.
pub(crate) struct WaterMask {
    cols: (u32, u32),
    rows: (u32, u32),
    width: usize,
    bits: Vec<bool>,
}

impl WaterMask {
    /// The mask of `lake` over the vertices of `base` its outline's box holds, or `None` for a lake with no vertex on the
    /// grid.
    pub(crate) fn new(base: &Heightmap, lake: &Lake) -> Option<WaterMask> {
        let mut lo = (f64::INFINITY, f64::INFINITY);
        let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in lake
            .outline
            .iter()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
        {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        let (c0, c1, r0, r1) = vertex_box(base, lo, hi)?;
        if c0 > c1 || r0 > r1 {
            return None;
        }
        let width = usize::try_from(c1 - c0).ok()?.checked_add(1)?;
        let height = usize::try_from(r1 - r0).ok()?.checked_add(1)?;
        let mut bits = vec![false; width.checked_mul(height)?];
        let cell = f64::from(base.cell_m);
        let mut crossings: Vec<f64> = Vec::new();
        for row in r0..=r1 {
            let y = f64::from(row) * cell;
            crossings.clear();
            for ring in std::iter::once(&lake.outline).chain(lake.holes.iter()) {
                for pair in ring.windows(2) {
                    let &[a, b] = pair else {
                        continue;
                    };
                    // the half-open rule: a point of the ring counts for the edge above it, so that a corner crosses once
                    if (a.1 > y) != (b.1 > y) {
                        let x = a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1);
                        if x.is_finite() {
                            crossings.push(x);
                        }
                    }
                }
            }
            crossings.sort_by(f64::total_cmp);
            let line = usize::try_from(row - r0).ok()?.checked_mul(width)?;
            for &[from, to] in crossings.as_chunks::<2>().0 {
                // the columns whose x lies in [from, to)
                let first = (from / cell).ceil().max(f64::from(c0));
                let after = (to / cell).ceil().min(f64::from(c1) + 1.0);
                let mut col = first;
                while col < after {
                    let at = clamped_index(col, c1);
                    if let Some(bit) = bits.get_mut(line + usize::try_from(at - c0).ok()?) {
                        *bit = true;
                    }
                    col += 1.0;
                }
            }
        }
        Some(WaterMask {
            cols: (c0, c1),
            rows: (r0, r1),
            width,
            bits,
        })
    }

    /// The first and the last column and row it is over.
    pub(crate) fn extent(&self) -> ((u32, u32), (u32, u32)) {
        (self.cols, self.rows)
    }

    /// Whether the vertex at `col` and `row` lies in the water.
    pub(crate) fn holds(&self, col: u32, row: u32) -> bool {
        if col < self.cols.0 || col > self.cols.1 || row < self.rows.0 || row > self.rows.1 {
            return false;
        }
        let at = usize::try_from(row - self.rows.0)
            .unwrap_or(usize::MAX)
            .saturating_mul(self.width)
            .saturating_add(usize::try_from(col - self.cols.0).unwrap_or(usize::MAX));
        self.bits.get(at).copied().unwrap_or(false)
    }

    /// Whether the box around it, a square of water wide, meets that of `other`.
    fn near(&self, other: &WaterMask) -> bool {
        let beside = 256;
        let meets = |a: (u32, u32), b: (u32, u32)| {
            a.0 <= b.1.saturating_add(beside) && b.0 <= a.1.saturating_add(beside)
        };
        meets(self.cols, other.cols) && meets(self.rows, other.rows)
    }

    /// The place of the middle one of its vertices, on a grid of `cell` metres, or the middle of its box where it holds none.
    fn middle(&self, cell: f64) -> Option<Pt> {
        let held: Vec<usize> = (0..self.bits.len())
            .filter(|&at| self.bits.get(at).copied().unwrap_or(false))
            .collect();
        let at = held
            .get(held.len() / 2)
            .copied()
            .unwrap_or(self.bits.len() / 2);
        let part = |index: usize, first: u32| {
            u32::try_from(index)
                .ok()
                .map(|index| f64::from(first + index) * cell)
        };
        Some((
            part(at.checked_rem(self.width)?, self.cols.0)?,
            part(at.checked_div(self.width)?, self.rows.0)?,
        ))
    }
}

/// The ground of the vertices of `base` that `stands` lie on, with a cell on either side.
fn road_ground<'a>(
    base: &Heightmap,
    stands: impl Iterator<Item = &'a Stand>,
) -> BTreeMap<usize, f64> {
    let cell = f64::from(base.cell_m);
    // the nearest stand of each vertex: how far off, and its height
    let mut nearest: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    for stand in stands {
        let out = stand.half_m / WET_WIDTH_SHARE + cell;
        let Some((c0, c1, r0, r1)) = vertex_box(
            base,
            (stand.at.0 - out, stand.at.1 - out),
            (stand.at.0 + out, stand.at.1 + out),
        ) else {
            continue;
        };
        for row in r0..=r1 {
            for col in c0..=c1 {
                let p = (f64::from(col) * cell, f64::from(row) * cell);
                let distance = (p.0 - stand.at.0).hypot(p.1 - stand.at.1);
                if distance <= out {
                    let entry = nearest
                        .entry(vertex_of(base, col, row))
                        .or_insert((distance, stand.height_m));
                    if distance < entry.0 {
                        *entry = (distance, stand.height_m);
                    }
                }
            }
        }
    }
    nearest
        .into_iter()
        .map(|(vertex, (_, height))| (vertex, height))
        .collect()
}

/// The square metres inside `ring`.
fn area_of(ring: &[Pt]) -> f64 {
    ring.windows(2)
        .map(|pair| {
            let &[a, b] = pair else { return 0.0 };
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
        .abs()
        / 2.0
}

/// The lakes that get water, each with its vertices, and what lies around them.
struct Lakes<'a> {
    base: &'a Heightmap,
    wet: Vec<(&'a Lake, WaterMask, f64)>,
    roads: BTreeMap<usize, f64>,
    channels: BTreeMap<usize, ChannelAt>,
}

impl<'a> Lakes<'a> {
    fn of(
        base: &'a Heightmap,
        net: &'a FlowNetwork,
        levels: &Levels,
        stands: &[Stand],
    ) -> Lakes<'a> {
        let wet = net
            .lakes
            .iter()
            .filter(|lake| holds_water(lake, levels))
            .filter_map(|lake| {
                let level = *levels.lake_level.get(&lake.id)?;
                Some((lake, WaterMask::new(base, lake)?, level))
            })
            .collect();
        Lakes {
            base,
            wet,
            roads: road_ground(base, stands.iter()),
            channels: crate::water::beds::channel_water(base, net, levels),
        }
    }

    /// The lake `index` at `level`, with its shore found; with `fill` the water goes into the hollows beside it.
    fn basin(&self, index: usize, level: f64, raise_max_m: f64, fill: bool) -> Option<Basin<'_>> {
        let (lake, mask, _) = self.wet.get(index)?;
        // an island that lies under the water goes under it only where the hollows do: the lake first comes down for it
        let filled = if fill {
            let whole = Lake {
                holes: Vec::new(),
                ..(*lake).clone()
            };
            Some(WaterMask::new(self.base, &whole)?)
        } else {
            None
        };
        let around = Around {
            base: self.base,
            lake,
            level,
            roads: &self.roads,
            channels: &self.channels,
            lakes: self
                .wet
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, (_, mask, level))| (mask, *level))
                .filter(|(other, _)| other.near(mask))
                .collect(),
        };
        let mut basin = Basin::new(around, mask, filled.as_ref(), raise_max_m)?;
        if fill {
            basin.fill();
        }
        basin.settle();
        Some(basin)
    }
}

/// Whether `lake` gets a level and a bed: OpenStreetMap does not draw it intermittent and it is no area of a river.
fn holds_water(lake: &Lake, levels: &Levels) -> bool {
    !lake.intermittent
        && lake.has_level()
        && lake.outline.len() >= 4
        && levels
            .lake_level
            .get(&lake.id)
            .is_some_and(|level| level.is_finite())
}

/// The level of each lake that has to come down for its shore to stand over it, by the lake: the highest in steps of
/// 25 cm, at most [`LAKE_LOWER_FOR_SHORE_M`] down, at which the lake keeps its whole water without ground built
/// up for it and without a hollow filled beside it, else the one that keeps the most of it.
#[must_use]
pub fn natural_levels(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    stands: &[Stand],
) -> BTreeMap<String, f64> {
    let _span = tracing::debug_span!("fn.water.natural_levels").entered();
    let mut out = BTreeMap::new();
    if !readable(base) {
        return out;
    }
    let lakes = Lakes::of(base, net, levels, stands);
    for (index, (lake, _, level)) in lakes.wet.iter().enumerate() {
        let kept = |drop: f64, raise: f64, fill: bool| {
            lakes
                .basin(index, level - drop, raise, fill)
                .map_or(0.0, |basin| basin.kept())
        };
        let steps = || {
            std::iter::successors(Some(0.0), |drop| Some(drop + LOWER_STEP_M))
                .take_while(|drop| *drop <= LAKE_LOWER_FOR_SHORE_M + 1e-9)
        };
        let drop = steps()
            .find(|&drop| kept(drop, LEVEL_SHORE_RAISE_M, false) >= WHOLE_SHARE)
            .unwrap_or_else(|| {
                steps()
                    .map(|drop| (drop, kept(drop, LAKE_RAISE_MAX_M, true)))
                    .fold((0.0, 0.0), |best, (drop, kept)| {
                        if kept > best.1 + BETTER_SHARE {
                            (drop, kept)
                        } else {
                            best
                        }
                    })
                    .0
            });
        if drop > 0.0 {
            out.insert(lake.id.clone(), level - drop);
        }
    }
    out
}

/// The planes of the lakes of `net` at their `levels`, and the ground they raise out of the water (ruling 9).
///
/// A lake OpenStreetMap draws intermittent, and an area of a river, which has no level of its own, get no plane, and a
/// catalog with no plane model gets no plane and no raise. The plan is made on `base`, the ground before the beds are dug,
/// because the carve raises the shore with it.
#[must_use]
pub fn lake_planes(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    catalog: &PieceCatalog,
) -> LakePlanes {
    lake_planes_beside(base, net, levels, catalog, &[])
}

/// [`lake_planes`] beside the roads, tracks and lots that are built: the lake ends before one of `stands` that lies under its
/// level, so that it is smaller and the road dry.
#[must_use]
pub fn lake_planes_beside(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    catalog: &PieceCatalog,
    stands: &[Stand],
) -> LakePlanes {
    let _span = tracing::debug_span!("fn.water.lake_planes").entered();
    let mut plan = LakePlanes::default();
    if !readable(base) {
        return plan;
    }
    if plane_pieces(catalog).is_empty() {
        if net.lakes.iter().any(|lake| holds_water(lake, levels)) {
            plan.warnings.push(
                "the catalog holds no water plane, so the lakes of the map are laid without a water surface".to_string(),
            );
        }
        return plan;
    }
    let lakes = Lakes::of(base, net, levels, stands);
    for (index, (lake, mask, level)) in lakes.wet.iter().enumerate() {
        let Some(basin) = lakes.basin(index, *level, LAKE_RAISE_MAX_M, true) else {
            continue;
        };
        let small = basin.size() < PART_MIN;
        let unlike = basin
            .agreement()
            .is_some_and(|share| share < LAKE_AGREEMENT_MIN);
        if small || basin.kept() < LAKE_KEPT_MIN || unlike {
            let Some(at) = mask.middle(f64::from(base.cell_m)) else {
                continue;
            };
            plan.dropped.insert(
                lake.id.clone(),
                Dropped {
                    at,
                    area_m2: area_of(&lake.outline),
                    small: small || basin.kept() >= LAKE_KEPT_MIN,
                },
            );
            continue;
        }
        let (tiles, all) = basin.tiles(LAKE_PLANES_MAX.saturating_sub(plan.planes.len()));
        if !all {
            plan.warnings.push(format!(
                "the lake {} is covered with water planes only as far as the cap of {LAKE_PLANES_MAX} planes for the map \
                 allows: the rest of it has no water surface",
                lake.id
            ));
        }
        plan.planes
            .extend(tiles.into_iter().map(|(centre, side_m)| Plane {
                lake: lake.id.clone(),
                centre,
                yaw: 0.0,
                side_m,
            }));
        for (vertex, target) in basin.raised() {
            let entry = plan.raised.entry(vertex).or_insert(target);
            *entry = entry.max(target);
        }
        for (vertex, target) in basin.shore() {
            let entry = plan.shore.entry(vertex).or_insert(target);
            *entry = entry.max(target);
        }
        let undug = basin.undug();
        if !undug.is_empty() {
            plan.undug.insert(lake.id.clone(), undug);
        }
    }
    plan
}

/// The water that stands over dry ground in the planes of the lakes, one finding per lake at the worst place (fix round 1,
/// part B).
///
/// `ground` is the ground of a vertex as the carve leaves it. A vertex in a plane and outside the lake's water whose ground
/// lies more than [`LEAK_MIN_RISE_M`] under the lake's level shows the water over land, next to a channel as anywhere else.
/// The finding comes where those vertices make [`LAKE_LEAK_MIN_AREA_M2`] square metres or more, and names the lake, that
/// area, and the deepest of them.
pub(crate) fn lake_leaks(
    base: &Heightmap,
    net: &FlowNetwork,
    levels: &Levels,
    planes: &LakePlanes,
    ground: &dyn Fn(usize) -> Option<f64>,
) -> Vec<Violation> {
    let mut found = Vec::new();
    if !readable(base) {
        return found;
    }
    let cell = f64::from(base.cell_m);
    let mut by_lake: BTreeMap<&str, Vec<&Plane>> = BTreeMap::new();
    for plane in &planes.planes {
        by_lake.entry(plane.lake.as_str()).or_default().push(plane);
    }
    for lake in &net.lakes {
        let (Some(ones), Some(&level)) = (
            by_lake.get(lake.id.as_str()),
            levels.lake_level.get(&lake.id),
        ) else {
            continue;
        };
        let Some(mask) = WaterMask::new(base, lake) else {
            continue;
        };
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut area = 0.0_f64;
        let mut worst: Option<(f64, Pt)> = None;
        for plane in ones {
            let (lo, hi) = plane.map_box();
            let Some((c0, c1, r0, r1)) = vertex_box(base, lo, hi) else {
                continue;
            };
            for row in r0..=r1 {
                for col in c0..=c1 {
                    let p = (f64::from(col) * cell, f64::from(row) * cell);
                    if !plane.holds(p) || mask.holds(col, row) {
                        continue;
                    }
                    let index = vertex_of(base, col, row);
                    let Some(height) = ground(index) else {
                        continue;
                    };
                    let depth = level - height;
                    if depth.is_finite() && depth > LEAK_MIN_RISE_M && seen.insert(index) {
                        area += cell * cell;
                        if worst.is_none_or(|(have, _)| depth > have) {
                            worst = Some((depth, p));
                        }
                    }
                }
            }
        }
        if let Some((depth, at)) = worst
            && area >= LAKE_LEAK_MIN_AREA_M2
        {
            found.push(Violation {
                rule: Rule::WaterLeak,
                at,
                message: format!(
                    "the water of lake {} lies over {area:.0} m2 of ground outside its outline, up to {depth:.2} m at the \
                     worst place: an island drawn there, or the channel of a waterway that flows in or out of the lake, lies under \
                     the water",
                    lake.id
                ),
            });
        }
    }
    found
}
