// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Trees spaced by their crowns.
//!
//! A preset with [`FillPreset::crowns`](super::FillPreset::crowns) draws a tree first and then looks for a place
//! for it: two trees stand at least `max(spacing, (k1 + k2) / 2 * (r1 + r2))` apart, `r` the crown radii and `k`
//! the closeness of their stands. The places are the Poisson candidates of the tile (the same stream as every other
//! fill, drawn at a part of `spacing_m`), the stands of the places come from [`CrownSpacing::stand`].
//!
//! The distance two trees keep is at most [`TILE_M`], because only the adjacent tiles are seen. A `FillPoint` of the
//! preset whose closeness is not finite or is negative counts with `k = 0` (the least distance and its crown
//! only). A place whose `k` is not finite and positive (a density of 0, a factor of 0, a NaN closeness) takes
//! no tree. The `share` of a place is asked when it is first tried.
//!
//! Tiles are done in four passes by the colour `(x mod 2) + 2 (y mod 2)`: no two tiles of one colour touch, and a
//! tile sees the finished trees of its neighbours of lower colour, so no seam shows and the result does not depend
//! on the thread count or on which tiles are asked for (a tile is widened by the tiles it needs, which are computed
//! and not returned). The thinning by the share comes last and changes nothing else: the spacing uses every tree
//! that was placed.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rayon::prelude::*;

use super::{
    Bounds, FillArea, FillContext, FillPoint, FillPreset, Prepared, TILE_M, Tile, accepts,
    cell_index, hash_of, in_bounds, in_rings, line_and_point_objects, make_object, poisson,
    rng_for, scale_of, tile_origin, touches_tile,
};
use crate::objects::GeneratedObject;

/// What the crown spacing of a preset needs to know.
#[derive(Clone, Copy)]
pub struct CrownSpacing<'a> {
    /// The stand of a place for a preset key, and its closeness k.
    pub stand: &'a (dyn Fn(&str, (f64, f64)) -> StandSpacing + Sync),
    /// The crown radius of a model at scale 1, in metres.
    pub radius_m: &'a (dyn Fn(&str) -> f64 + Sync),
}

/// The stand of a place and how closely its trees stand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandSpacing {
    /// Names the stand; the trees of one stand are placed together, the stands in ascending key.
    pub key: u64,
    /// The closeness k of the stand, before the density and the area's factor are applied.
    pub closeness: f64,
    /// The closeness and the share of the place come from measured tree cover: the steep slope, which the data
    /// already knows, takes nothing from the share.
    pub measured: bool,
    /// A factor on the crown radius of a tree at this place: what the caller changes of its scale after the fill,
    /// so that the spacing and the cover are those of the tree that will stand there. 1 for no change.
    pub shrink: f64,
    /// A least distance between trees at this place that is smaller than the preset's `spacing_m`, `None` where the
    /// preset's holds. Such places are filled a second time, after all others and with candidates of their own, so
    /// that no tree elsewhere in the tile moves for them.
    pub least_m: Option<f64>,
}

/// The kept trees of the asked tiles: tile, then the index of the area that owns them and the tree.
pub(super) type Kept = BTreeMap<Tile, Vec<(usize, GeneratedObject)>>;

/// The candidate pool of a crowned preset is drawn at this part of `spacing_m` (never below the sampler's least
/// spacing): with the pool at the spacing small crowns found too few places to cover the ground. Measured (spacing 3,
/// k 0.85, scale 0.9 to 1.1, ground covered in the middle tiles of a map, mean / worst tile) for the factors 0.5, 0.6
/// and 0.7: radius 2 0.589/0.580, 0.548/0.540, 0.524/0.517; radius 4 0.658/0.649, 0.645/0.636, 0.626/0.616; radii 2
/// and 3.6 at 80:20 0.548/0.533, 0.536/0.527, 0.522/0.515. 0.6 is the coarsest with a margin of 0.03 over 0.5 in the
/// mean. `spacing_m` stays the least distance between trees.
const POOL_FACTOR: f64 = 0.6;
/// A stand is full when this many draws in a row found no place (or when its cover target is reached after a draw
/// that found none).
const MISSES: u32 = 8;
/// The step of the draws of a stand: the golden ratio, which spreads a sequence of draws most evenly over `0..1`.
const GOLDEN_STEP: f64 = 0.618_033_988_749_894_9;
/// The cell of the grid of placed trees (metres).
const TREE_CELL_M: f64 = 8.0;
/// The side of a grid of areas (metres).
const AREA_CELL_M: f64 = 32.0;
const NONE: u32 = u32::MAX;

