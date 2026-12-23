// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Copernicus HRL Tree Cover Density 2018 ("EU"): 10 m pixels over the area of the EEA, from an image service of
//! the agency, without an account.
//!
//! The window is asked for as pictures of at most 4000 x 4000 pixels on one grid of pixels of 10 m real both ways.
//! `adjustAspectRatio=false` is part of the request: such pixels are not square in degrees, and without it the
//! service widens the box until they are, which shifts the data.
//!
//! The service's answers are untrusted: they have a size limit, errors come as JSON with status 200, and a picture
//! must have the asked size, one band of unsigned 8-bit values and, by its GeoTIFF tags, the asked box to half a pixel:
//! the written file gets the bounds that were asked for.
//!
//! The pictures are tiled, and a tile that is all zeros is left out (offset and byte count 0). The `tiff` decoder
//! does not know that and would return bytes from the start of the file for it, so the tiles are read one by one and
//! the missing ones stay 0. Any other odd entry in the tables of the tiles is an error.
//!
//! Values 254 (unclassifiable) and 255 (outside the area) are no measurement. Outside its area the service also
//! answers 0, which the caller resolves.

use std::io::{Cursor, Read, Seek};

use naves_core::landcover::GeoWindow;
use tiff::decoder::{ChunkType, Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use super::{MAX_SIDE, METRES_PER_DEGREE, is_gray8, megabytes, paste};
use crate::geotiff_write::CoverMosaic;
use crate::imagery_fetch::FetchError;
use crate::landcover_fetch::{agent_for, get_limited, is_tiff};

/// The image service of the EEA.
pub const EU_BASE: &str = "https://image.discomap.eea.europa.eu/arcgis/rest/services/GioLandPublic/HRL_TreeCoverDensity_2018/ImageServer";
/// Real metres per pixel.
pub(crate) const PIXEL_M: f64 = 10.0;
/// Largest side of one request.
const PIECE: u32 = 4000;
/// The area the service has data for.
const EXTENT: GeoWindow = GeoWindow {
    south: 27.0,
    west: -32.0,
    north: 72.4,
    east: 46.3,
};

/// Whether `window` touches the area of the data.
pub(crate) fn touches(window: &GeoWindow) -> bool {
    window.south <= EXTENT.north
        && window.north >= EXTENT.south
        && window.west <= EXTENT.east
        && window.east >= EXTENT.west
}

fn service(why: String) -> FetchError {
    FetchError::Service {
        source_id: "EU".to_string(),
        why,
    }
}

/// The tree cover of `window` in pixels of 10 m real at latitude `lat`, and the bounds of those pixels, which may
/// reach past the south and east of `window` by less than a pixel. Values above 100 are 255.
///
/// # Errors
///
/// [`FetchError`] if the window is too large, a request fails or an answer cannot be used.
pub(crate) fn fetch_cover(
    base: &str,
    window: &GeoWindow,
    lat: f64,
    progress: &dyn Fn(&str),
) -> Result<(CoverMosaic, GeoWindow), FetchError> {
    let dy = PIXEL_M / METRES_PER_DEGREE;
    let dx = dy / lat.to_radians().cos();
    let count = |degrees: f64, pixel: f64| {
        let count = (degrees / pixel).ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to the range of u32 before the cast; NaN becomes 0"
        )]
        let count = count.clamp(0.0, f64::from(u32::MAX)) as u32;
        count
    };
    let width = count(window.east - window.west, dx);
    let height = count(window.north - window.south, dy);
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return Err(FetchError::Other(format!(
            "the map needs {width} x {height} pixels of tree cover, more than {MAX_SIDE} x {MAX_SIDE}"
        )));
    }
    let pixels = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| FetchError::Other("the window is too large".to_string()))?;
    let mut mosaic = CoverMosaic {
        width,
        height,
        data: vec![255; pixels],
    };
    // the edges of column `col` and row `row` of the grid
    let east_of = |col: u32| window.west + f64::from(col) * dx;
    let south_of = |row: u32| window.north - f64::from(row) * dy;
    let agent = agent_for(base);
    let mut downloaded = 0_u64;
    let pieces = width.div_ceil(PIECE) * height.div_ceil(PIECE);
    let mut number = 0;
    for row in (0..height).step_by(PIECE as usize) {
        for col in (0..width).step_by(PIECE as usize) {
            number += 1;
            let size = (PIECE.min(width - col), PIECE.min(height - row));
            progress(&format!("EU: fetching piece {number} of {pieces}"));
            let asked = GeoWindow {
                west: east_of(col),
                south: south_of(row + size.1),
                east: east_of(col + size.0),
                north: south_of(row),
            };
            let url = format!(
                "{}/exportImage?bbox={},{},{},{}&bboxSR=4326&imageSR=4326&size={},{}&format=tiff&pixelType=U8\
                 &interpolation=RSP_NearestNeighbor&adjustAspectRatio=false&f=image",
                base.trim_end_matches('/'),
                asked.west,
                asked.south,
                asked.east,
                asked.north,
                size.0,
                size.1,
            );
            // room for a compression that makes it larger, and for the tables of the file
            let limit = 2 * u64::from(size.0) * u64::from(size.1) + (1 << 20);
            let bytes = get_limited(&agent, &url, limit)?;
            downloaded = downloaded.saturating_add(bytes.len() as u64);
            let piece = read_picture(&bytes, asked, size)
                .map_err(|why| service(format!("{url}: {why}")))?;
            paste(&mut mosaic, &piece, size.0, row, col);
        }
    }
    progress(&format!("EU: {:.1} MB downloaded", megabytes(downloaded)));
    for value in &mut mosaic.data {
        if *value > 100 {
            *value = 255;
        }
    }
    let bounds = GeoWindow {
        west: window.west,
        east: east_of(width),
        north: window.north,
        south: south_of(height),
    };
    Ok((mosaic, bounds))
}

