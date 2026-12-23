// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Measured tree cover: GeoTIFF files with one 8-bit band in EPSG:4326, the share of the ground under crowns in
//! percent. 0 to 100 is a measurement, everything above 100 is none (Náves writes 255).
//!
//! The files are those of `sources.tree_cover`, in order of preference.

use std::path::{Path, PathBuf};

use crate::byte_raster::{self, RasterError, Tile};
use crate::landcover::GeoWindow;
use crate::project::TreeCoverFile;

/// Errors reading tree cover files.
#[derive(Debug, thiserror::Error)]
pub enum TreeCoverError {
    /// The file is not there or may not be read.
    #[error("cannot read the file: {0}")]
    Unreadable(std::io::Error),
    /// The file is not a GeoTIFF this reader supports.
    #[error("unsupported tree cover file: {0}")]
    Unsupported(String),
    /// The GeoTIFF decoder rejected the file.
    #[error("cannot decode GeoTIFF: {0}")]
    GeoTiff(geotiff_reader::Error),
    /// An error in one of the files given to [`TreeCover::open`].
    #[error("{}: {source}", path.display())]
    File {
        /// The file concerned.
        path: PathBuf,
        /// What went wrong.
        source: Box<TreeCoverError>,
    },
}

impl From<RasterError> for TreeCoverError {
    fn from(e: RasterError) -> Self {
        match e {
            RasterError::Unsupported(msg) => TreeCoverError::Unsupported(msg),
            RasterError::GeoTiff(e) => TreeCoverError::GeoTiff(e),
        }
    }
}

/// The tree cover one file has at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measurement {
    /// Percent of the ground under crowns, `0..=100`.
    pub percent: u8,
    /// The index of the file in the list given to [`TreeCover::open`].
    pub file: usize,
}

/// The pixels of one file inside the window.
#[derive(Debug, Clone)]
struct Layer {
    file: usize,
    low_growth: bool,
    tile: Tile,
}

impl Layer {
    fn percent(&self, lat: f64, lon: f64) -> Option<u8> {
        self.tile.value(lat, lon).filter(|&v| v <= 100)
    }
}

/// The measured tree cover inside a window, from any number of files.
#[derive(Debug, Clone, Default)]
pub struct TreeCover {
    /// In the order of the list.
    layers: Vec<Layer>,
}

impl TreeCover {
    /// Reads the pixels inside `window` from every file, whose path is relative to `project_dir`; a file that
    /// does not touch the window is skipped.
    ///
    /// # Errors
    ///
    /// [`TreeCoverError::File`], naming the first file that cannot be read (before any is decoded, see
    /// [`TreeCover::check_readable`]), is not a single-band GeoTIFF in EPSG:4326, cannot
    /// be decoded, is sparse (strips or tiles left out), or needs a window above 16 000 pixels per side.
    pub fn open(
        project_dir: &Path,
        files: &[TreeCoverFile],
        window: GeoWindow,
    ) -> Result<TreeCover, TreeCoverError> {
        TreeCover::check_readable(project_dir, files)?;
        let mut layers = Vec::new();
        for (file, listed) in files.iter().enumerate() {
            let path = project_dir.join(&listed.path);
            let tile = byte_raster::open_complete(&path, window).map_err(|source| {
                TreeCoverError::File {
                    path: path.clone(),
                    source: Box::new(source.into()),
                }
            })?;
            layers.extend(tile.map(|tile| Layer {
                file,
                low_growth: listed.low_growth,
                tile,
            }));
        }
        Ok(TreeCover { layers })
    }

    /// Whether every file, its path relative to `project_dir`, can be opened for reading: cheap, for a build to fail
    /// before its long steps. What is in the files is not looked at.
    ///
    /// # Errors
    ///
    /// [`TreeCoverError::File`] with [`TreeCoverError::Unreadable`], naming the first file that cannot.
    pub fn check_readable(
        project_dir: &Path,
        files: &[TreeCoverFile],
    ) -> Result<(), TreeCoverError> {
        for listed in files {
            let path = project_dir.join(&listed.path);
            if let Err(e) = std::fs::File::open(&path) {
                return Err(TreeCoverError::File {
                    path,
                    source: Box::new(TreeCoverError::Unreadable(e)),
                });
            }
        }
        Ok(())
    }

    /// Synthetic tree cover for tests: one file per entry, its `low_growth` flag and `f(lat, lon)`, the value at
    /// the pixel centres of a grid with `pixel_deg` spacing that covers `window`.
    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    #[expect(
        clippy::type_complexity,
        reason = "a list of (low_growth, value) pairs, for tests only"
    )]
    pub fn from_fns(
        files: Vec<(bool, Box<dyn Fn(f64, f64) -> u8>)>,
        window: GeoWindow,
        pixel_deg: f64,
    ) -> TreeCover {
        let layers = files
            .into_iter()
            .enumerate()
            .map(|(file, (low_growth, f))| Layer {
                file,
                low_growth,
                tile: Tile::from_fn(window, pixel_deg, f),
            })
            .collect();
        TreeCover { layers }
    }

    /// The first file with a measurement at the place.
    #[must_use]
    pub fn at(&self, lat: f64, lon: f64) -> Option<Measurement> {
        self.layers.iter().find_map(|layer| {
            layer.percent(lat, lon).map(|percent| Measurement {
                percent,
                file: layer.file,
            })
        })
    }

    /// The largest measurement of all files at the place.
    #[must_use]
    pub fn highest_at(&self, lat: f64, lon: f64) -> Option<u8> {
        self.highest(lat, lon, |_| true)
    }

    /// The largest measurement of the files with `low_growth` at the place.
    #[must_use]
    pub fn low_growth_at(&self, lat: f64, lon: f64) -> Option<u8> {
        self.highest(lat, lon, |low_growth| low_growth)
    }

    /// The largest measurement of the files without `low_growth` at the place.
    #[must_use]
    pub fn tall_only_at(&self, lat: f64, lon: f64) -> Option<u8> {
        self.highest(lat, lon, |low_growth| !low_growth)
    }

    fn highest(&self, lat: f64, lon: f64, wanted: impl Fn(bool) -> bool) -> Option<u8> {
        self.layers
            .iter()
            .filter(|layer| wanted(layer.low_growth))
            .filter_map(|layer| layer.percent(lat, lon))
            .max()
    }
}