/// A tree that stands: where, its crown radius and its closeness.
#[derive(Debug, Clone, Copy)]
struct Placed {
    at: (f64, f64),
    r: f64,
    k: f64,
}

/// A tree of the tile, with what the output needs.
struct Tree {
    placed: Placed,
    kept: Option<(usize, GeneratedObject)>,
}

/// The kept trees of the tile that the area `ai` owns, in the order of their candidates (the list of a tile is
/// sorted by owner).
pub(super) fn of_area(
    kept: &Kept,
    tile: Tile,
    ai: usize,
) -> impl Iterator<Item = &GeneratedObject> {
    let list = kept.get(&tile).map_or(&[][..], Vec::as_slice);
    let from = list.partition_point(|(a, _)| *a < ai);
    list.iter()
        .skip(from)
        .take_while(move |(a, _)| *a == ai)
        .map(|(_, o)| o)
}

/// The cover (share of the stand's places under a crown) from which a draw that finds no place ends the stand,
/// for the closeness `k` of its places (the mean): `0.38 / k^2`, at most 0.7. About what trees of one size cover when
/// the stand is full of them (k 0.85: 0.53, k 0.65: 0.9 and so 0.7); a stand of large trees with a few small ones
/// stops when its large trees are done and is not filled up with small ones, while a stand of small trees in
/// which a rare large tree finds no place goes on until it is covered.
fn cover_target(ks: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = ks.fold((0.0, 0_u32), |(sum, n), k| (sum + k, n + 1));
    if n == 0 {
        return 0.0;
    }
    let k = sum / f64::from(n);
    (0.38 / sq(k)).min(0.7)
}

fn colour(t: Tile) -> i32 {
    t.0.rem_euclid(2) + 2 * t.1.rem_euclid(2)
}

/// `h` as a number in `0..1`.
fn hash_unit(h: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "53 bits are kept, which a f64 holds exactly"
    )]
    let bits = (h >> 11) as f64;
    bits * (1.0 / 9_007_199_254_740_992.0)
}

/// `v` (metres from the origin of a grid) as a cell index in `0..n`.
fn cell_of(v: f64, cell: f64, n: usize) -> usize {
    usize::try_from(cell_index(v, cell).max(0))
        .unwrap_or(0)
        .min(n.saturating_sub(1))
}

fn slot(n: usize, cx: usize, cy: usize) -> usize {
    cy.saturating_mul(n).saturating_add(cx)
}

fn sq(v: f64) -> f64 {
    v * v
}

/// The crown radius of `model` at `scale`; one that is not finite and positive counts as half the spacing.
fn crown_radius(crown: &CrownSpacing<'_>, model: &str, scale: f64, spacing: f64) -> f64 {
    let r = (crown.radius_m)(model) * scale;
    if r.is_finite() && r > 0.0 {
        r
    } else {
        spacing / 2.0
    }
}

/// The distance two trees keep: at least the spacing, `(k1 + k2) / 2 * (r1 + r2)`, and at most [`TILE_M`] (only
/// the trees of the adjacent tiles are seen, so a larger distance is not kept).
fn needed(spacing: f64, a: &Placed, b: &Placed) -> f64 {
    let crowns = f64::midpoint(a.k, b.k) * (a.r + b.r);
    // a NaN counts as the largest distance seen, and no distance is kept beyond the neighbour tiles
    let crowns = if crowns.is_nan() { TILE_M } else { crowns };
    spacing.max(crowns).min(TILE_M)
}

/// The trees around a tile in a grid of cells.
struct TreeGrid {
    x0: f64,
    y0: f64,
    n: usize,
    head: Vec<u32>,
    next: Vec<u32>,
    trees: Vec<Placed>,
    k_max: f64,
    r_max: f64,
}

