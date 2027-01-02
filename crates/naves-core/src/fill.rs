// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The seeded, tile-local fills of the vegetation: every random choice comes from [`rng_for`].
//!
//! A fill is a place (an area, a line or a point) and a preset. The result depends on the seed, the fills and the
//! callbacks of the [`FillContext`] only, not on the thread count or on which tiles are asked for: the tile `t` of
//! one call holds the same objects as in a call for every tile. A tile needs the Poisson candidates of its eight
//! neighbours and nothing else, so a map is filled a few tiles at a time.
//!
//! The ids are `veg/<fill id>:<tile x>:<tile y>/<n>`; they parse back with `ObjectId::from_str` (the
//! feature may contain `/`, only the first and the last one split an id). `n` is the number of the candidate in the
//! tile's stream, so it is stable when other candidates of the tile are blocked or thinned.

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;

use crate::heightmap::Heightmap;
use crate::objects::{GeneratedObject, ObjectId};
use crate::stop::Stop;

pub mod crowns;
pub mod poisson;
pub mod rng;

pub use crowns::{CrownSpacing, StandSpacing};

pub use rng::{FillRng, hash_of, rng_for};

/// The side of a tile in map metres.
pub const TILE_M: f64 = 256.0;
/// The `preset` of the ids of everything the fills make.
const OBJECT_PRESET: &str = crate::vegetation::TREE_PRESET;
/// A later fill's object this close to an earlier fill's is dropped (metres).
const NEAR_FILL_M: f64 = 1.5;
/// The most points of one line (a guard against a tiny interval).
const MAX_LINE_POINTS: u32 = 1 << 20;
/// The shortest interval of a line (metres).
const MIN_INTERVAL_M: f64 = 0.1;

/// What grows: it decides which keep-free rule applies, and whether the object is tilted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// A tree.
    Tree,
    /// A bush.
    Bush,
}

/// How one kind of vegetation is placed.
#[derive(Debug, Clone, PartialEq)]
pub struct FillPreset {
    /// The name of the preset.
    pub id: String,
    /// What grows.
    pub form: Form,
    /// The models and their weights; [`FillContext::choose`] decides, [`weighted`] is a helper for it.
    pub models: Vec<(String, f64)>,
    /// No two objects of one fill are nearer than this (map metres, at least 0.5).
    pub spacing_m: f64,
    /// Objects per hectare (map metres) at density factor 1. The spacing limits what is reachable (about
    /// `0.62 / spacing²` per square metre); a higher value gives the most the spacing allows.
    pub density_per_ha: f64,
    /// Steeper ground gets nothing (degrees).
    pub max_slope_deg: f64,
    /// From this slope the density is halved (degrees), or falls evenly with [`FillPreset::at_max_slope`].
    pub half_density_from_deg: f64,
    /// The part of the density that is left at `max_slope_deg`: from `half_density_from_deg` on it falls evenly to
    /// that instead of being halved. `None` halves it.
    pub at_max_slope: Option<f64>,
    /// The smallest and largest scale of the model.
    pub scale: (f64, f64),
    /// The largest tilt of a bush in degrees. The fill does not apply it ([`GeneratedObject`] has no tilt); the
    /// stage that writes the world derives a bush's tilt from the object's id, which is stable.
    pub tilt_deg: f64,
    /// Trees are spaced by their crowns (see [`CrownSpacing`]); `spacing_m` is then the least distance between two
    /// trees and `density_per_ha` is unused.
    pub crowns: bool,
}

impl FillPreset {
    /// The part of the density that ground of `slope` degrees has; 0 on ground that is too steep.
    fn slope_share(&self, slope: f64) -> f64 {
        if !within(slope, self.max_slope_deg) {
            return 0.0;
        }
        if slope < self.half_density_from_deg {
            return 1.0;
        }
        let Some(least) = self.at_max_slope else {
            return 0.5;
        };
        let part = (slope - self.half_density_from_deg)
            / (self.max_slope_deg - self.half_density_from_deg);
        // (no range between the two slopes: the least)
        1.0 - (1.0 - least)
            * if part.is_nan() {
                1.0
            } else {
                part.clamp(0.0, 1.0)
            }
    }
}

/// Whether an area adds objects or removes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    /// Fill the area with its preset.
    Add,
    /// A cut-out where nothing grows: it clears every preset, areas, lines and points alike, and its `preset` is
    /// ignored.
    Clear,
}

