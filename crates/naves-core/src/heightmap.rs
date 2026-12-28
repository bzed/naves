// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The scaled heightmap sampled from a DEM.
//!
//! Vertex (`col`, `row`) sits at map position `(x, y) = (col, row) * cell_m`, x east and y north from
//! the south-west corner. The real-world offset from the area centre is
//! `((x, y) - map_size / 2) / scale.horizontal`, and the height is the DEM height times
//! `scale.height`. Rows are stored south row first.

use rayon::prelude::*;

use crate::dem::Dem;
use crate::landcover::GeoWindow;
use crate::project::Project;
use crate::projection::{LocalProjection, ProjectionError};

/// A square grid of heights.
#[derive(Debug, Clone, PartialEq)]
pub struct Heightmap {
    /// Vertices per side.
    pub size: u32,
    /// Distance between vertices in map metres.
    pub cell_m: f32,
    /// `size * size` heights, south row first.
    pub h: Vec<f32>,
}

impl Heightmap {
    /// Height at vertex (`col`, `row`); coordinates beyond the grid hold the nearest edge value.
    #[must_use]
    pub fn at(&self, col: u32, row: u32) -> f32 {
        let last = self.size.saturating_sub(1);
        let index = u64::from(row.min(last)) * u64::from(self.size) + u64::from(col.min(last));
        usize::try_from(index)
            .ok()
            .and_then(|i| self.h.get(i))
            .copied()
            .unwrap_or(0.0)
    }

    /// Lowest and highest height (both 0 for an empty map).
    #[must_use]
    pub fn min_max(&self) -> (f32, f32) {
        let min = self.h.iter().copied().min_by(f32::total_cmp);
        let max = self.h.iter().copied().max_by(f32::total_cmp);
        (min.unwrap_or(0.0), max.unwrap_or(0.0))
    }
}

/// Errors building the heightmap.
#[derive(Debug, thiserror::Error)]
pub enum HeightmapError {
    /// The DEM does not cover a heightmap vertex (or has no data there).
    #[error("no DEM data at {lat:.5},{lon:.5}")]
    MissingDem {
        /// Latitude of the first uncovered vertex in degrees.
        lat: f64,
        /// Longitude of the first uncovered vertex in degrees.
        lon: f64,
    },
    /// The coordinate conversion failed.
    #[error(transparent)]
    Projection(#[from] ProjectionError),
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "heights and distances are far inside the f32 range"
    )]
    let v = v as f32;
    v
}

/// Converts between positions on the map (metres east and north of the south-west corner) and latitude and
/// longitude, with the formula the heightmap is built with. It holds a projection, which is cheap to make and
/// not shared between threads: make one per thread or per row.
#[derive(Debug, Clone)]
pub struct MapGeo {
    proj: LocalProjection,
    center_e: f64,
    center_n: f64,
    half: f64,
    horizontal: f64,
}

impl MapGeo {
    /// The conversion for `project`.
    ///
    /// # Errors
    ///
    /// [`ProjectionError`] if the project's centre cannot be projected.
    pub fn new(project: &Project) -> Result<MapGeo, ProjectionError> {
        let area = &project.area;
        let proj = LocalProjection::for_center(area.center_lat, area.center_lon)?;
        let (center_e, center_n) = proj.to_utm(area.center_lat, area.center_lon)?;
        Ok(MapGeo {
            proj,
            center_e,
            center_n,
            half: project.map_size_m() / 2.0,
            horizontal: project.scale.horizontal,
        })
    }

    /// The side of the map in metres on the map's own scale (positions run from 0 to this).
    #[must_use]
    pub fn map_size_m(&self) -> f64 {
        self.half * 2.0
    }

    /// Latitude and longitude of the map position (`x`, `y`) in metres.
    ///
    /// # Errors
    ///
    /// [`ProjectionError`] if the position cannot be projected.
    pub fn to_geo(&self, x: f64, y: f64) -> Result<(f64, f64), ProjectionError> {
        let east = self.center_e + (x - self.half) / self.horizontal;
        let north = self.center_n + (y - self.half) / self.horizontal;
        self.proj.to_geo(east, north)
    }

    /// The latitude and longitude window of the whole map plus `margin_m` metres on every side.
    ///
    /// # Errors
    ///
    /// [`ProjectionError`] if a corner cannot be projected.
    pub fn window(&self, margin_m: f64) -> Result<GeoWindow, ProjectionError> {
        let (low, high) = (-margin_m, self.half * 2.0 + margin_m);
        let mut window = GeoWindow {
            south: f64::INFINITY,
            west: f64::INFINITY,
            north: f64::NEG_INFINITY,
            east: f64::NEG_INFINITY,
        };
        for (x, y) in [(low, low), (high, low), (low, high), (high, high)] {
            let (lat, lon) = self.to_geo(x, y)?;
            window.south = window.south.min(lat);
            window.north = window.north.max(lat);
            window.west = window.west.min(lon);
            window.east = window.east.max(lon);
        }
        Ok(window)
    }