impl TreeGrid {
    /// A grid over the tile and the ring of tiles around it.
    fn around(tile: Tile) -> Self {
        let (x0, y0) = tile_origin(tile);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "three tiles of 256 m in cells of 8 m: 96"
        )]
        let n = (3.0 * TILE_M / TREE_CELL_M).ceil() as usize;
        TreeGrid {
            x0: x0 - TILE_M,
            y0: y0 - TILE_M,
            n,
            head: vec![NONE; n * n],
            next: Vec::new(),
            trees: Vec::new(),
            k_max: 0.0,
            r_max: 0.0,
        }
    }

    fn insert(&mut self, t: Placed) {
        let at = slot(
            self.n,
            cell_of(t.at.0 - self.x0, TREE_CELL_M, self.n),
            cell_of(t.at.1 - self.y0, TREE_CELL_M, self.n),
        );
        let Ok(id) = u32::try_from(self.trees.len()) else {
            return;
        };
        if let Some(head) = self.head.get_mut(at) {
            self.next.push(*head);
            *head = id;
            self.trees.push(t);
            self.k_max = self.k_max.max(t.k);
            self.r_max = self.r_max.max(t.r);
        }
    }

    /// No tree is nearer to `t` than the two need.
    fn fits(&self, t: &Placed, spacing: f64) -> bool {
        let reach = needed(
            spacing,
            t,
            &Placed {
                at: t.at,
                r: self.r_max,
                k: self.k_max,
            },
        );
        let lo = |v: f64| cell_of(v - reach, TREE_CELL_M, self.n);
        let (x0, x1) = (
            lo(t.at.0 - self.x0),
            cell_of(t.at.0 - self.x0 + reach, TREE_CELL_M, self.n),
        );
        let (y0, y1) = (
            lo(t.at.1 - self.y0),
            cell_of(t.at.1 - self.y0 + reach, TREE_CELL_M, self.n),
        );
        for cy in y0..=y1 {
            for cx in x0..=x1 {
                let mut at = self.head.get(slot(self.n, cx, cy)).copied().unwrap_or(NONE);
                while at != NONE {
                    let Some(other) = usize::try_from(at).ok().and_then(|i| self.trees.get(i))
                    else {
                        break;
                    };
                    let d2 = sq(other.at.0 - t.at.0) + sq(other.at.1 - t.at.1);
                    if d2 < sq(needed(spacing, t, other)) {
                        return false;
                    }
                    at = usize::try_from(at)
                        .ok()
                        .and_then(|i| self.next.get(i))
                        .copied()
                        .unwrap_or(NONE);
                }
            }
        }
        true
    }
}

/// A candidate of the tile that can still take a tree.
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent facts of a place: planted, life, usable for the cover, under a crown"
)]
struct Spot {
    n: usize,
    at: (f64, f64),
    /// The area that owns the place (index into the added areas).
    owner: usize,
    k: f64,
    /// [`StandSpacing::shrink`] of the place.
    shrink: f64,
    /// [`StandSpacing::least_m`] of the place.
    least_m: Option<f64>,
    /// A tree of the first pass stands here.
    planted: bool,
    stand: u64,
    /// The probability that a tree here stays after the thinning, from the `share`, which is asked when the place is
    /// first tried.
    keep: Option<f64>,
    /// The scale of a tree here, from a hash of the place; computed when a model is first drawn for it.
    scale: Option<f64>,
    /// The part of the probability that the slope leaves.
    slope_share: f64,
    alive: bool,
    /// Not killed by a share of 0 or a `choose` of `None`: counts for the cover of the stand.
    usable: bool,
    /// Lies under the crown of a tree (of this tile or of a neighbour's).
    covered: bool,
    /// The smallest crown radius that found no room here. Trees are only added, so this and every larger one never
    /// will.
    too_large: f64,
}

/// The spots of a tile in a grid of the preset's spacing, to kill those near a tree.
struct SpotGrid {
    n: usize,
    cell: f64,
    x0: f64,
    y0: f64,
    head: Vec<u32>,
    next: Vec<u32>,
}

