// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The terrain as tiles of 64 by 64 cells, each with five levels of detail, a skirt against cracks, and the
//! selection of what to draw for a camera.
//!
//! The heightmap comes from the project and is untrusted: heights that are NaN or infinite count as 0 m, a size that
//! does not match the number of heights gives a terrain without tiles, and every size is computed with checked
//! arithmetic. Tile meshes are built on request and are a pure function of the heights.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use glam::DVec3;
use naves_core::heightmap::Heightmap;

use crate::camera::{Camera, Ground, Ray};
use crate::objects::Tiling;

/// Cells along one side of a tile.
const TILE_CELLS: u32 = 64;
/// The coarsest level of detail; level `n` takes every `2^n`-th vertex.
const MAX_LOD: u8 = 4;
/// How far the skirt at a tile edge hangs down, in metres.
const SKIRT_M: f32 = 10.0;
/// Vertices are not drawn closer together than this many pixels.
const MIN_CELL_PX: f64 = 4.0;
/// The screen height the pixel size is measured against.
const SCREEN_LINES: f64 = 1080.0;
/// A normal looks this many cells either side of its vertex; a change this close to a tile still changes its mesh.
const NORMAL_REACH: u32 = 1;

/// One tile to draw: its index (column, row) and the level of detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileDraw {
    /// Tile column and row, counted from the south-west corner of the map.
    pub tile: (u32, u32),
    /// Level of detail, 0 (every cell) to 4 (every 16th).
    pub lod: u8,
}

/// The vertices and triangles of one tile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileMesh {
    /// Metres east and north of the tile's south-west corner, and the height above the datum.
    pub positions: Vec<[f32; 3]>,
    /// Unit normals.
    pub normals: Vec<[f32; 3]>,
    /// Texture coordinates over the whole map, 0 to 1.
    pub uv: Vec<[f32; 2]>,
    /// Counter-clockwise triangles seen from above (skirts: seen from outside).
    pub indices: Vec<u32>,
}

impl TileMesh {
    /// Bytes the vertex data takes on the GPU (positions, normals and texture coordinates).
    #[must_use]
    pub fn vertex_bytes(&self) -> usize {
        self.positions.len() * size_of::<[f32; 3]>()
            + self.normals.len() * size_of::<[f32; 3]>()
            + self.uv.len() * size_of::<[f32; 2]>()
    }
}

/// The number the next [`Terrain`] gets as its identity (a counter, nothing else is shared).
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The tiled terrain.
#[derive(Debug)]
pub struct Terrain {
    /// Unique among the terrains of the process; [`Terrain::replace`] keeps it.
    id: u64,
    hm: Arc<Heightmap>,
    cell_m: f64,
    /// Tiles along one side; 0 when the heightmap cannot be used.
    tiles: u32,
    /// Lowest and highest height per tile, row-major, skirts included.
    bounds: Vec<(f32, f32)>,
    /// Per tile (row-major): changes whenever the tile's mesh may differ from before.
    revisions: Vec<u64>,
    /// The last revision handed out.
    clock: u64,
}

impl Terrain {
    /// Tiles `hm`.
    #[must_use]
    pub fn new(hm: Arc<Heightmap>) -> Terrain {
        let mut terrain = Terrain {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            hm,
            cell_m: 1.0,
            tiles: 0,
            bounds: Vec::new(),
            revisions: Vec::new(),
            clock: 0,
        };
        terrain.rebuild_all();
        terrain
    }

    /// The identity of this terrain: unique in the process, the same through [`Terrain::replace`]. The revisions of
    /// two terrains are not comparable; a renderer that caches meshes drops them when this changes.
    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Replaces the heights and returns the tiles whose meshes must be rebuilt, in (column, row) order. `changed` is
    /// the range of vertex columns and rows that differ; `None`, a different size or a different cell size
    /// names every tile.
    pub fn replace(
        &mut self,
        hm: Arc<Heightmap>,
        changed: Option<(Range<u32>, Range<u32>)>,
    ) -> Vec<(u32, u32)> {
        let same_grid = hm.size == self.hm.size && hm.cell_m.to_bits() == self.hm.cell_m.to_bits();
        self.hm = hm;
        let Some((cols, rows)) = changed.filter(|_| same_grid && self.tiles > 0) else {
            self.rebuild_all();
            return self.all_tiles();
        };
        let (Some(tx), Some(ty)) = (self.tile_span(&cols), self.tile_span(&rows)) else {
            return Vec::new();
        };
        let mut touched = Vec::new();
        for x in tx.clone() {
            for y in ty.clone() {
                self.update_bounds((x, y));
                self.touch((x, y));
                touched.push((x, y));
            }
        }
        touched
    }