    /// The map position in metres of a latitude and longitude.
    ///
    /// # Errors
    ///
    /// [`ProjectionError`] if the position cannot be projected.
    pub fn to_map(&self, lat: f64, lon: f64) -> Result<(f64, f64), ProjectionError> {
        let (east, north) = self.proj.to_utm(lat, lon)?;
        Ok((
            (east - self.center_e) * self.horizontal + self.half,
            (north - self.center_n) * self.horizontal + self.half,
        ))
    }
}

/// Samples `dem` at every vertex of the project's heightmap grid.
///
/// # Errors
///
/// [`HeightmapError::MissingDem`] for the first vertex (south row first, west to east) that the DEM
/// does not cover; nothing is filled in with zeros.
pub fn build_heightmap(project: &Project, dem: &Dem) -> Result<Heightmap, HeightmapError> {
    let size = project.grid.terrain_size;
    let cell = project.terrain_cell_m();
    let height_scale = project.scale.height;

    let rows: Vec<Result<Vec<f32>, HeightmapError>> = (0..size)
        .into_par_iter()
        .map(|row| {
            // One projection per row: proj4rs objects are cheap to build and not shared.
            let geo = MapGeo::new(project)?;
            (0..size)
                .map(|col| {
                    let (lat, lon) = geo.to_geo(f64::from(col) * cell, f64::from(row) * cell)?;
                    let h = dem
                        .height(lat, lon)
                        .ok_or(HeightmapError::MissingDem { lat, lon })?;
                    Ok(narrow(f64::from(h) * height_scale))
                })
                .collect()
        })
        .collect();

    let mut h = Vec::new();
    for row in rows {
        h.extend(row?);
    }
    Ok(Heightmap {
        size,
        cell_m: narrow(cell),
        h,
    })
}

/// Height and slope of the terrain at one map position, from [`Heightmap::sample`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// Height in metres.
    pub height: f32,
    /// Rise per metre towards the east.
    pub dz_dx: f32,
    /// Rise per metre towards the north.
    pub dz_dy: f32,
}

impl Sample {
    /// Steepest slope in degrees.
    #[must_use]
    pub fn slope_deg(&self) -> f32 {
        self.dz_dx.hypot(self.dz_dy).atan().to_degrees()
    }

    /// Hillshade in 0..=1 with the sun at azimuth 315° and altitude 45°.
    #[must_use]
    pub fn hillshade(&self) -> f32 {
        let slope = self.dz_dx.hypot(self.dz_dy).atan();
        // direction the ground faces (down-slope) as a mathematical angle: 0 = east, 90 = north
        let aspect = (-self.dz_dy).atan2(-self.dz_dx);
        let zenith = 45.0_f32.to_radians();
        let azimuth = 135.0_f32.to_radians(); // 315° compass in mathematical angles
        (zenith.cos() * slope.cos() + zenith.sin() * slope.sin() * (azimuth - aspect).cos())
            .clamp(0.0, 1.0)
    }
}

impl Heightmap {
    /// The flat index into [`Heightmap::h`] of vertex (`col`, `row`), `None` if it is not on the grid.
    fn vertex_index(&self, col: u32, row: u32) -> Option<usize> {
        let index = u64::from(row) * u64::from(self.size) + u64::from(col);
        usize::try_from(index).ok().filter(|i| *i < self.h.len())
    }

    /// The terrain the game reads at the map position (`x`, `y`) in metres from the south-west corner, as
    /// weights on grid vertices: the index into [`Heightmap::h`] and the weight, summing to one.
    ///
    /// The rule is the one measured on the game (`docs/formats/terrain-cell.md`), not a bilinear patch: a cell
    /// is two planes, split along the diagonal from its north-west corner to its south-east corner. In the cell
    /// with lower-left vertex (`c0`, `r0`) and `u`, `v` the fraction of the way to the east and to the north,
    ///
    /// - `u + v <= 1` (the south-west triangle) weighs `h00: 1 − u − v`, `h10: u` and `h01: v`;
    /// - `u + v > 1` (the north-east triangle) weighs `h11: u + v − 1`, `h01: 1 − u` and `h10: 1 − v`.
    ///
    /// So there are three terms wherever the grid has a cell, one of them possibly of weight zero. A position
    /// outside the grid is clamped to the nearest edge, as [`Heightmap::sample`] does it, and the last row and
    /// column use the cell below or to the left of them with `u` or `v` = 1. A grid of one vertex gives that
    /// vertex, with weight 1, at every position.
    ///
    /// The result is empty when there is no cell to read: an empty map, a `h` that is not `size * size` long, or
    /// a NaN coordinate (which is no position at all); [`Heightmap::sample_game`] is then 0.
    #[must_use]
    pub fn game_weights(&self, x: f64, y: f64) -> Vec<(usize, f64)> {
        match self.game_triangle(x, y) {
            Some(triangle) if self.size == 1 => triangle[..1].to_vec(),
            Some(triangle) => triangle.to_vec(),
            None => Vec::new(),
        }
    }