impl SpotGrid {
    fn new(tile: Tile, cell: f64, spots: &[Spot]) -> Self {
        let (x0, y0) = tile_origin(tile);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a tile of 256 m in cells of at least 0.5 m: 512"
        )]
        let n = (TILE_M / cell).ceil() as usize + 1;
        let mut grid = SpotGrid {
            n,
            cell,
            x0,
            y0,
            head: vec![NONE; n * n],
            next: vec![NONE; spots.len()],
        };
        for (i, s) in spots.iter().enumerate() {
            let at = grid.slot_of(s.at);
            if let (Some(head), Some(next), Ok(id)) = (
                grid.head.get_mut(at),
                grid.next.get_mut(i),
                u32::try_from(i),
            ) {
                *next = *head;
                *head = id;
            }
        }
        grid
    }

    fn slot_of(&self, p: (f64, f64)) -> usize {
        slot(
            self.n,
            cell_of(p.0 - self.x0, self.cell, self.n),
            cell_of(p.1 - self.y0, self.cell, self.n),
        )
    }

    /// Calls `f` for the spots nearer than `r` to `p`.
    fn near(&self, spots: &mut [Spot], p: (f64, f64), r: f64, mut f: impl FnMut(&mut Spot)) {
        let r = r.min(TILE_M);
        let range = |v: f64, o: f64| {
            (
                cell_of(v - r - o, self.cell, self.n),
                cell_of(v + r - o, self.cell, self.n),
            )
        };
        let (x0, x1) = range(p.0, self.x0);
        let (y0, y1) = range(p.1, self.y0);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let mut at = self.head.get(slot(self.n, x, y)).copied().unwrap_or(NONE);
                while at != NONE {
                    let Some(i) = usize::try_from(at).ok() else {
                        break;
                    };
                    if let Some(s) = spots.get_mut(i)
                        && sq(s.at.0 - p.0) + sq(s.at.1 - p.1) < sq(r)
                    {
                        f(s);
                    }
                    at = self.next.get(i).copied().unwrap_or(NONE);
                }
            }
        }
    }
}

/// The areas of one stream that reach a tile, found by 32 m cell.
struct AreaGrid<'p, 'a> {
    areas: Vec<(usize, &'p Prepared<'a>)>,
    x0: f64,
    y0: f64,
    n: usize,
    cells: Vec<Vec<usize>>,
}

impl<'p, 'a> AreaGrid<'p, 'a> {
    fn new(tile: Tile, areas: Vec<(usize, &'p Prepared<'a>)>) -> Self {
        let (x0, y0) = tile_origin(tile);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a tile of 256 m in cells of 32 m: 8"
        )]
        let n = (TILE_M / AREA_CELL_M).ceil() as usize;
        let mut cells = vec![Vec::new(); n * n];
        for (i, (_, prep)) in areas.iter().enumerate() {
            let b = prep.bounds;
            for cy in cell_of(b.1 - y0, AREA_CELL_M, n)..=cell_of(b.3 - y0, AREA_CELL_M, n) {
                for cx in cell_of(b.0 - x0, AREA_CELL_M, n)..=cell_of(b.2 - x0, AREA_CELL_M, n) {
                    if let Some(cell) = cells.get_mut(slot(n, cx, cy)) {
                        cell.push(i);
                    }
                }
            }
        }
        AreaGrid {
            areas,
            x0,
            y0,
            n,
            cells,
        }
    }

    /// The first area (in the list) with the place inside, and the product of the factors of all that hold it.
    fn at(&self, p: (f64, f64)) -> Option<(usize, f64)> {
        let cell = self.cells.get(slot(
            self.n,
            cell_of(p.0 - self.x0, AREA_CELL_M, self.n),
            cell_of(p.1 - self.y0, AREA_CELL_M, self.n),
        ))?;
        let mut owner = None;
        let mut factor = 1.0;
        for &i in cell {
            let Some((ai, prep)) = self.areas.get(i) else {
                continue;
            };
            if in_bounds(prep.bounds, p) && in_rings(&prep.area.rings, p.0, p.1) {
                owner.get_or_insert(*ai);
                factor *= prep.area.density_factor;
            }
        }
        owner.map(|o| (o, factor))
    }
}

/// What one stream needs to place a tile.
struct Stream<'p, 'a, 'c> {
    ctx: &'p FillContext<'c>,
    crown: &'p CrownSpacing<'p>,
    key: &'a str,
    preset: &'a FillPreset,
    adds: &'p [Prepared<'a>],
    clears: &'p [(&'a FillArea, Bounds)],
}