/// A polygon to fill, or to clear (`FillMode::Clear` clears every preset; see there).
#[derive(Debug, Clone, PartialEq)]
pub struct FillArea {
    /// The name of the fill; it seeds the stream and is part of the object ids.
    pub id: String,
    /// The outline and its holes in map metres; a point is inside when it is inside an odd number of rings.
    pub rings: Vec<Vec<(f64, f64)>>,
    /// The key of the preset in [`FillContext::presets`].
    pub preset: String,
    /// Multiplies the preset's density; the factors of the `Add` areas of one preset that overlap multiply, and
    /// the first of them in the list fills the overlap.
    pub density_factor: f64,
    /// Adds or clears.
    pub mode: FillMode,
    /// The tiles the area is drawn in: `None` for every tile its rings touch. A set limits the work (and the memory
    /// of the candidates) to the tiles where the share can be above 0, for an area as large as the map; it changes
    /// nothing in those tiles, and nothing is placed in the others.
    pub tiles: Option<BTreeSet<(i32, i32)>>,
}

/// A row of objects along a line.
#[derive(Debug, Clone, PartialEq)]
pub struct FillLine {
    /// The name of the fill.
    pub id: String,
    /// The line in map metres.
    pub points: Vec<(f64, f64)>,
    /// The key of the preset in [`FillContext::presets`].
    pub preset: String,
    /// The distance between objects along the line (at least 0.1 m).
    pub interval_m: f64,
    /// The objects sit this far to one side of the line and the next one this far to the other.
    pub side_jitter_m: f64,
}

/// One object.
#[derive(Debug, Clone, PartialEq)]
pub struct FillPoint {
    /// The name of the fill.
    pub id: String,
    /// Where, in map metres.
    pub at: (f64, f64),
    /// The key of the preset in [`FillContext::presets`].
    pub preset: String,
}

/// The type of [`FillContext::choose`].
pub type ChooseFn<'a> = dyn Fn(&FillPreset, (f64, f64), f64) -> Option<String> + Sync + 'a;

/// Everything a fill reads.
pub struct FillContext<'a> {
    /// The project's `[vegetation] seed`.
    pub seed: u64,
    /// The project's `[vegetation] density`; scales every fill.
    pub density: f64,
    /// The side of the map in metres; nothing is placed outside it.
    pub map_size_m: f64,
    /// The ground, for the slope rule.
    pub heightmap: &'a Heightmap,
    /// The presets by name.
    pub presets: &'a BTreeMap<String, FillPreset>,
    /// True where nothing of this form may stand.
    pub blocked: &'a (dyn Fn((f64, f64), Form) -> bool + Sync),
    /// The probability in `0..=1` that a candidate of the preset at the place is accepted.
    pub share: &'a (dyn Fn(&str, (f64, f64)) -> f64 + Sync),
    /// The model for a place and a random number in `0..1`, or `None` for nothing.
    pub choose: &'a ChooseFn<'a>,
    /// The stands and crown radii for the presets with `crowns`; `None`: the areas of such presets place nothing.
    pub crowns: Option<CrownSpacing<'a>>,
    /// Asked, the tiles that are not placed yet stay empty: the caller throws the result away.
    pub stop: Stop,
}

/// The model of `models` that the number `r` in `0..1` picks, in proportion to the weights; `None` when there
/// is no model with a positive weight.
#[must_use]
pub fn weighted(models: &[(String, f64)], r: f64) -> Option<String> {
    let usable = |w: f64| w.is_finite() && w > 0.0;
    let total: f64 = models.iter().map(|m| m.1).filter(|w| usable(*w)).sum();
    if total <= 0.0 {
        return None;
    }
    let target = r.clamp(0.0, 1.0) * total;
    let mut acc = 0.0;
    let mut last = None;
    for (model, w) in models.iter().filter(|m| usable(m.1)) {
        acc += w;
        last = Some(model);
        if target < acc {
            break;
        }
    }
    last.cloned()
}

type Tile = (i32, i32);
type Bounds = (f64, f64, f64, f64);

#[expect(
    clippy::cast_possible_truncation,
    reason = "clamped to a million cells, far beyond any map"
)]
fn cell_index(v: f64, cell: f64) -> i32 {
    if v.is_finite() {
        (v / cell).floor().clamp(-1.0e6, 1.0e6) as i32
    } else {
        0
    }
}