    /// [`Heightmap::game_weights`] without an allocation; a grid of one vertex names it three times.
    pub(crate) fn game_triangle(&self, x: f64, y: f64) -> Option<[(usize, f64); 3]> {
        let Ok(size) = usize::try_from(self.size) else {
            return None;
        };
        if size == 0 || self.h.len() != size.saturating_mul(size) || x.is_nan() || y.is_nan() {
            return None;
        }
        if size == 1 {
            return Some([(0, 1.0), (0, 0.0), (0, 0.0)]);
        }
        let cell = f64::from(self.cell_m).max(f64::MIN_POSITIVE);
        let last = self.size.saturating_sub(1);
        let max = f64::from(last);
        let (gx, gy) = ((x / cell).clamp(0.0, max), (y / cell).clamp(0.0, max));
        // the cell below and to the left of the last row and column, so that every index is on the grid
        let cell_max = f64::from(last.saturating_sub(1));
        let (c0, r0) = (gx.floor().min(cell_max), gy.floor().min(cell_max));
        let (u, v) = (gx - c0, gy - r0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "c0 and r0 are whole numbers in 0..=size−1 after the clamp, size is a u32"
        )]
        let (c0, r0) = (c0 as u32, r0 as u32);
        let indices = (|| {
            Some((
                self.vertex_index(c0, r0)?,
                self.vertex_index(c0 + 1, r0)?,
                self.vertex_index(c0, r0 + 1)?,
                self.vertex_index(c0 + 1, r0 + 1)?,
            ))
        })();
        let (h00, h10, h01, h11) = indices?;
        Some(if u + v <= 1.0 {
            [(h00, 1.0 - u - v), (h10, u), (h01, v)]
        } else {
            [(h11, u + v - 1.0), (h01, 1.0 - u), (h10, 1.0 - v)]
        })
    }

    /// The height the game reads at the map position (`x`, `y`) in metres from the south-west corner: the sum of
    /// [`Heightmap::game_weights`] times the heights of the vertices. 0 where there is no cell to read.
    #[must_use]
    pub fn sample_game(&self, x: f64, y: f64) -> f64 {
        self.game_weights(x, y)
            .into_iter()
            .filter_map(|(index, weight)| self.h.get(index).map(|h| weight * f64::from(*h)))
            .sum()
    }

    fn vertex(&self, col: i64, row: i64) -> f32 {
        let last = i64::from(self.size) - 1;
        let c = u32::try_from(col.clamp(0, last)).unwrap_or(0);
        let r = u32::try_from(row.clamp(0, last)).unwrap_or(0);
        self.at(c, r)
    }

    /// Bilinear height and the exact gradient of the bilinear patch at the map position (`x`, `y`) in
    /// metres from the south-west corner. Positions outside the grid hold the nearest edge value.
    #[must_use]
    pub fn sample(&self, x: f64, y: f64) -> Sample {
        let cell = f64::from(self.cell_m).max(f64::MIN_POSITIVE);
        let max = f64::from(self.size.saturating_sub(1));
        let gx = (x / cell).clamp(0.0, max);
        let gy = (y / cell).clamp(0.0, max);
        let (c0, r0) = (gx.floor(), gy.floor());
        let (fx, fy) = (narrow(gx - c0), narrow(gy - r0));
        #[expect(
            clippy::cast_possible_truncation,
            reason = "c0 and r0 are in 0..=8191 after the clamp"
        )]
        let (c0, r0) = (c0 as i64, r0 as i64);
        let h00 = self.vertex(c0, r0);
        let h10 = self.vertex(c0 + 1, r0);
        let h01 = self.vertex(c0, r0 + 1);
        let h11 = self.vertex(c0 + 1, r0 + 1);
        let south = h00 + (h10 - h00) * fx;
        let north = h01 + (h11 - h01) * fx;
        Sample {
            height: south + (north - south) * fy,
            dz_dx: ((h10 - h00) * (1.0 - fy) + (h11 - h01) * fy) / self.cell_m,
            dz_dy: ((h01 - h00) * (1.0 - fx) + (h11 - h10) * fx) / self.cell_m,
        }
    }
}