/// The candidates of the tile that can take a tree, with what the placement needs to know of each.
fn spots_of(
    s: &Stream<'_, '_, '_>,
    tile: Tile,
    area_grid: &AreaGrid<'_, '_>,
    clears: &[&(&FillArea, Bounds)],
    pool: Vec<(f64, f64)>,
    first_n: usize,
    small_only: bool,
) -> Vec<Spot> {
    let (ctx, preset) = (s.ctx, s.preset);
    let (x0, y0) = tile_origin(tile);
    let mut spots: Vec<Spot> = Vec::new();
    for (n, q) in (first_n..).zip(pool) {
        let at = (x0 + q.0, y0 + q.1);
        if at.0 >= ctx.map_size_m || at.1 >= ctx.map_size_m {
            continue;
        }
        let Some((owner, factor)) = area_grid.at(at) else {
            continue;
        };
        if clears
            .iter()
            .any(|(c, b)| in_bounds(*b, at) && in_rings(&c.rings, at.0, at.1))
        {
            continue;
        }
        let stand = (s.crown.stand)(s.key, at);
        // (the second pass asks for places with a smaller least distance only)
        if small_only && stand.least_m.is_none() {
            continue;
        }
        let k = stand.closeness / (ctx.density * factor).sqrt();
        if !(k.is_finite() && k > 0.0) {
            continue;
        }
        let slope = f64::from(ctx.heightmap.sample(at.0, at.1).slope_deg());
        let slope_share = preset.slope_share(slope);
        if slope_share <= 0.0 || (ctx.blocked)(at, preset.form) {
            continue;
        }
        spots.push(Spot {
            n,
            at,
            owner,
            k,
            shrink: stand.shrink,
            least_m: stand.least_m.filter(|m| *m > 0.0 && *m < preset.spacing_m),
            planted: false,
            stand: stand.key,
            keep: None,
            scale: None,
            slope_share: if stand.measured { 1.0 } else { slope_share },
            alive: true,
            usable: true,
            covered: false,
            too_large: f64::INFINITY,
        });
    }
    spots
}

/// What a drawn tree does on a place.
enum Try {
    /// The place is dead.
    Dead,
    /// The tree takes the place: model, scale and the tree.
    Fits(String, f64, Placed),
    /// Another tree is too near.
    Fails,
}

/// A tile of a stream while its trees are placed.
struct Work<'p, 'a, 'c> {
    s: &'p Stream<'p, 'a, 'c>,
    tile: Tile,
    spots: Vec<Spot>,
    spot_grid: SpotGrid,
    grid: TreeGrid,
    /// The least distance between two trees in this pass.
    spacing: f64,
    /// The name of the pass, for the draws of its stands.
    draws: &'static str,
    /// The usable places of the stand being filled and how many of them lie under a crown.
    usable: usize,
    covered: usize,
}

