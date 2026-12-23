// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Land cover input: ESA `WorldCover` GeoTIFF files (one band of class codes, EPSG:4326, 10 m pixels).
//!
//! A tile has 36 000 × 36 000 pixels, so files are never read whole: [`LandCover::open`] decodes only
//! the pixels inside the [`GeoWindow`] of the map. Row 0 of a file is its northern row.

use std::path::PathBuf;

use crate::byte_raster::{self, RasterError, Tile};
use crate::climate::Climate;
use crate::surface::SurfaceClass;

/// A rectangle in degrees (WGS84).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GeoWindow {
    /// Southern edge, latitude.
    pub south: f64,
    /// Western edge, longitude.
    pub west: f64,
    /// Northern edge, latitude.
    pub north: f64,
    /// Eastern edge, longitude.
    pub east: f64,
}

/// Errors reading land cover files.
#[derive(Debug, thiserror::Error)]
pub enum LandCoverError {
    /// The file is not a GeoTIFF this reader supports.
    #[error("unsupported land cover file: {0}")]
    Unsupported(String),
    /// The GeoTIFF decoder rejected the file.
    #[error("cannot decode GeoTIFF: {0}")]
    GeoTiff(geotiff_reader::Error),
    /// An error in one of the files given to [`LandCover::open`].
    #[error("{}: {source}", path.display())]
    File {
        /// The file concerned.
        path: PathBuf,
        /// What went wrong.
        source: Box<LandCoverError>,
    },
}

impl From<RasterError> for LandCoverError {
    fn from(e: RasterError) -> Self {
        match e {
            RasterError::Unsupported(msg) => LandCoverError::Unsupported(msg),
            RasterError::GeoTiff(e) => LandCoverError::GeoTiff(e),
        }
    }
}

/// The land cover inside a window, from any number of files.
#[derive(Debug, Clone, Default)]
pub struct LandCover {
    tiles: Vec<Tile>,
}

impl LandCover {
    /// Reads the pixels inside `window` from every file; a file that does not touch the window is skipped.
    ///
    /// # Errors
    ///
    /// [`LandCoverError::File`], naming the first file that is not a single-band GeoTIFF in EPSG:4326, cannot
    /// be decoded, or needs a window above 16 000 pixels per side.
    pub fn open(paths: &[PathBuf], window: GeoWindow) -> Result<LandCover, LandCoverError> {
        let mut tiles = Vec::new();
        for path in paths {
            let tile = byte_raster::open(path, window).map_err(|source| LandCoverError::File {
                path: path.clone(),
                source: Box::new(source.into()),
            })?;
            tiles.extend(tile);
        }
        Ok(LandCover { tiles })
    }

    /// Like [`LandCover::open`] for a file that is already in memory (the entry point of the fuzz target).
    ///
    /// # Errors
    ///
    /// As [`LandCover::open`], without the file name.
    pub fn from_bytes(bytes: Vec<u8>, window: GeoWindow) -> Result<LandCover, LandCoverError> {
        Ok(LandCover {
            tiles: byte_raster::from_bytes(bytes, window)?
                .into_iter()
                .collect(),
        })
    }

    /// Synthetic land cover for tests: `f(lat, lon)` is the class code at the pixel centres of a grid with
    /// `pixel_deg` spacing that covers `west..east` and `south..north` (degrees).
    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    pub fn from_fn(
        west: f64,
        south: f64,
        east: f64,
        north: f64,
        pixel_deg: f64,
        f: impl Fn(f64, f64) -> u8,
    ) -> LandCover {
        let window = GeoWindow {
            south,
            west,
            north,
            east,
        };
        LandCover {
            tiles: vec![Tile::from_fn(window, pixel_deg, f)],
        }
    }

    /// The `WorldCover` code of the pixel that contains (`lat`, `lon`): `None` outside the window and the
    /// files, for code 0 (no data) and for non-finite input.
    #[must_use]
    pub fn class_code(&self, lat: f64, lon: f64) -> Option<u8> {
        self.tiles
            .iter()
            .find_map(|t| t.value(lat, lon))
            .filter(|&code| code != 0)
    }

    /// Pixels held in memory.
    #[must_use]
    pub fn pixel_count(&self) -> usize {
        self.tiles.iter().map(Tile::len).sum()
    }
}

/// The ground class for a `WorldCover` code, `None` for codes that say nothing useful.
///
/// Tree cover and mangroves are the conifer floor (OSM's `leaf_type` decides the deciduous one, see
/// [`crate::surface::osm_ground_class`]); shrubland is scrub; grassland and wetland are grass; cropland is farmland,
/// built-up land a settlement and water a water bed; snow is snow, moss and lichen are rock. Bare ground is sand in a
/// `dry` climate and rock elsewhere.
#[must_use]
pub fn surface_of(code: u8, climate: Climate) -> Option<SurfaceClass> {
    match code {
        10 | 95 => Some(SurfaceClass::ForestConifer),
        20 => Some(SurfaceClass::Scrub),
        30 | 90 => Some(SurfaceClass::Grass),
        40 => Some(SurfaceClass::Farmland),
        50 => Some(SurfaceClass::Settlement),
        60 => Some(if climate == Climate::Dry {
            SurfaceClass::Sand
        } else {
            SurfaceClass::Rock
        }),
        70 => Some(SurfaceClass::Snow),
        80 => Some(SurfaceClass::WaterBed),
        100 => Some(SurfaceClass::Rock),
        _ => None,
    }
}

/// Whether the snow line overrides the class of this `WorldCover` code: bare or sparse vegetation (60), grassland
/// (30) and moss and lichen (100).
///
/// `WorldCover` is summer data, so an alpine summit it calls bare ground, grass or moss is snow above the snow line
/// ([`crate::surface::build_surfaces`] decides that with the cell's height). Every other code keeps its class: a
/// forest above the line stays a forest floor, and shrubland, cropland, built-up land, water and wetland are what the
/// line cannot turn into snow.
#[must_use]
pub fn snow_line_overrides(code: u8) -> bool {
    matches!(code, 30 | 60 | 100)
}