    /// The tiles to draw for `camera` (`aspect` is width over height) and the level of detail of each: tiles outside the
    /// view are dropped, and a tile is as coarse as it can be while its vertices stay at least 4 px apart on a
    /// 1080-line screen. The order is by tile column, then row.
    #[must_use]
    pub fn select(&self, camera: &Camera, aspect: f64) -> Vec<TileDraw> {
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        if !camera.eye.is_finite() || !camera.yaw.is_finite() || !camera.pitch.is_finite() {
            return Vec::new();
        }
        let half_v = (camera.fov_y / 2.0).tan();
        if !half_v.is_finite() || half_v <= 0.0 {
            return Vec::new();
        }
        let half_h = half_v * aspect;
        let (right, up, dir) = (camera.right(), camera.up(), camera.direction());
        let px_per_m_at_1m = SCREEN_LINES / 2.0 / half_v;
        let mut out = Vec::new();
        for tx in 0..self.tiles {
            for ty in 0..self.tiles {
                let (lo, hi) = self.tile_box((tx, ty));
                if outside(lo, hi, camera.eye, [right, up, dir], (half_h, half_v)) {
                    continue;
                }
                let nearest = camera.eye.clamp(lo, hi);
                let dist = (nearest - camera.eye).length().max(1.0);
                let mut lod = 0;
                while lod < MAX_LOD
                    && f64::from(1_u32 << lod) * self.cell_m * px_per_m_at_1m / dist < MIN_CELL_PX
                {
                    lod += 1;
                }
                out.push(TileDraw {
                    tile: (tx, ty),
                    lod,
                });
            }
        }
        out
    }

    /// How much coarser than the heightmap the ground has to be drawn at 1 m from `camera`, and the side of a cell in
    /// metres: at `d` metres [`Terrain::select`] takes every `n`-th vertex, `n` being the first power of two that is not
    /// less than `d` times the first number (and at most 16), or less where the tile reaches nearer to the camera.
    pub(crate) fn coarsening(&self, camera: &Camera) -> (f64, f64) {
        let px_per_m_at_1m = SCREEN_LINES / 2.0 / (camera.fov_y / 2.0).tan();
        (MIN_CELL_PX / (px_per_m_at_1m * self.cell_m), self.cell_m)
    }

    /// The mesh of `tile` at `lod` (above 4 counts as 4); empty for a tile that does not exist. Positions are
    /// relative to the tile's south-west corner in x and y; the height is absolute.
    #[must_use]
    pub fn mesh(&self, tile: (u32, u32), lod: u8) -> TileMesh {
        let mut mesh = TileMesh::default();
        if tile.0 >= self.tiles || tile.1 >= self.tiles {
            return mesh;
        }
        let step = 1_u32 << lod.min(MAX_LOD);
        let (c0, r0) = (tile.0 * TILE_CELLS, tile.1 * TILE_CELLS);
        let last = self.hm.size - 1;
        let xs = axis(last - c0, step);
        let ys = axis(last - r0, step);
        let cell = self.cell_m;
        let span = f64::from(last);
        for &y in &ys {
            for &x in &xs {
                let (col, row) = (c0 + x, r0 + y);
                mesh.positions.push([
                    narrow(f64::from(x) * cell),
                    narrow(f64::from(y) * cell),
                    self.vertex(col, row),
                ]);
                mesh.normals.push(self.normal(col, row));
                mesh.uv
                    .push([narrow(f64::from(col) / span), narrow(f64::from(row) / span)]);
            }
        }
        let (nx, ny) = (xs.len(), ys.len());
        let at = |ix: usize, iy: usize| index(iy * nx + ix);
        for iy in 0..ny - 1 {
            for ix in 0..nx - 1 {
                let (a, b, c, d) = (
                    at(ix, iy),
                    at(ix + 1, iy),
                    at(ix + 1, iy + 1),
                    at(ix, iy + 1),
                );
                // split from north-west to south-east, as the game reads a cell (`Heightmap::sample_game`)
                mesh.indices.extend([a, b, d, b, c, d]);
            }
        }
        // The rim, counter-clockwise seen from above: south, east, north (west to east reversed), west.
        let mut rim: Vec<u32> = (0..nx).map(|ix| at(ix, 0)).collect();
        rim.extend((1..ny).map(|iy| at(nx - 1, iy)));
        rim.extend((0..nx - 1).rev().map(|ix| at(ix, ny - 1)));
        rim.extend((1..ny - 1).rev().map(|iy| at(0, iy)));
        add_skirt(&mut mesh, &rim);
        mesh
    }