/// The pixels of an answer that must be a picture of `size` of the box `asked`.
///
/// # Errors
///
/// A sentence that says why the answer is not such a picture.
pub fn read_picture(bytes: &[u8], asked: GeoWindow, size: (u32, u32)) -> Result<Vec<u8>, String> {
    if !is_tiff(bytes) {
        // the service reports its errors as JSON with status 200
        let json: Option<serde_json::Value> = serde_json::from_slice(bytes).ok();
        let message = json
            .as_ref()
            .and_then(|j| j.pointer("/error/message"))
            .and_then(serde_json::Value::as_str);
        return Err(match message {
            Some(message) => format!(
                "the server answered with an error: {}",
                message.chars().take(200).collect::<String>()
            ),
            None => "the answer is not a GeoTIFF".to_string(),
        });
    }
    let pixels = usize::try_from(u64::from(size.0) * u64::from(size.1))
        .map_err(|_| "too large".to_string())?;
    let mut limits = Limits::default();
    // the crate holds tag values to this limit too, and a small piece has fewer pixels than its tags have bytes
    limits.decoding_buffer_size = pixels.max(1 << 20);
    limits.ifd_value_size = 1 << 20;
    limits.intermediate_buffer_size = pixels.saturating_add(1 << 20);
    let why = |e: tiff::TiffError| format!("not a GeoTIFF this can read: {e}");
    let mut decoder = Decoder::new(Cursor::new(bytes))
        .map_err(why)?
        .with_limits(limits);
    let (width, height) = decoder.dimensions().map_err(why)?;
    if (width, height) != size {
        return Err(format!(
            "a picture of {width} x {height} pixels, not {} x {}",
            size.0, size.1
        ));
    }
    if !is_gray8(&mut decoder).map_err(why)? {
        return Err("a picture that is not one band of unsigned 8-bit values".to_string());
    }
    check_box(&mut decoder, asked, size)?;
    read_chunks(&mut decoder, size, pixels)
}