fn tile_index(v: f64) -> i32 {
    cell_index(v, TILE_M)
}

fn tile_origin(t: Tile) -> (f64, f64) {
    (f64::from(t.0) * TILE_M, f64::from(t.1) * TILE_M)
}

fn bounds_of<'a>(points: impl Iterator<Item = &'a (f64, f64)>) -> Bounds {
    points.filter(|p| p.0.is_finite() && p.1.is_finite()).fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)),
    )
}

/// The tiles of a `size`-sided map that a box touches.
fn tiles_of(b: Bounds, size: f64, grow: f64) -> Vec<Tile> {
    if !(b.0 <= b.2 && b.1 <= b.3) {
        return Vec::new();
    }
    let n = tile_index(size - 1.0e-9).saturating_add(1);
    let lo = |v: f64| tile_index((v - grow).clamp(0.0, size)).clamp(0, n - 1);
    let hi = |v: f64| tile_index((v + grow).clamp(0.0, size)).clamp(0, n - 1);
    let mut out = Vec::new();
    for x in lo(b.0)..=hi(b.2) {
        for y in lo(b.1)..=hi(b.3) {
            out.push((x, y));
        }
    }
    out
}

pub(crate) fn in_rings(rings: &[Vec<(f64, f64)>], x: f64, y: f64) -> bool {
    let mut inside = false;
    for ring in rings {
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                inside = !inside;
            }
        }
    }
    inside
}

fn in_bounds(b: Bounds, p: (f64, f64)) -> bool {
    p.0 >= b.0 && p.0 <= b.2 && p.1 >= b.1 && p.1 <= b.3
}

struct Prepared<'a> {
    area: &'a FillArea,
    preset: &'a FillPreset,
    bounds: Bounds,
    /// The name of the candidate stream: the preset's key, so that the areas of one preset share their candidates
    /// (the objects of two neighbouring areas keep the spacing, and a map of thousands of small areas does not hold
    /// thousands of candidate lists). An area whose id is the preset's key (the map-wide fills) draws what it always
    /// drew.
    stream: &'a str,
    /// Indices (into the list of added areas), in ascending order, of the others of the same preset whose bounding
    /// box meets this one's.
    same: Vec<usize>,
}

/// Whether the boxes `a` and `b` meet.
fn bounds_meet(a: Bounds, b: Bounds) -> bool {
    a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3
}

/// Whether the box touches the tile.
fn touches_tile(b: Bounds, tile: Tile) -> bool {
    let (x0, y0) = tile_origin(tile);
    b.0 <= x0 + TILE_M && b.2 >= x0 && b.1 <= y0 + TILE_M && b.3 >= y0
}

/// Whether the area is drawn in the tile: its box touches it and its set of tiles, if it has one, holds it.
fn reaches(prep: &Prepared<'_>, tile: Tile) -> bool {
    touches_tile(prep.bounds, tile)
        && prep
            .area
            .tiles
            .as_ref()
            .is_none_or(|set| set.contains(&tile))
}