    fn rebuild_all(&mut self) {
        self.cell_m = f64::from(self.hm.cell_m);
        if !self.cell_m.is_finite() || self.cell_m <= 0.0 {
            self.cell_m = 1.0;
        }
        self.tiles = 0;
        self.bounds.clear();
        self.revisions.clear();
        let size = u64::from(self.hm.size);
        let usable = size >= 2
            && size
                .checked_mul(size)
                .is_some_and(|n| u64::try_from(self.hm.h.len()).is_ok_and(|len| len >= n));
        if !usable {
            return;
        }
        self.tiles = (self.hm.size - 1).div_ceil(TILE_CELLS);
        for ty in 0..self.tiles {
            for tx in 0..self.tiles {
                let b = self.compute_bounds((tx, ty));
                self.bounds.push(b);
                self.clock += 1;
                self.revisions.push(self.clock);
            }
        }
    }

    fn touch(&mut self, tile: (u32, u32)) {
        self.clock += 1;
        let i = self.bounds_index(tile);
        if let Some(slot) = self.revisions.get_mut(i) {
            *slot = self.clock;
        }
    }

    /// A number that changes whenever the mesh of `tile` may have changed (0 for a tile that does not exist).
    #[must_use]
    pub fn revision(&self, tile: (u32, u32)) -> u64 {
        self.revisions
            .get(self.bounds_index(tile))
            .copied()
            .unwrap_or(0)
    }

    /// The south-west corner of `tile` in map metres, at height 0.
    #[must_use]
    pub fn tile_origin(&self, tile: (u32, u32)) -> DVec3 {
        DVec3::new(
            f64::from(tile.0 * TILE_CELLS) * self.cell_m,
            f64::from(tile.1 * TILE_CELLS) * self.cell_m,
            0.0,
        )
    }

    /// The side of the map in metres; 0 when the heightmap cannot be used.
    #[must_use]
    pub fn extent_m(&self) -> f64 {
        if self.tiles == 0 {
            0.0
        } else {
            f64::from(self.hm.size - 1) * self.cell_m
        }
    }

    /// How the terrain is cut into tiles.
    pub(crate) fn tiling(&self) -> Tiling {
        Tiling {
            tile_m: f64::from(TILE_CELLS) * self.cell_m,
            count: self.tiles,
        }
    }

    fn all_tiles(&self) -> Vec<(u32, u32)> {
        (0..self.tiles)
            .flat_map(|x| (0..self.tiles).map(move |y| (x, y)))
            .collect()
    }

    /// The tile indices along one axis whose meshes change when vertices in `range` change.
    fn tile_span(&self, range: &Range<u32>) -> Option<Range<u32>> {
        let end = range.end.min(self.hm.size);
        if range.start >= end || self.tiles == 0 {
            return None;
        }
        let lo = range.start.saturating_sub(NORMAL_REACH);
        let hi = end - 1 + NORMAL_REACH;
        // Tile t holds the vertices t * 64 ..= t * 64 + 64 (its east edge belongs to the next tile too).
        let first = lo.saturating_sub(1) / TILE_CELLS;
        let last = (hi / TILE_CELLS).min(self.tiles - 1);
        (first <= last).then(|| first..last + 1)
    }