impl Work<'_, '_, '_> {
    /// Fills every stand of the spots.
    fn fill_stands(&mut self, trees: &mut Vec<Tree>) {
        let mut stands: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for (i, spot) in self.spots.iter().enumerate() {
            stands.entry(spot.stand).or_default().push(i);
        }
        for (stand, list) in stands {
            self.fill_stand(stand, list, trees);
        }
    }

    /// The second pass, over the places of a smaller least distance: those of the first pass that took no tree and
    /// the `extra` candidates, filled around the trees that stand, `least` apart.
    fn close_up(&mut self, least: f64, extra: Vec<Spot>, trees: &mut Vec<Tree>) {
        let mut spots = std::mem::take(&mut self.spots);
        spots.retain(|s| s.least_m.is_some() && s.usable && !s.planted);
        spots.extend(extra.into_iter().filter(|s| s.least_m.is_some()));
        for spot in &mut spots {
            spot.alive = true;
            spot.covered = false;
            spot.too_large = f64::INFINITY;
        }
        self.spot_grid = SpotGrid::new(self.tile, least, &spots);
        for t in &self.grid.trees {
            self.spot_grid
                .near(&mut spots, t.at, least, |s| s.alive = false);
            self.spot_grid
                .near(&mut spots, t.at, t.r, |s| s.covered = true);
        }
        self.spots = spots;
        self.spacing = least;
        self.draws = "fine_model";
        self.fill_stands(trees);
    }

    /// A number in `0..1` of the place `n`, from a hash of its own for `part`.
    fn unit(&self, part: &str, n: usize) -> f64 {
        hash_unit(hash_of(
            self.s.ctx.seed,
            &["crowns", self.s.key, part],
            self.tile,
            u32::try_from(n).unwrap_or(u32::MAX),
        ))
    }

    /// Places the trees of one stand until it is full in this tile.
    fn fill_stand(&mut self, stand: u64, mut list: Vec<usize>, trees: &mut Vec<Tree>) {
        let ctx = self.s.ctx;
        // the key holds a hash: compute it once per place, not once per comparison
        list.sort_by_cached_key(|&i| {
            let n = self.spots.get(i).map_or(0, |s| s.n);
            (self.order_of(n), n)
        });
        let mut rng = rng_for(
            ctx.seed,
            &["crowns", self.s.key, self.draws, &stand.to_string()],
            self.tile,
        );
        // the draws of a stand are spread evenly (an additive recurrence from a random start), not independent: a
        // stand of a few dozen trees then has the shares of its species that its weights give, within a tree or two
        let mut draw = poisson::unit(&mut rng);
        let mine: Vec<&Spot> = list.iter().filter_map(|&i| self.spots.get(i)).collect();
        self.usable = mine.iter().filter(|s| s.usable).count();
        self.covered = mine.iter().filter(|s| s.usable && s.covered).count();
        let target = cover_target(mine.iter().map(|s| s.k));
        // The live places in order. A place that took no tree of this draw goes to the back (a smaller crown may
        // fit it later and the next walk looks at others first); a dead one leaves the list.
        let mut list: VecDeque<usize> = list
            .into_iter()
            .filter(|&i| self.spots.get(i).is_some_and(|s| s.alive))
            .collect();
        let mut misses = 0;
        loop {
            draw = (draw + GOLDEN_STEP).fract();
            let u = draw;
            let mut found = None;
            let mut failed: Vec<usize> = Vec::new();
            while let Some(i) = list.pop_front() {
                match self.try_spot(i, u) {
                    Try::Dead => {}
                    Try::Fits(model, scale, placed) => {
                        found = Some((i, model, scale, placed));
                        break;
                    }
                    Try::Fails => failed.push(i),
                }
            }
            list.extend(failed);
            if let Some((i, model, scale, placed)) = found {
                misses = 0;
                trees.extend(self.put(i, model, scale, placed));
                continue;
            }
            // This draw found no place and is skipped; a rare large tree must not end a stand of small ones.
            misses += 1;
            if misses >= MISSES || list.is_empty() || self.cover() >= target {
                break;
            }
        }
    }

    /// The share of the usable places of the stand that lie under a crown.
    fn cover(&self) -> f64 {
        if self.usable == 0 {
            return 1.0;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a tile holds far fewer places than 2^52"
        )]
        let share = self.covered as f64 / self.usable as f64;
        share
    }

    /// Kills the place `i` for good: it no longer counts for the cover of the stand.
    fn retire(&mut self, i: usize) {
        if let Some(spot) = self.spots.get_mut(i)
            && spot.usable
        {
            spot.alive = false;
            spot.usable = false;
            self.usable = self.usable.saturating_sub(1);
            if spot.covered {
                self.covered = self.covered.saturating_sub(1);
            }
        }
    }

    /// Whether the drawn tree `u` takes the place `i`. The `share` of a place is asked the first time it is tried and
    /// remembered; a share of 0 or NaN, and a model of `None`, kill the place.
    fn try_spot(&mut self, i: usize, u: f64) -> Try {
        let (ctx, preset) = (self.s.ctx, self.s.preset);
        let Some(spot) = self.spots.get_mut(i) else {
            return Try::Dead;
        };
        if !spot.alive {
            return Try::Dead;
        }
        let (at, k, n, shrink) = (spot.at, spot.k, spot.n, spot.shrink);
        if spot.keep.is_none() {
            let share = (ctx.share)(self.s.key, at);
            if share.is_nan() || share <= 0.0 {
                self.retire(i);
                return Try::Dead;
            }
            spot.keep = Some(share * spot.slope_share);
        }
        let Some(model) = (ctx.choose)(preset, at, u) else {
            self.retire(i);
            return Try::Dead;
        };
        let cached = self.spots.get(i).and_then(|s| s.scale);
        let scale = cached.unwrap_or_else(|| scale_of(preset, self.unit("scale", n)));
        if cached.is_none()
            && let Some(spot) = self.spots.get_mut(i)
        {
            spot.scale = Some(scale);
        }
        let placed = Placed {
            at,
            r: crown_radius(self.s.crown, &model, scale * shrink, preset.spacing_m),
            k,
        };
        if self.spots.get(i).is_some_and(|s| placed.r >= s.too_large) {
            return Try::Fails;
        }
        if self.grid.fits(&placed, self.spacing) {
            return Try::Fits(model, scale, placed);
        }
        if let Some(spot) = self.spots.get_mut(i) {
            spot.too_large = placed.r;
        }
        Try::Fails
    }

    fn order_of(&self, n: usize) -> u64 {
        hash_of(
            self.s.ctx.seed,
            &["crowns", self.s.key, "order"],
            self.tile,
            u32::try_from(n).unwrap_or(u32::MAX),
        )
    }

    /// Plants the tree on the place `i`: the place and those within the spacing are dead, the tree is kept or
    /// thinned out.
    fn put(&mut self, i: usize, model: String, scale: f64, placed: Placed) -> Option<Tree> {
        let spacing = self.spacing;
        let stand = self.spots.get(i)?.stand;
        self.grid.insert(placed);
        self.spot_grid
            .near(&mut self.spots, placed.at, spacing, |s| s.alive = false);
        let mut newly = 0;
        self.spot_grid
            .near(&mut self.spots, placed.at, placed.r, |s| {
                if !s.covered {
                    s.covered = true;
                    newly += usize::from(s.stand == stand && s.usable);
                }
            });
        self.covered += newly;
        let spot = self.spots.get_mut(i)?;
        spot.alive = false;
        spot.planted = true;
        let (n, owner, keep) = (spot.n, spot.owner, spot.keep.unwrap_or(0.0));
        let kept = accepts(self.unit("thin", n), keep).then(|| {
            let area_id = self.s.adds.get(owner).map_or("", |p| p.area.id.as_str());
            let yaw = self.unit("yaw", n) * std::f64::consts::TAU;
            (
                owner,
                make_object(area_id, self.tile, n, model, placed.at, yaw, scale),
            )
        });
        Some(Tree { placed, kept })
    }
}