/// For every area the others of the same preset whose bounding box meets its own, found through the tiles the boxes
/// touch (a pair of areas of one preset is only looked at where they share a tile, not all pairs).
fn same_preset_overlaps(adds: &[Prepared<'_>], size: f64) -> Vec<Vec<usize>> {
    let mut by_tile: BTreeMap<(&str, Tile), Vec<usize>> = BTreeMap::new();
    for (i, prep) in adds.iter().enumerate() {
        for t in tiles_of(prep.bounds, size, 0.0) {
            by_tile.entry((prep.stream, t)).or_default().push(i);
        }
    }
    adds.iter()
        .enumerate()
        .map(|(i, prep)| {
            let mut found: Vec<usize> = tiles_of(prep.bounds, size, 0.0)
                .into_iter()
                .filter_map(|t| by_tile.get(&(prep.stream, t)))
                .flatten()
                .copied()
                .filter(|&j| {
                    j != i
                        && adds
                            .get(j)
                            .is_some_and(|other| bounds_meet(prep.bounds, other.bounds))
                })
                .collect();
            found.sort_unstable();
            found.dedup();
            found
        })
        .collect()
}

/// A fill's candidates of one tile that no neighbour's candidate beat, as indices into the tile's raw list.
fn border_survivors(
    seed: u64,
    stream: &str,
    spacing: f64,
    tile: Tile,
    raw: &[(f64, f64)],
    cache: &BTreeMap<Tile, Vec<(f64, f64)>>,
) -> Vec<bool> {
    let (x0, y0) = tile_origin(tile);
    let reach = (
        x0 - spacing,
        y0 - spacing,
        x0 + TILE_M + spacing,
        y0 + TILE_M + spacing,
    );
    // The neighbours' candidates that can be within the spacing of this tile.
    let mut band: Vec<((f64, f64), Tile, usize)> = Vec::new();
    for dx in -1..=1 {
        for dy in -1..=1 {
            if (dx, dy) == (0, 0) {
                continue;
            }
            let nt = (tile.0 + dx, tile.1 + dy);
            if let Some(points) = cache.get(&nt) {
                for (i, q) in points.iter().enumerate() {
                    if in_bounds(reach, *q) {
                        band.push((*q, nt, i));
                    }
                }
            }
        }
    }
    let key = |t: Tile, i: usize| {
        (
            hash_of(seed, &[stream], t, u32::try_from(i).unwrap_or(u32::MAX)),
            t,
            i,
        )
    };
    raw.iter()
        .enumerate()
        .map(|(i, p)| {
            let near_edge = p.0 - x0 < spacing
                || x0 + TILE_M - p.0 <= spacing
                || p.1 - y0 < spacing
                || y0 + TILE_M - p.1 <= spacing;
            if !near_edge {
                return true;
            }
            let mine = key(tile, i);
            !band.iter().any(|(q, nt, j)| {
                let (dx, dy) = (q.0 - p.0, q.1 - p.1);
                dx * dx + dy * dy < spacing * spacing && mine < key(*nt, *j)
            })
        })
        .collect()
}

#[derive(Default)]
struct Occupied(BTreeMap<Tile, Vec<(f64, f64)>>);

impl Occupied {
    fn cell(p: (f64, f64)) -> Tile {
        (cell_index(p.0, NEAR_FILL_M), cell_index(p.1, NEAR_FILL_M))
    }

    fn near(&self, p: (f64, f64)) -> bool {
        let c = Self::cell(p);
        (-1..=1).any(|dx| {
            (-1..=1).any(|dy| {
                self.0.get(&(c.0 + dx, c.1 + dy)).is_some_and(|v| {
                    v.iter().any(|q| {
                        let (ex, ey) = (q.0 - p.0, q.1 - p.1);
                        ex * ex + ey * ey < NEAR_FILL_M * NEAR_FILL_M
                    })
                })
            })
        })
    }

    fn add(&mut self, p: (f64, f64)) {
        self.0.entry(Self::cell(p)).or_default().push(p);
    }
}

fn make_object(
    fill: &str,
    tile: Tile,
    n: usize,
    model: String,
    at: (f64, f64),
    yaw: f64,
    scale: f64,
) -> GeneratedObject {
    GeneratedObject {
        id: ObjectId {
            preset: OBJECT_PRESET.to_string(),
            feature: format!("{fill}:{}:{}", tile.0, tile.1),
            slot: u32::try_from(n).unwrap_or(u32::MAX),
        },
        model,
        x: at.0,
        y: at.1,
        yaw,
        scale,
    }
}

/// True when `v <= limit`; a NaN is within nothing.
fn within(v: f64, limit: f64) -> bool {
    v <= limit
}

/// True when the random number `u` is below the probability `p` (a probability that is NaN accepts nothing).
fn accepts(u: f64, p: f64) -> bool {
    u < p
}

fn scale_of(preset: &FillPreset, u: f64) -> f64 {
    preset.scale.0 + u * (preset.scale.1 - preset.scale.0)
}

/// The objects of the fills, in the tiles `tiles` (all tiles the fills touch when `None`), sorted by tile, then
/// fill (areas, lines, points, in the order given), then `n`.
///
/// `Add` areas: per tile and area the candidates are Poisson-disc points at the preset's spacing; a candidate with
/// a neighbouring tile's candidate of the same fill within the spacing is dropped when its hash is the lower; the
/// rest are thinned to `density_per_ha * density_factor * density` and must lie inside the rings, outside every
/// `Clear` area, pass the slope rule (none above `max_slope_deg`, fewer from `half_density_from_deg`), the `share`
/// and not be `blocked`. A later area's object within 1.5 m of an earlier area's is dropped. Where `Add` areas of
/// one preset overlap, the first of them in the list fills the overlap at the product of the factors. Lines and
/// points are only checked with `blocked` and the `Clear` areas, and only the ones that touch an asked tile are
/// walked.
///
/// Areas of a preset with `crowns` work differently (see [`crowns`]): there is no density thinning (`density_per_ha`
/// is unused; `density * density_factor` only closes the spacing), the candidates are drawn at a part of the
/// spacing, and the trees are placed one at a time, so that a tile depends on its eight neighbours: on the finished
/// trees of the neighbours of lower colour `(x mod 2) + 2 (y mod 2)`, and through them on theirs. The result of a
/// tile is the same whichever tiles are asked for (the tiles it needs are computed and not returned). A tree
/// within 1.5 m of an earlier area's object is dropped like in every other fill, but it keeps its place for the
/// spacing. Its `FillPoint`s of the same preset key keep their crowns free. With `crowns: None` in the context the
/// areas of such a preset place nothing, while its lines and points are placed as for any preset.
///
/// A NaN or infinite position, density or slope places nothing.
#[must_use]
pub fn fill(
    ctx: &FillContext<'_>,
    areas: &[FillArea],
    lines: &[FillLine],
    points: &[FillPoint],
    tiles: Option<&[(i32, i32)]>,
) -> Vec<GeneratedObject> {
    let size = ctx.map_size_m;
    if !(size > 0.0 && size.is_finite()) {
        return Vec::new();
    }
    let n_tiles = tile_index(size - 1.0e-9).saturating_add(1);
    let valid = |t: Tile| t.0 >= 0 && t.1 >= 0 && t.0 < n_tiles && t.1 < n_tiles;

    let mut adds: Vec<Prepared<'_>> = Vec::new();
    let mut clears: Vec<(&FillArea, Bounds)> = Vec::new();
    for area in areas {
        let bounds = bounds_of(area.rings.iter().flatten());
        match area.mode {
            FillMode::Clear => clears.push((area, bounds)),
            FillMode::Add => {
                if let Some(preset) = ctx.presets.get(&area.preset)
                    && preset.spacing_m >= poisson::MIN_SPACING_M
                {
                    adds.push(Prepared {
                        area,
                        preset,
                        bounds,
                        stream: area.preset.as_str(),
                        same: Vec::new(),
                    });
                }
            }
        }
    }
    let overlaps = same_preset_overlaps(&adds, size);
    for (prep, same) in adds.iter_mut().zip(overlaps) {
        prep.same = same;
    }

    let line_bounds: Vec<Bounds> = lines.iter().map(|l| bounds_of(l.points.iter())).collect();
    let mut asked: Vec<Tile> = if let Some(list) = tiles {
        list.to_vec()
    } else {
        {
            let mut all = Vec::new();
            for prep in &adds {
                match &prep.area.tiles {
                    Some(set) => all.extend(set.iter().copied()),
                    None => all.extend(tiles_of(prep.bounds, size, 0.0)),
                }
            }
            for (line, b) in lines.iter().zip(&line_bounds) {
                all.extend(tiles_of(*b, size, line.side_jitter_m.abs()));
            }
            for p in points {
                all.extend(tiles_of((p.at.0, p.at.1, p.at.0, p.at.1), size, 0.0));
            }
            all
        }
    };
    asked.retain(|t| valid(*t));
    asked.sort_unstable();
    asked.dedup();

    let caches = candidate_caches(ctx, &adds, &asked, &valid);
    let crowned = crowns::place(ctx, &adds, &clears, points, &asked);

    let mut by_tile = line_and_point_objects(ctx, lines, points, &clears, &asked, &valid);

    let per_tile: Vec<Vec<GeneratedObject>> = asked
        .par_iter()
        .map(|t| tile_objects(ctx, &adds, &caches, &crowned, &clears, *t))
        .collect();
    let mut out = Vec::new();
    for (t, mut objects) in asked.iter().zip(per_tile) {
        if let Some(extra) = by_tile.remove(t) {
            objects.extend(extra);
        }
        out.extend(objects);
    }
    out
}

/// The candidates of `tile` and of the stream of `prep`, if its area touches the tile and the stream has them.
fn stream_of<'c>(
    prep: &Prepared<'_>,
    caches: &'c Streams<'_>,
    tile: Tile,
) -> Option<(&'c Candidates, &'c TileCandidates)> {
    if !reaches(prep, tile) {
        return None;
    }
    let cache = caches.get(prep.stream)?;
    Some((cache.get(&tile)?, cache))
}