    fn update_bounds(&mut self, tile: (u32, u32)) {
        let b = self.compute_bounds(tile);
        let i = self.bounds_index(tile);
        if let Some(slot) = self.bounds.get_mut(i) {
            *slot = b;
        }
    }

    fn bounds_index(&self, tile: (u32, u32)) -> usize {
        usize::try_from(u64::from(tile.1) * u64::from(self.tiles) + u64::from(tile.0))
            .unwrap_or(usize::MAX)
    }

    /// Lowest and highest finite height in the tile, the skirt included. A tile without finite heights is 0 to 0.
    fn compute_bounds(&self, tile: (u32, u32)) -> (f32, f32) {
        let last = self.hm.size - 1;
        let (c0, r0) = (tile.0 * TILE_CELLS, tile.1 * TILE_CELLS);
        let (c1, r1) = ((c0 + TILE_CELLS).min(last), (r0 + TILE_CELLS).min(last));
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for row in r0..=r1 {
            for col in c0..=c1 {
                let v = self.hm.at(col, row);
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        if lo > hi {
            (0.0 - SKIRT_M, 0.0)
        } else {
            (lo - SKIRT_M, hi)
        }
    }

    /// The tile's bounding box in map metres.
    fn tile_box(&self, tile: (u32, u32)) -> (DVec3, DVec3) {
        let last = self.hm.size - 1;
        let edge = |t: u32| {
            (
                f64::from(t * TILE_CELLS) * self.cell_m,
                f64::from((t * TILE_CELLS + TILE_CELLS).min(last)) * self.cell_m,
            )
        };
        let (x0, x1) = edge(tile.0);
        let (y0, y1) = edge(tile.1);
        let (z0, z1) = self
            .bounds
            .get(self.bounds_index(tile))
            .copied()
            .unwrap_or((0.0, 0.0));
        (
            DVec3::new(x0, y0, f64::from(z0)),
            DVec3::new(x1, y1, f64::from(z1)),
        )
    }

    /// The height of vertex (`col`, `row`); 0 when the stored value is not finite.
    fn vertex(&self, col: u32, row: u32) -> f32 {
        let v = self.hm.at(col, row);
        if v.is_finite() { v } else { 0.0 }
    }

    /// The surface normal at a vertex from the heights one cell either side, at every level of detail: a change
    /// then reaches only one cell beyond its tile (`NORMAL_REACH`), and the shading of a coarse tile stays that of
    /// the real surface.
    fn normal(&self, col: u32, row: u32) -> [f32; 3] {
        let d = narrow(self.cell_m * 2.0);
        let dx =
            (self.vertex(col.saturating_add(1), row) - self.vertex(col.saturating_sub(1), row)) / d;
        let dy =
            (self.vertex(col, row.saturating_add(1)) - self.vertex(col, row.saturating_sub(1))) / d;
        let len = (dx * dx + dy * dy + 1.0).sqrt();
        [-dx / len, -dy / len, 1.0 / len]
    }
}

/// True when the box is entirely outside one of the four side planes of the view.
pub(crate) fn outside(
    lo: DVec3,
    hi: DVec3,
    eye: DVec3,
    basis: [DVec3; 3],
    half: (f64, f64),
) -> bool {
    let [right, up, dir] = basis;
    let mut corners = [(0.0, 0.0, 0.0); 8];
    for (i, c) in corners.iter_mut().enumerate() {
        let p = DVec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        ) - eye;
        *c = (p.dot(right), p.dot(up), p.dot(dir));
    }
    let all =
        |f: &dyn Fn(f64, f64, f64) -> f64| corners.iter().all(|&(a, b, f_)| f(a, b, f_) < 0.0);
    all(&|a, _, f| f * half.0 + a)
        || all(&|a, _, f| f * half.0 - a)
        || all(&|_, b, f| f * half.1 + b)
        || all(&|_, b, f| f * half.1 - b)
}

/// The vertex offsets along one tile axis of `cells` cells at `step`: 0, step, ... and always the last one.
fn axis(cells: u32, step: u32) -> Vec<u32> {
    let cells = cells.min(TILE_CELLS);
    let mut v: Vec<u32> = (0..cells).step_by(step as usize).collect();
    v.push(cells);
    v
}

/// Adds a skirt under the closed loop of vertices `rim` (counter-clockwise from above).
fn add_skirt(mesh: &mut TileMesh, rim: &[u32]) {
    let base = index(mesh.positions.len());
    for &i in rim {
        let i = i as usize;
        let (Some(p), Some(n), Some(t)) = (
            mesh.positions.get(i).copied(),
            mesh.normals.get(i).copied(),
            mesh.uv.get(i).copied(),
        ) else {
            continue;
        };
        mesh.positions.push([p[0], p[1], p[2] - SKIRT_M]);
        mesh.normals.push(n);
        mesh.uv.push(t);
    }
    for (k, (&t0, &t1)) in rim.iter().zip(rim.iter().cycle().skip(1)).enumerate() {
        let b0 = base + index(k);
        let b1 = base + index((k + 1) % rim.len());
        mesh.indices.extend([t0, b0, b1, t0, b1, t1]);
    }
}

fn index(i: usize) -> u32 {
    // A tile has at most 65 * 65 + 4 * 65 vertices.
    u32::try_from(i).unwrap_or(u32::MAX)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the GPU takes f32; values are metres and fractions"
)]
fn narrow(v: f64) -> f32 {
    v as f32
}