/// The stream's trees of one tile, given the finished trees around it.
fn place_tile(s: &Stream<'_, '_, '_>, tile: Tile, around: &[&Placed]) -> Vec<Tree> {
    let areas: Vec<(usize, &Prepared<'_>)> = s
        .adds
        .iter()
        .enumerate()
        .filter(|(_, p)| p.stream == s.key && super::reaches(p, tile))
        .collect();
    if areas.is_empty() {
        return Vec::new();
    }
    let area_grid = AreaGrid::new(tile, areas);
    let clears: Vec<&(&FillArea, Bounds)> = s
        .clears
        .iter()
        .filter(|(_, b)| touches_tile(*b, tile))
        .collect();
    let spacing = s.preset.spacing_m;
    let mut rng = rng_for(s.ctx.seed, &[s.key], tile);
    let pool_spacing = (spacing * POOL_FACTOR).max(poisson::MIN_SPACING_M);
    let pool = poisson::sample_square(&mut rng, TILE_M, pool_spacing);
    let first_pool = pool.len();
    let spots = spots_of(s, tile, &area_grid, &clears, pool, 0, false);
    let mut work = Work {
        s,
        tile,
        spot_grid: SpotGrid::new(tile, spacing, &spots),
        spots,
        grid: TreeGrid::around(tile),
        spacing,
        draws: "model",
        usable: 0,
        covered: 0,
    };
    for t in around {
        work.grid.insert(**t);
        work.spot_grid
            .near(&mut work.spots, t.at, spacing, |s| s.alive = false);
        work.spot_grid
            .near(&mut work.spots, t.at, t.r, |s| s.covered = true);
    }
    let mut trees: Vec<Tree> = Vec::new();
    work.fill_stands(&mut trees);
    if let Some(least) = work
        .spots
        .iter()
        .filter(|spot| spot.usable)
        .filter_map(|spot| spot.least_m)
        .min_by(f64::total_cmp)
    {
        let pool_spacing = (least * POOL_FACTOR).max(poisson::MIN_SPACING_M);
        let mut rng = rng_for(s.ctx.seed, &[s.key, "fine"], tile);
        let extra = poisson::sample_square(&mut rng, TILE_M, pool_spacing);
        let extra = spots_of(s, tile, &area_grid, &clears, extra, first_pool, true);
        work.close_up(least, extra, &mut trees);
    }
    trees
}

/// The tiles of `asked` and the lower-coloured neighbours they need, and theirs.
fn widened(asked: &[Tile], valid: &dyn Fn(Tile) -> bool) -> BTreeSet<Tile> {
    let mut all: BTreeSet<Tile> = asked.iter().copied().collect();
    let mut todo: Vec<Tile> = all.iter().copied().collect();
    while let Some(t) = todo.pop() {
        for dx in -1..=1 {
            for dy in -1..=1 {
                let n = (t.0 + dx, t.1 + dy);
                if (dx, dy) != (0, 0) && valid(n) && colour(n) < colour(t) && all.insert(n) {
                    todo.push(n);
                }
            }
        }
    }
    all
}

/// The trees of the areas of the crowned presets in the `asked` tiles, by tile (the order of areas, then `n`).
pub(super) fn place(
    ctx: &FillContext<'_>,
    adds: &[Prepared<'_>],
    clears: &[(&FillArea, Bounds)],
    points: &[FillPoint],
    asked: &[Tile],
) -> Kept {
    let Some(crown) = ctx.crowns.as_ref() else {
        return Kept::new();
    };
    let mut streams: BTreeMap<&str, &FillPreset> = BTreeMap::new();
    for prep in adds.iter().filter(|p| p.preset.crowns) {
        streams.entry(prep.stream).or_insert(prep.preset);
    }
    if streams.is_empty() {
        return Kept::new();
    }
    let n_tiles = super::tile_index(ctx.map_size_m - 1.0e-9).saturating_add(1);
    let valid = |t: Tile| t.0 >= 0 && t.1 >= 0 && t.0 < n_tiles && t.1 < n_tiles;
    let todo = widened(asked, &valid);
    let streams: Vec<Stream<'_, '_, '_>> = streams
        .into_iter()
        .map(|(key, preset)| Stream {
            ctx,
            crown,
            key,
            preset,
            adds,
            clears,
        })
        .collect();

    // the tiles a tree of the tile set can touch, for the points
    let ring: Vec<Tile> = todo
        .iter()
        .flat_map(|t| (-1..=1).flat_map(move |dx| (-1..=1).map(move |dy| (t.0 + dx, t.1 + dy))))
        .filter(|t| valid(*t))
        .collect::<BTreeSet<Tile>>()
        .into_iter()
        .collect();
    // the points of crowned presets that would stand, with their own model and scale
    let mut fixed: BTreeMap<(usize, Tile), Vec<Placed>> = BTreeMap::new();
    for (si, s) in streams.iter().enumerate() {
        let mine: Vec<FillPoint> = points
            .iter()
            .filter(|p| p.preset == s.key)
            .cloned()
            .collect();
        if mine.is_empty() {
            continue;
        }
        for (t, objects) in line_and_point_objects(ctx, &[], &mine, clears, &ring, &valid) {
            let list = objects.iter().map(|o| {
                let at = (o.x, o.y);
                let k = (crown.stand)(s.key, at).closeness / ctx.density.sqrt();
                // a closeness that is not usable counts as 0: the point keeps the spacing and its crown only
                let k = if k.is_finite() && k >= 0.0 { k } else { 0.0 };
                Placed {
                    at,
                    r: crown_radius(crown, &o.model, o.scale, s.preset.spacing_m),
                    k,
                }
            });
            fixed.insert((si, t), list.collect());
        }
    }

    let mut done: BTreeMap<(usize, Tile), Vec<Placed>> = BTreeMap::new();
    let mut kept = Kept::new();
    for c in 0..4 {
        let tiles: Vec<Tile> = todo.iter().copied().filter(|t| colour(*t) == c).collect();
        let results: Vec<(Tile, Vec<Vec<Tree>>)> = tiles
            .par_iter()
            .filter(|_| !ctx.stop.asked())
            .map(|t| {
                let per_stream = streams
                    .iter()
                    .enumerate()
                    .map(|(si, s)| {
                        let mut around: Vec<&Placed> = Vec::new();
                        for dx in -1..=1 {
                            for dy in -1..=1 {
                                let n = (t.0 + dx, t.1 + dy);
                                around.extend(fixed.get(&(si, n)).into_iter().flatten());
                                if (dx, dy) != (0, 0) {
                                    around.extend(done.get(&(si, n)).into_iter().flatten());
                                }
                            }
                        }
                        place_tile(s, *t, &around)
                    })
                    .collect();
                (*t, per_stream)
            })
            .collect();
        for (t, per_stream) in results {
            for (si, trees) in per_stream.into_iter().enumerate() {
                done.insert((si, t), trees.iter().map(|tr| tr.placed).collect());
                if asked.binary_search(&t).is_ok() {
                    let out = kept.entry(t).or_default();
                    out.extend(trees.into_iter().filter_map(|tr| tr.kept));
                }
            }
        }
    }
    for list in kept.values_mut() {
        list.sort_by_key(|(owner, o)| (*owner, o.id.slot));
    }
    kept
}