/// The product of the factors of the areas of one preset that hold `p`, or `None` when an earlier area of the list
/// holds it (that one fills the overlap).
fn overlap_factor(
    adds: &[Prepared<'_>],
    prep: &Prepared<'_>,
    ai: usize,
    p: (f64, f64),
) -> Option<f64> {
    let mut factor = prep.area.density_factor;
    for &j in &prep.same {
        let Some(other) = adds.get(j) else { continue };
        if in_bounds(other.bounds, p) && in_rings(&other.area.rings, p.0, p.1) {
            if j < ai {
                return None;
            }
            factor *= other.area.density_factor;
        }
    }
    Some(factor)
}

/// The kept trees of the crowned area `ai` in the tile, but those within 1.5 m of an earlier fill's object; the others
/// fill `occupied` for the areas after it.
fn emit_crowned(
    crowned: &crowns::Kept,
    tile: Tile,
    ai: usize,
    occupied: &mut Occupied,
    out: &mut Vec<GeneratedObject>,
) {
    let mut taken = Vec::new();
    for object in crowns::of_area(crowned, tile, ai) {
        let at = (object.x, object.y);
        if !occupied.near(at) {
            taken.push(at);
            out.push(object.clone());
        }
    }
    for at in taken {
        occupied.add(at);
    }
}

fn tile_objects(
    ctx: &FillContext<'_>,
    adds: &[Prepared<'_>],
    caches: &Streams<'_>,
    crowned: &crowns::Kept,
    clears: &[(&FillArea, Bounds)],
    tile: Tile,
) -> Vec<GeneratedObject> {
    let mut out = Vec::new();
    if ctx.stop.asked() {
        return out;
    }
    let mut occupied = Occupied::default();
    let hectares = TILE_M * TILE_M / 10_000.0;
    for (ai, prep) in adds.iter().enumerate() {
        let (area, preset) = (prep.area, prep.preset);
        if preset.crowns {
            // placed beforehand by `crowns::place`; one within 1.5 m of an earlier fill's object is dropped, the rest
            // fill `occupied` for the areas after them
            emit_crowned(crowned, tile, ai, &mut occupied, &mut out);
            continue;
        }
        let Some((raw, cache)) = stream_of(prep, caches, tile) else {
            continue;
        };
        let alive = border_survivors(ctx.seed, prep.stream, preset.spacing_m, tile, raw, cache);
        let count = alive.iter().filter(|a| **a).count();
        if count == 0 {
            continue;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a tile holds far fewer candidates than 2^52"
        )]
        let available_per_ha = count as f64 / hectares;
        let mut draws = rng_for(ctx.seed, &[area.id.as_str(), "attributes"], tile);
        let mut kept: Vec<(f64, f64)> = Vec::new();
        for (n, (p, alive)) in raw.iter().zip(&alive).enumerate() {
            let u_thin = poisson::unit(&mut draws);
            let u_share = poisson::unit(&mut draws);
            let u_model = poisson::unit(&mut draws);
            let u_yaw = poisson::unit(&mut draws);
            let u_scale = poisson::unit(&mut draws);
            if !alive
                || p.0 < 0.0
                || p.1 < 0.0
                || p.0 >= ctx.map_size_m
                || p.1 >= ctx.map_size_m
                || !in_bounds(prep.bounds, *p)
                || !in_rings(&area.rings, p.0, p.1)
            {
                continue;
            }
            let Some(factor) = overlap_factor(adds, prep, ai, *p) else {
                continue;
            };
            if clears
                .iter()
                .any(|(c, b)| in_bounds(*b, *p) && in_rings(&c.rings, p.0, p.1))
            {
                continue;
            }
            let target = preset.density_per_ha * factor * ctx.density;
            if !target.is_finite() {
                continue;
            }
            let mut keep = (target / available_per_ha).min(1.0);
            if !accepts(u_thin, keep) {
                continue;
            }
            let slope = f64::from(ctx.heightmap.sample(p.0, p.1).slope_deg());
            keep *= preset.slope_share(slope);
            if !accepts(u_thin, keep) {
                continue;
            }
            if !accepts(u_share, (ctx.share)(&area.preset, *p))
                || (ctx.blocked)(*p, preset.form)
                || occupied.near(*p)
            {
                continue;
            }
            let Some(model) = (ctx.choose)(preset, *p, u_model) else {
                continue;
            };
            kept.push(*p);
            out.push(make_object(
                &area.id,
                tile,
                n,
                model,
                *p,
                u_yaw * std::f64::consts::TAU,
                scale_of(preset, u_scale),
            ));
        }
        for p in kept {
            occupied.add(p);
        }
    }
    out
}

/// The objects of the lines and points by tile, in the order of the fills.
fn line_and_point_objects(
    ctx: &FillContext<'_>,
    lines: &[FillLine],
    points: &[FillPoint],
    clears: &[(&FillArea, Bounds)],
    asked: &[Tile],
    valid: &dyn Fn(Tile) -> bool,
) -> BTreeMap<Tile, Vec<GeneratedObject>> {
    let mut by_tile: BTreeMap<Tile, Vec<GeneratedObject>> = BTreeMap::new();
    let mut put = |fill: &str, n: u32, at: (f64, f64), preset: &FillPreset, stream: Tile| {
        let tile = (tile_index(at.0), tile_index(at.1));
        if !at.0.is_finite()
            || !at.1.is_finite()
            || !valid(tile)
            || asked.binary_search(&tile).is_err()
            || at.0 < 0.0
            || at.1 < 0.0
            || at.0 >= ctx.map_size_m
            || at.1 >= ctx.map_size_m
            || clears
                .iter()
                .any(|(c, b)| in_bounds(*b, at) && in_rings(&c.rings, at.0, at.1))
            || (ctx.blocked)(at, preset.form)
        {
            return;
        }
        let mut rng = rng_for(ctx.seed, &[fill], stream);
        let (u_model, u_yaw, u_scale) = (
            poisson::unit(&mut rng),
            poisson::unit(&mut rng),
            poisson::unit(&mut rng),
        );
        if let Some(model) = (ctx.choose)(preset, at, u_model) {
            by_tile.entry(tile).or_default().push(make_object(
                fill,
                tile,
                n as usize,
                model,
                at,
                u_yaw * std::f64::consts::TAU,
                scale_of(preset, u_scale),
            ));
        }
    };
    for line in lines {
        let Some(preset) = ctx.presets.get(&line.preset) else {
            continue;
        };
        if !(line.interval_m >= MIN_INTERVAL_M && line.interval_m.is_finite()) {
            continue;
        }
        // A line that touches none of the asked tiles is not walked at all.
        let grow = line.side_jitter_m.abs();
        let touched = tiles_of(bounds_of(line.points.iter()), ctx.map_size_m, grow);
        if !touched.iter().any(|t| asked.binary_search(t).is_ok()) {
            continue;
        }
        let mut n: u32 = 0;
        let mut next = 0.0;
        let mut walked = 0.0;
        for seg in line.points.windows(2) {
            let [a, b] = seg else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy);
            if !(len > 0.0 && len.is_finite()) {
                continue;
            }
            while next <= walked + len && n < MAX_LINE_POINTS {
                let t = (next - walked) / len;
                let side = if n.is_multiple_of(2) { 1.0 } else { -1.0 };
                let at = (
                    a.0 + dx * t - dy / len * side * line.side_jitter_m,
                    a.1 + dy * t + dx / len * side * line.side_jitter_m,
                );
                let slot = i32::try_from(n).unwrap_or(i32::MAX);
                put(&line.id, n, at, preset, (slot, 0));
                n += 1;
                next = f64::from(n) * line.interval_m;
            }
            walked += len;
        }
    }
    for p in points {
        let Some(preset) = ctx.presets.get(&p.preset) else {
            continue;
        };
        put(&p.id, 0, p.at, preset, (0, 0));
    }
    by_tile
}