impl Ground for Terrain {
    /// The height of the drawn surface (two triangles per cell, split from north-west to south-east as the game and
    /// `Heightmap::sample_game` do, and as the tile meshes and `pick` have it) at the map position; outside the map
    /// the nearest edge value, and 0 for a position that is not finite or a terrain without tiles.
    fn height(&self, x: f64, y: f64) -> f64 {
        if self.tiles == 0 || !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        self.surface_z(x, y)
    }

    /// The first point where the ray meets the surface that tile meshes at level of detail 0 draw: two triangles
    /// per cell, split from north-west to south-east (the surface `height` reports). The ray is
    /// walked cell by cell through the map, nearest first, and each cell is intersected exactly, so a grazing ray
    /// cannot step over a ridge. `None` for a ray that starts under the surface, leaves the map or travels
    /// `MAX_PICK_M` without a hit, for a terrain without tiles and for a ray that is not finite.
    fn pick(&self, ray: &Ray) -> Option<DVec3> {
        if self.tiles == 0 || !ray.origin.is_finite() || !ray.dir.is_finite() {
            return None;
        }
        let len = ray.dir.length();
        if !len.is_finite() || len <= 0.0 {
            return None;
        }
        let (o, d) = (ray.origin, ray.dir / len);
        let last = self.hm.size - 1;
        let extent = f64::from(last) * self.cell_m;
        let (t0, t1) = clip_to_map(o, d, extent)?;
        let p0 = o + d * t0;
        if !p0.is_finite() || p0.z < self.surface_z(p0.x, p0.y) {
            return None;
        }
        let cell_of = |v: f64| floor_u32((v / self.cell_m).clamp(0.0, f64::from(last - 1)));
        let (mut col, mut row) = (cell_of(p0.x), cell_of(p0.y));
        let (step_x, mut next_x) = self.axis_walk(o.x, d.x, col);
        let (step_y, mut next_y) = self.axis_walk(o.y, d.y, row);
        let (dt_x, dt_y) = (self.cell_m / d.x.abs(), self.cell_m / d.y.abs());
        // Each step enters one more cell; a straight line crosses fewer than 2 * size.
        for _ in 0..u64::from(self.hm.size) * 2 + 2 {
            if let Some(t) = self.hit_cell(col, row, o, d, t0) {
                return Some(o + d * t);
            }
            if next_x.min(next_y) > t1 {
                return None;
            }
            if next_x < next_y {
                col = col.checked_add_signed(step_x).filter(|&c| c < last)?;
                next_x += dt_x;
            } else {
                row = row.checked_add_signed(step_y).filter(|&r| r < last)?;
                next_y += dt_y;
            }
        }
        None
    }
}

/// How far a pick looks along its ray, in metres.
pub(crate) const MAX_PICK_M: f64 = 50_000.0;

