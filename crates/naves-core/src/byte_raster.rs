// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The reader of a window of a one-band, 8-bit GeoTIFF in EPSG:4326, shared by the land cover and the tree cover.
//!
//! Such a file can have 36 000 x 36 000 pixels, so it is never read whole: only the pixels inside the
//! [`GeoWindow`] of the map are decoded. Row 0 of a file is its northern row.

use std::path::Path;

use geotiff_reader::GeoTiffFile;

use crate::landcover::GeoWindow;

/// Largest accepted window side in pixels.
const MAX_WINDOW_SIDE: u32 = 16_000;

/// Why a file cannot be read; the callers turn it into their own error.
#[derive(Debug)]
pub(crate) enum RasterError {
    /// The file is not a GeoTIFF this reader supports.
    Unsupported(String),
    /// The GeoTIFF decoder rejected the file.
    GeoTiff(geotiff_reader::Error),
}

fn unsupported<T>(msg: impl Into<String>) -> Result<T, RasterError> {
    Err(RasterError::Unsupported(msg.into()))
}

fn geotiff_error(e: geotiff_reader::Error) -> RasterError {
    match e {
        geotiff_reader::Error::NotGeoTiff => RasterError::Unsupported(e.to_string()),
        other => RasterError::GeoTiff(other),
    }
}

/// The pixels inside `window` of the file at `path`, `None` if it does not touch the window.
pub(crate) fn open(path: &Path, window: GeoWindow) -> Result<Option<Tile>, RasterError> {
    let file = GeoTiffFile::open(path).map_err(geotiff_error)?;
    read_window(&file, window)
}

/// Like [`open`], but refuses a sparse file, whether or not the hole is inside the window: the decoder ignores
/// the `NoData` tag and reads a missing block as zeros, which would pass for data.
pub(crate) fn open_complete(path: &Path, window: GeoWindow) -> Result<Option<Tile>, RasterError> {
    let file = GeoTiffFile::open(path).map_err(geotiff_error)?;
    check_complete(&file)?;
    read_window(&file, window)
}

/// Every strip or tile of the image has data in the file (an offset and a byte count that are not 0).
fn check_complete(file: &GeoTiffFile) -> Result<(), RasterError> {
    let ifd = file
        .tiff()
        .ifd(file.base_ifd_index())
        .map_err(|e| RasterError::Unsupported(e.to_string()))?;
    let tables = [
        ifd.strip_offsets(),
        ifd.strip_byte_counts(),
        ifd.tile_offsets(),
        ifd.tile_byte_counts(),
    ];
    if tables.iter().flatten().any(|table| table.contains(&0)) {
        return unsupported(
            "parts of the image are missing (a sparse file); give it a NoData value above 100 (for example \
             `-a_nodata 255` with gdal_edit.py), then `gdal_translate -co SPARSE_OK=FALSE in.tif out.tif`",
        );
    }
    Ok(())
}

/// Like [`open`] for a file that is already in memory.
pub(crate) fn from_bytes(bytes: Vec<u8>, window: GeoWindow) -> Result<Option<Tile>, RasterError> {
    let file = GeoTiffFile::from_bytes(bytes).map_err(geotiff_error)?;
    read_window(&file, window)
}

/// The decoded window of one file.
#[derive(Debug, Clone)]
pub(crate) struct Tile {
    west: f64,
    north: f64,
    pixel_x: f64,
    pixel_y: f64,
    col0: u32,
    row0: u32,
    cols: u32,
    rows: u32,
    data: Vec<u8>,
}

impl Tile {
    /// The byte of the pixel that contains (`lat`, `lon`), `None` outside the window and the file and for
    /// non-finite input.
    pub(crate) fn value(&self, lat: f64, lon: f64) -> Option<u8> {
        let col = index(((lon - self.west) / self.pixel_x).floor())?;
        let row = index(((self.north - lat) / self.pixel_y).floor())?;
        let col = col.checked_sub(self.col0).filter(|&c| c < self.cols)?;
        let row = row.checked_sub(self.row0).filter(|&r| r < self.rows)?;
        let at = usize::try_from(row)
            .ok()?
            .checked_mul(usize::try_from(self.cols).ok()?)?
            .checked_add(usize::try_from(col).ok()?)?;
        self.data.get(at).copied()
    }

    /// Pixels held in memory.
    pub(crate) fn len(&self) -> usize {
        self.data.len()
    }