/// Refuses a picture that does not lie on `asked`, to half a pixel.
fn check_box<R: Read + Seek>(
    decoder: &mut Decoder<R>,
    asked: GeoWindow,
    size: (u32, u32),
) -> Result<(), String> {
    let mut tag = |tag| decoder.get_tag_f64_vec(tag).unwrap_or_default();
    let scale = tag(Tag::ModelPixelScaleTag);
    let tie = tag(Tag::ModelTiepointTag);
    let (&[x, y, ..], &[col, row, _, lon, lat, ..]) = (scale.as_slice(), tie.as_slice()) else {
        return Err("a picture that does not say where it lies".to_string());
    };
    let (columns, rows) = (f64::from(size.0), f64::from(size.1));
    let (west, north) = (lon - col * x, lat + row * y);
    let half_x = (asked.east - asked.west) / columns / 2.0;
    let half_y = (asked.north - asked.south) / rows / 2.0;
    let edges = [
        (west, asked.west, half_x),
        (west + columns * x, asked.east, half_x),
        (north, asked.north, half_y),
        (north - rows * y, asked.south, half_y),
    ];
    // false for a NaN as well
    if edges
        .iter()
        .all(|(is, wanted, half)| (is - wanted).abs() <= *half)
    {
        return Ok(());
    }
    Err(format!(
        "a picture of another box: {west}, {}, {}, {north} instead of {}, {}, {}, {}",
        north - rows * y,
        west + columns * x,
        asked.west,
        asked.south,
        asked.east,
        asked.north
    ))
}

/// The pixels of the tiles or strips of the picture. A chunk without offset and byte count is all zeros.
fn read_chunks<R: Read + Seek>(
    decoder: &mut Decoder<R>,
    (width, height): (u32, u32),
    pixels: usize,
) -> Result<Vec<u8>, String> {
    let why = |e: tiff::TiffError| format!("not a GeoTIFF this can read: {e}");
    let kind = decoder.get_chunk_type();
    let (offsets, counts) = match kind {
        ChunkType::Tile => (Tag::TileOffsets, Tag::TileByteCounts),
        ChunkType::Strip => (Tag::StripOffsets, Tag::StripByteCounts),
    };
    let offsets = decoder.get_tag_u64_vec(offsets).map_err(why)?;
    let lengths = decoder.get_tag_u64_vec(counts).map_err(why)?;
    let uncompressed = decoder
        .find_tag_unsigned::<u16>(Tag::Compression)
        .map_err(why)?
        .is_none_or(|c| c == 1);
    let (chunk_width, chunk_height) = decoder.chunk_dimensions();
    if chunk_width == 0 || chunk_height == 0 {
        return Err("a picture with empty tiles".to_string());
    }
    let across = width.div_ceil(chunk_width);
    let count = across.saturating_mul(height.div_ceil(chunk_height));
    let tables_fit = |table: &[u64]| u64::try_from(table.len()) == Ok(u64::from(count));
    if !tables_fit(&offsets) || !tables_fit(&lengths) {
        return Err("a picture without all its tiles".to_string());
    }
    let mut picture = CoverMosaic {
        width,
        height,
        data: vec![0; pixels],
    };
    for (index, (offset, length)) in (0..count).zip(offsets.into_iter().zip(lengths)) {
        if offset == 0 && length == 0 {
            continue;
        }
        if offset == 0 || length == 0 {
            return Err(format!(
                "tile {index} has offset {offset} and {length} bytes"
            ));
        }
        let (chunk_cols, chunk_rows) = decoder.chunk_data_dimensions(index);
        // a tile is stored whole, the last strip only with the rows it has
        let (full_cols, full_rows) = match kind {
            ChunkType::Tile => (chunk_width, chunk_height),
            ChunkType::Strip => (chunk_cols, chunk_rows),
        };
        if uncompressed && length < u64::from(full_cols) * u64::from(full_rows) {
            return Err(format!("tile {index} has only {length} bytes"));
        }
        let DecodingResult::U8(data) = decoder.read_chunk(index).map_err(why)? else {
            return Err("a picture that is not one band of unsigned 8-bit values".to_string());
        };
        let (row, col) = (index / across * chunk_height, index % across * chunk_width);
        paste(&mut picture, &data, chunk_cols, row, col);
    }
    Ok(picture.data)
}