/// The raw candidates of one tile.
type Candidates = Vec<(f64, f64)>;
/// The raw candidates of the tiles of one stream.
type TileCandidates = BTreeMap<Tile, Candidates>;

/// A stream, a tile and the raw candidates drawn for them.
type Drawn<'a> = (&'a str, Tile, Vec<(f64, f64)>);

/// The raw candidates of the asked tiles and their neighbours, per stream and tile.
type Streams<'a> = BTreeMap<&'a str, BTreeMap<Tile, Vec<(f64, f64)>>>;

/// Per stream (the areas of one preset share one): the raw candidates of the asked tiles that an area of the stream
/// touches and of their neighbours.
fn candidate_caches<'a>(
    ctx: &FillContext<'_>,
    adds: &[Prepared<'a>],
    asked: &[Tile],
    valid: &dyn Fn(Tile) -> bool,
) -> Streams<'a> {
    let mut need: BTreeMap<&str, BTreeSet<Tile>> = BTreeMap::new();
    let mut spacing: BTreeMap<&str, f64> = BTreeMap::new();
    for prep in adds.iter().filter(|p| !p.preset.crowns) {
        spacing.entry(prep.stream).or_insert(prep.preset.spacing_m);
        let tiles = need.entry(prep.stream).or_default();
        for t in asked.iter().filter(|t| reaches(prep, **t)) {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    tiles.insert((t.0 + dx, t.1 + dy));
                }
            }
        }
    }
    let work: Vec<(&str, Tile)> = need
        .iter()
        .flat_map(|(stream, tiles)| {
            tiles
                .iter()
                .filter(|t| valid(**t))
                .map(|t| (*stream, *t))
                .collect::<Vec<_>>()
        })
        .collect();
    let drawn: Vec<Drawn<'_>> = work
        .par_iter()
        .filter(|_| !ctx.stop.asked())
        .map(|(stream, t)| {
            let mut rng = rng_for(ctx.seed, &[*stream], *t);
            let (x0, y0) = tile_origin(*t);
            let step = spacing.get(stream).copied().unwrap_or(1.0);
            let pts = poisson::sample_square(&mut rng, TILE_M, step)
                .into_iter()
                .map(|p| (x0 + p.0, y0 + p.1))
                .collect();
            (*stream, *t, pts)
        })
        .collect();
    let mut out: Streams<'a> = BTreeMap::new();
    for (stream, t, pts) in drawn {
        out.entry(stream).or_default().insert(t, pts);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset() -> FillPreset {
        FillPreset {
            id: "park".into(),
            form: Form::Tree,
            models: Vec::new(),
            spacing_m: 6.0,
            density_per_ha: 100.0,
            max_slope_deg: 45.0,
            half_density_from_deg: 35.0,
            at_max_slope: None,
            scale: (0.9, 1.1),
            tilt_deg: 0.0,
            crowns: false,
        }
    }

    fn square(id: String, x: f64, y: f64, side: f64, preset: &str) -> FillArea {
        FillArea {
            id,
            rings: vec![vec![
                (x, y),
                (x + side, y),
                (x + side, y + side),
                (x, y + side),
            ]],
            preset: preset.into(),
            density_factor: 1.0,
            mode: FillMode::Add,
            tiles: None,
        }
    }

    fn prepared<'a>(areas: &'a [FillArea], preset: &'a FillPreset) -> Vec<Prepared<'a>> {
        areas
            .iter()
            .map(|area| Prepared {
                area,
                preset,
                bounds: bounds_of(area.rings.iter().flatten()),
                stream: area.preset.as_str(),
                same: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn thousands_of_small_areas_are_not_paired_with_each_other() {
        // 6000 gardens of 8 m on a grid 20 m apart, and one that overlaps the first and the second
        let p = preset();
        let mut areas: Vec<FillArea> = (0..6000)
            .map(|i| {
                let (col, row) = (f64::from(i % 100), f64::from(i / 100));
                square(format!("garden/{i}"), col * 20.0, row * 20.0, 8.0, "park")
            })
            .collect();
        areas.push(square("overlap".into(), 5.0, 0.0, 19.0, "park"));
        areas.push(square("other preset".into(), 0.0, 0.0, 8.0, "scrub"));
        let adds = prepared(&areas, &p);
        let found = same_preset_overlaps(&adds, 2048.0);
        let pairs: usize = found.iter().map(Vec::len).sum();
        // garden 0 and garden 1 each meet the overlapping one, and it meets both: 4 pairs
        assert_eq!(pairs, 4, "{pairs} pairs looked at");
        assert_eq!(found.first(), Some(&vec![6000]));
        assert_eq!(found.get(6000), Some(&vec![0, 1]));
        assert_eq!(found.get(6001), Some(&Vec::new()), "another preset");
    }
}