    /// A synthetic tile for tests: `f(lat, lon)` is the byte at the pixel centres of a grid with `pixel_deg`
    /// spacing that covers `window`.
    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn from_fn(window: GeoWindow, pixel_deg: f64, f: impl Fn(f64, f64) -> u8) -> Tile {
        let side = |span: f64| index((span / pixel_deg).round()).unwrap_or(0);
        let cols = side(window.east - window.west);
        let rows = side(window.north - window.south);
        let mut data = Vec::new();
        for row in 0..rows {
            let lat = window.north - (f64::from(row) + 0.5) * pixel_deg;
            for col in 0..cols {
                data.push(f(lat, window.west + (f64::from(col) + 0.5) * pixel_deg));
            }
        }
        Tile {
            west: window.west,
            north: window.north,
            pixel_x: pixel_deg,
            pixel_y: pixel_deg,
            col0: 0,
            row0: 0,
            cols,
            rows,
            data,
        }
    }
}

/// `v` as a pixel index if it is a finite value in `0..=u32::MAX`.
fn index(v: f64) -> Option<u32> {
    if v.is_finite() && v >= 0.0 && v <= f64::from(u32::MAX) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "range-checked above"
        )]
        Some(v as u32)
    } else {
        None
    }
}

/// `v` clamped to `0..=max` (NaN counts as 0).
fn clamp_index(v: f64, max: u32) -> u32 {
    if v.is_nan() || v <= 0.0 {
        0
    } else {
        index(v).map_or(max, |i| i.min(max))
    }
}

fn read_window(file: &GeoTiffFile, window: GeoWindow) -> Result<Option<Tile>, RasterError> {
    let (width, height) = (file.width(), file.height());
    if file.band_count() != 1 {
        return unsupported("not a single-band image");
    }
    if file.epsg() != Some(4326) {
        return unsupported("only geographic WGS84 (EPSG:4326) GeoTIFFs are supported");
    }
    let Some(transform) = file.transform() else {
        return unsupported("no geo-referencing");
    };
    let (west, north) = transform.pixel_to_geo(0.0, 0.0);
    let (next_lon, next_lon_lat) = transform.pixel_to_geo(1.0, 0.0);
    let (next_row_lon, next_row_lat) = transform.pixel_to_geo(0.0, 1.0);
    let (pixel_x, pixel_y) = (next_lon - west, north - next_row_lat);
    let rotated = (next_lon_lat - north).abs() > 1e-12 || (next_row_lon - west).abs() > 1e-12;
    let valid = |v: f64| v.is_finite() && v > 0.0;
    if rotated || !(valid(pixel_x) && valid(pixel_y) && west.is_finite() && north.is_finite()) {
        return unsupported("rotated or invalid geo-transform");
    }
    if ![window.south, window.west, window.north, window.east]
        .iter()
        .all(|v| v.is_finite())
    {
        return unsupported("the map window is not finite");
    }
    let first_col = clamp_index(((window.west - west) / pixel_x).floor(), width);
    let end_col = clamp_index(((window.east - west) / pixel_x).ceil(), width);
    let first_row = clamp_index(((north - window.north) / pixel_y).floor(), height);
    let end_row = clamp_index(((north - window.south) / pixel_y).ceil(), height);
    if end_col <= first_col || end_row <= first_row {
        return Ok(None);
    }
    let (win_w, win_h) = (end_col - first_col, end_row - first_row);
    if win_w > MAX_WINDOW_SIDE || win_h > MAX_WINDOW_SIDE {
        return unsupported(format!(
            "the map needs a window of {win_w} x {win_h} pixels, more than the limit of {MAX_WINDOW_SIDE} x {MAX_WINDOW_SIDE}"
        ));
    }
    let to_usize = |v: u32| usize::try_from(v).or_else(|_| unsupported("window too large"));
    let raster = file
        .read_band_window::<u8>(
            0,
            to_usize(first_row)?,
            to_usize(first_col)?,
            to_usize(win_h)?,
            to_usize(win_w)?,
        )
        .map_err(geotiff_error)?;
    let data: Vec<u8> = raster.iter().copied().collect();
    if data.len() != to_usize(win_w)?.saturating_mul(to_usize(win_h)?) {
        return unsupported("decoded size does not match the window");
    }
    Ok(Some(Tile {
        west,
        north,
        pixel_x,
        pixel_y,
        col0: first_col,
        row0: first_row,
        cols: win_w,
        rows: win_h,
        data,
    }))
}