/// The part of the ray inside the map square `0..=extent` in x and y and within `MAX_PICK_M`, as (enter, leave).
fn clip_to_map(o: DVec3, d: DVec3, extent: f64) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0_f64, MAX_PICK_M);
    for (o, d) in [(o.x, d.x), (o.y, d.y)] {
        if d == 0.0 {
            if o < 0.0 || o > extent {
                return None;
            }
            continue;
        }
        let (a, b) = ((0.0 - o) / d, (extent - o) / d);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t0.is_finite() && t1.is_finite() && t0 <= t1).then_some((t0, t1))
}

impl Terrain {
    /// The sign of the step along one axis and the ray parameter at which the ray leaves cell `cell` on that axis.
    fn axis_walk(&self, o: f64, d: f64, cell: u32) -> (i32, f64) {
        if d > 0.0 {
            (1, (f64::from(cell + 1) * self.cell_m - o) / d)
        } else if d < 0.0 {
            (-1, (f64::from(cell) * self.cell_m - o) / d)
        } else {
            (0, f64::INFINITY)
        }
    }

    /// The height of the drawn surface (level of detail 0) at a map position inside the map.
    fn surface_z(&self, east: f64, north: f64) -> f64 {
        let last = self.hm.size - 1;
        let col = floor_u32((east / self.cell_m).clamp(0.0, f64::from(last - 1)));
        let row = floor_u32((north / self.cell_m).clamp(0.0, f64::from(last - 1)));
        let fe = (east / self.cell_m - f64::from(col)).clamp(0.0, 1.0);
        let fn_ = (north / self.cell_m - f64::from(row)).clamp(0.0, 1.0);
        let h = |dc, dr| f64::from(self.vertex(col + dc, row + dr));
        if fe + fn_ <= 1.0 {
            h(0, 0) + fe * (h(1, 0) - h(0, 0)) + fn_ * (h(0, 1) - h(0, 0))
        } else {
            h(1, 1) + (1.0 - fe) * (h(0, 1) - h(1, 1)) + (1.0 - fn_) * (h(1, 0) - h(1, 1))
        }
    }

    /// The smallest ray parameter, at least `t_min`, at which the ray meets one of the two triangles of cell
    /// (`col`, `row`).
    fn hit_cell(&self, col: u32, row: u32, origin: DVec3, dir: DVec3, t_min: f64) -> Option<f64> {
        let cell = self.cell_m;
        let corner = |dc: u32, dr: u32| {
            DVec3::new(
                f64::from(col + dc) * cell,
                f64::from(row + dr) * cell,
                f64::from(self.vertex(col + dc, row + dr)),
            )
        };
        let (sw, se, ne, nw) = (corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1));
        let first = hit_triangle(origin, dir, [sw, se, nw]);
        let second = hit_triangle(origin, dir, [se, ne, nw]);
        [first, second]
            .into_iter()
            .flatten()
            .filter(|&t| t >= t_min - 1e-9)
            .min_by(f64::total_cmp)
            .map(|t| t.max(t_min))
    }
}

/// Moeller-Trumbore, two-sided, with a tiny tolerance so that a hit exactly on a shared edge is found in both cells.
pub(crate) fn hit_triangle(origin: DVec3, dir: DVec3, [p0, p1, p2]: [DVec3; 3]) -> Option<f64> {
    const EDGE_TOL: f64 = 1e-9;
    let (edge1, edge2) = (p1 - p0, p2 - p0);
    let pvec = dir.cross(edge2);
    let det = edge1.dot(pvec);
    if det.abs() < 1e-14 {
        return None;
    }
    let tvec = origin - p0;
    let bary1 = tvec.dot(pvec) / det;
    let qvec = tvec.cross(edge1);
    let bary2 = dir.dot(qvec) / det;
    if bary1 < -EDGE_TOL || bary2 < -EDGE_TOL || bary1 + bary2 > 1.0 + EDGE_TOL {
        return None;
    }
    let t = edge2.dot(qvec) / det;
    t.is_finite().then_some(t)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to 0..=size-1 first"
)]
fn floor_u32(v: f64) -> u32 {
    v.floor() as u32
}
