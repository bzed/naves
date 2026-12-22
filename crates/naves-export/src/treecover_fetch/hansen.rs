// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Hansen Global Forest Change tiles: `treecover2000` and `lossyear` of the window.
//!
//! A tile covers 10° x 10° with 40000 x 40000 pixels of 0.00025°, LZW, one row per strip, about 400 MB. Only the
//! rows of the window are downloaded, by HTTP range requests in blocks, which the `tiff` decoder reads through a
//! `Read + Seek` adapter. A pixel with a loss year is no measurement: the forest of the year 2000 is gone.
//!
//! The server's answers are untrusted: every range answer must be a `206` with the asked `Content-Range` and length,
//! a tile must have the expected size and sample type, the decoder's buffers are limited and all range answers of a
//! fetch together have a limit.

use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;

use naves_core::landcover::GeoWindow;
use tiff::ColorType;
use tiff::decoder::{ChunkType, Decoder, Limits};
use tiff::tags::{SampleFormat, Tag};

use crate::geotiff_write::CoverMosaic;
use crate::imagery_fetch::{FetchError, http_error, with_tries};
use crate::landcover_fetch::agent_for;

/// Where the tiles of version 1.13 (loss to 2025) live.
pub const HANSEN_BASE: &str =
    "https://storage.googleapis.com/earthenginepartners-hansen/GFC-2025-v1.13";
/// Start of the file name of a tile.
const FILE_PREFIX: &str = "Hansen_GFC-2025-v1.13_";
/// Degrees per side of a tile.
const TILE_DEG: u32 = 10;
/// Tiles around the earth, west to east, and from the north pole to the south.
const COLUMNS: u32 = 36;
const ROWS: u32 = 18;
/// Range blocks kept of a file. The decoder reads the tables of the first block once and then the rows in order,
/// going back at most to the block before the current one, so no block is asked for twice.
const BLOCKS: usize = 4;
/// Largest side of the window in pixels, the limit of the reader of the files.
const MAX_SIDE: u32 = 16_000;
/// Largest buffer the decoder may allocate for a strip or a tag.
const DECODER_LIMIT: usize = 1 << 20;

/// The layout of the tiles: what a fetch expects and how it asks.
#[derive(Debug, Clone, Copy)]
pub struct TileShape {
    /// Pixels per side of a tile.
    pub side: u32,
    /// Bytes per range request.
    pub block: u64,
    /// Most bytes of all range answers of a fetch.
    pub max_bytes: u64,
}

impl TileShape {
    /// The real tiles: 40000 pixels, asked for in blocks of 1 MiB, at most 1 GiB per fetch.
    pub(crate) const HANSEN: TileShape = TileShape {
        side: 40_000,
        block: 1 << 20,
        max_bytes: 1 << 30,
    };
}

/// The tiles that cover `window`, named by their north-west corner (`50N_010E`), sorted. A window that is not a box
/// of finite edges needs none.
#[must_use]
pub fn hansen_tiles(window: &GeoWindow) -> Vec<String> {
    // with `TILE_DEG` pixels per tile side, a pixel is a degree
    let mut tiles: Vec<String> = pixel_range(window, TILE_DEG)
        .into_iter()
        .flat_map(|(rows, cols)| tiles_of(rows, cols, TILE_DEG))
        .map(|(row, col)| tile_name(row, col))
        .collect();
    tiles.sort_unstable();
    tiles
}

/// The tiles (row, column) that hold the pixels `rows` x `cols`, with `per_tile` pixels per tile side.
fn tiles_of(rows: Range<u32>, cols: Range<u32>, per_tile: u32) -> impl Iterator<Item = (u32, u32)> {
    let touched = move |r: Range<u32>| (r.start / per_tile)..r.end.div_ceil(per_tile);
    touched(rows).flat_map(move |row| touched(cols.clone()).map(move |col| (row, col)))
}

/// The address of the layer of a tile: `{base}/Hansen_GFC-2025-v1.13_{layer}_{tile}.tif`.
#[must_use]
pub fn hansen_url(base: &str, layer: &str, tile: &str) -> String {
    format!(
        "{}/{FILE_PREFIX}{layer}_{tile}.tif",
        base.trim_end_matches('/')
    )
}

/// The name of the tile in row `row` (from 90° N) and column `col` (from 180° W): its north-west corner.
fn tile_name(row: u32, col: u32) -> String {
    let lat = 90 - i64::from(row) * i64::from(TILE_DEG);
    let lon = i64::from(col) * i64::from(TILE_DEG) - 180;
    let ns = if lat < 0 { 'S' } else { 'N' };
    let ew = if lon < 0 { 'W' } else { 'E' };
    format!(
        "{:02}{ns}_{:03}{ew}",
        lat.unsigned_abs(),
        lon.unsigned_abs()
    )
}

/// The rows (from 90° N) and columns (from 180° W) of the pixels that `window` touches, on the grid of the whole
/// earth with `per_tile` pixels per tile side. `None` for a window that is not a box of finite edges.
fn pixel_range(window: &GeoWindow, per_tile: u32) -> Option<(Range<u32>, Range<u32>)> {
    let GeoWindow {
        south,
        west,
        north,
        east,
    } = *window;
    if ![south, west, north, east].iter().all(|v| v.is_finite()) || south >= north || west >= east {
        return None;
    }
    let per_degree = f64::from(per_tile) / f64::from(TILE_DEG);
    // the pixel that lies `degrees` from the edge of the earth, clamped to its pixels
    let index = |degrees: f64, tiles: u32, round: fn(f64) -> f64| {
        let last = f64::from(tiles.saturating_mul(per_tile));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to the pixels of the earth, which fit a u32, before the cast"
        )]
        let index = round(degrees * per_degree).clamp(0.0, last) as u32;
        index
    };
    let rows = index(90.0 - north, ROWS, f64::floor)..index(90.0 - south, ROWS, f64::ceil);
    let cols = index(west + 180.0, COLUMNS, f64::floor)..index(east + 180.0, COLUMNS, f64::ceil);
    (!rows.is_empty() && !cols.is_empty()).then_some((rows, cols))
}

fn service(why: String) -> FetchError {
    FetchError::Service {
        source_id: "Hansen".to_string(),
        why,
    }
}

/// The tree cover of `window` on the grid of the tiles, and the bounds of those pixels: `treecover2000`, with 255
/// where it is above 100, where forest was lost and where there is no tile.
///
/// # Errors
///
/// [`FetchError`] if the window is too large or covers no tile, a request fails or an answer cannot be used.
pub(crate) fn fetch_cover(
    base: &str,
    window: &GeoWindow,
    shape: TileShape,
    progress: &dyn Fn(&str),
) -> Result<(CoverMosaic, GeoWindow), FetchError> {
    let Some((rows, cols)) = pixel_range(window, shape.side) else {
        return Err(FetchError::Other(format!(
            "the window of the map ({:.4}..{:.4} N, {:.4}..{:.4} E) covers no Hansen tile",
            window.south, window.north, window.west, window.east
        )));
    };
    let (width, height) = (cols.end - cols.start, rows.end - rows.start);
    if width > MAX_SIDE || height > MAX_SIDE {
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
    let agent = agent_for(base);
    let downloaded = Cell::new(0);
    let side = shape.side;
    for (tile_row, tile_col) in tiles_of(rows.clone(), cols.clone(), side) {
        let name = tile_name(tile_row, tile_col);
        // the part of the window in this tile, in the pixels of the tile
        let (top, left) = (tile_row * side, tile_col * side);
        let part_rows = rows.start.max(top) - top..(rows.end - top).min(side);
        let part_cols = cols.start.max(left) - left..(cols.end - left).min(side);
        let read = |layer: &str| {
            let url = hansen_url(base, layer, &name);
            progress(&format!("{name}: reading {url}"));
            read_layer(
                &agent,
                url,
                shape,
                part_rows.clone(),
                part_cols.clone(),
                &downloaded,
            )
        };
        let Some(mut cover) = read("treecover2000")? else {
            progress(&format!("{name}: no tile, no measurement there"));
            continue;
        };
        let Some(lost) = read("lossyear")? else {
            progress(&format!(
                "{name}: no loss tile, so no measurement there either"
            ));
            continue;
        };
        for (value, year) in cover.iter_mut().zip(lost) {
            if *value > 100 || year > 0 {
                *value = 255;
            }
        }
        paste(
            &mut mosaic,
            &cover,
            part_cols.end - part_cols.start,
            top + part_rows.start - rows.start,
            left + part_cols.start - cols.start,
        );
    }
    progress(&format!(
        "Hansen: {:.1} MB downloaded",
        megabytes(downloaded.get())
    ));
    let pixel = f64::from(TILE_DEG) / f64::from(side);
    let bounds = GeoWindow {
        west: f64::from(cols.start) * pixel - 180.0,
        east: f64::from(cols.end) * pixel - 180.0,
        north: 90.0 - f64::from(rows.start) * pixel,
        south: 90.0 - f64::from(rows.end) * pixel,
    };
    Ok((mosaic, bounds))
}

fn megabytes(bytes: u64) -> f64 {
    f64::from(u32::try_from(bytes / 1000).unwrap_or(u32::MAX)) / 1000.0
}

/// Copies `part`, rows of `width` pixels, into the mosaic with its first pixel at (`row`, `col`).
fn paste(mosaic: &mut CoverMosaic, part: &[u8], width: u32, row: u32, col: u32) {
    let to_usize = |v: u32| usize::try_from(v).unwrap_or(usize::MAX);
    let start = to_usize(row)
        .saturating_mul(to_usize(mosaic.width))
        .saturating_add(to_usize(col));
    let targets = mosaic
        .data
        .get_mut(start..)
        .unwrap_or_default()
        .chunks_mut(to_usize(mosaic.width));
    for (target, source) in targets.zip(part.chunks(to_usize(width).max(1))) {
        for (to, from) in target.iter_mut().zip(source) {
            *to = *from;
        }
    }
}

/// The pixels `rows` x `cols` of the tile at `url`, `None` if there is no such tile.
fn read_layer(
    agent: &ureq::Agent,
    url: String,
    shape: TileShape,
    rows: Range<u32>,
    cols: Range<u32>,
    downloaded: &Cell<u64>,
) -> Result<Option<Vec<u8>>, FetchError> {
    let Some(mut file) = RangeFile::open(agent, url, shape, downloaded)? else {
        return Ok(None);
    };
    let read = read_tile(&mut file, shape.side, rows, cols);
    // a failed request is the cause of the decoder's error
    if let Some(error) = file.error.take() {
        return Err(error);
    }
    read.map(Some)
        .map_err(|why| service(format!("{}: {why}", file.url)))
}

/// The pixels `rows` x `cols` (row by row) of a tile of `side` x `side` 8-bit pixels with one row per strip.
///
/// # Errors
///
/// A sentence that says why the file is not such a tile or cannot be decoded.
pub fn read_tile<R: Read + Seek>(
    file: R,
    side: u32,
    rows: Range<u32>,
    cols: Range<u32>,
) -> Result<Vec<u8>, String> {
    if rows.end > side || cols.end > side || rows.start > rows.end || cols.start > cols.end {
        return Err("the rows or columns are outside the tile".to_string());
    }
    // `Decoder::new` reads the first directory with the default limits, which allow 1 MiB per tag
    let mut limits = Limits::default();
    limits.decoding_buffer_size = DECODER_LIMIT;
    limits.ifd_value_size = DECODER_LIMIT;
    limits.intermediate_buffer_size = DECODER_LIMIT;
    let why = |e: tiff::TiffError| format!("not a GeoTIFF this can read: {e}");
    let mut decoder = Decoder::new(file).map_err(why)?.with_limits(limits);
    let (width, height) = decoder.dimensions().map_err(why)?;
    if (width, height) != (side, side) {
        return Err(format!(
            "a tile of {width} x {height} pixels, not {side} x {side}"
        ));
    }
    let format = decoder.find_tag_unsigned_vec::<u16>(Tag::SampleFormat);
    let unsigned = format
        .map_err(why)?
        .is_none_or(|f| f == [SampleFormat::Uint.to_u16()]);
    if decoder.colortype().map_err(why)? != ColorType::Gray(8) || !unsigned {
        return Err("a tile that is not one band of unsigned 8-bit values".to_string());
    }
    if decoder.get_chunk_type() != ChunkType::Strip || decoder.chunk_dimensions().1 != 1 {
        return Err("a tile that does not have one row per strip".to_string());
    }
    let to_usize = |v: u32| usize::try_from(v).map_err(|_| "too large".to_string());
    let mut line = vec![0; to_usize(side)?];
    let mut data = Vec::new();
    for row in rows {
        decoder.read_chunk_bytes(row, &mut line).map_err(why)?;
        let part = line.get(to_usize(cols.start)?..to_usize(cols.end)?);
        data.extend_from_slice(part.ok_or("the columns are outside the row")?);
    }
    Ok(data)
}

/// What a range request answered.
enum Answer {
    /// The asked bytes and the size of the whole file.
    Part(Vec<u8>, u64),
    /// The whole file or something else under status 200.
    Whole,
    /// Status 404.
    Missing,
}

/// A file on an HTTP server, read by range requests in blocks, the last few of which are kept.
struct RangeFile<'a> {
    agent: &'a ureq::Agent,
    url: String,
    block: u64,
    max_bytes: u64,
    size: u64,
    at: u64,
    /// The blocks as (index, bytes), the latest last.
    blocks: VecDeque<(u64, Vec<u8>)>,
    downloaded: &'a Cell<u64>,
    /// Why the last read failed, if a request did.
    error: Option<FetchError>,
}

impl<'a> RangeFile<'a> {
    /// Asks for the first block; `None` if the server has no such file.
    fn open(
        agent: &'a ureq::Agent,
        url: String,
        shape: TileShape,
        downloaded: &'a Cell<u64>,
    ) -> Result<Option<Self>, FetchError> {
        let mut file = RangeFile {
            agent,
            url,
            block: shape.block.max(1),
            max_bytes: shape.max_bytes,
            size: 0,
            at: 0,
            blocks: VecDeque::new(),
            downloaded,
            error: None,
        };
        Ok(file.fetch(0)?.then_some(file))
    }

    /// Downloads block `index` and keeps it; `false` if the file does not exist. The size of the file is taken from
    /// the first answer and checked against every later one.
    fn fetch(&mut self, index: u64) -> Result<bool, FetchError> {
        let start = index.saturating_mul(self.block);
        let mut end = start.saturating_add(self.block - 1);
        if self.size > 0 {
            end = end.min(self.size - 1);
        }
        let asked = end.saturating_sub(start).saturating_add(1);
        let total = self.downloaded.get().saturating_add(asked);
        if total > self.max_bytes {
            return Err(http_error(
                &self.url,
                format!(
                    "the fetch would download more than {} bytes",
                    self.max_bytes
                ),
            ));
        }
        let (bytes, size) = match self.request(start, end)? {
            Answer::Part(bytes, size) => (bytes, size),
            Answer::Missing if self.size == 0 => return Ok(false),
            Answer::Missing => return Err(service(format!("{} is gone", self.url))),
            Answer::Whole => {
                return Err(service(format!(
                    "{} does not answer range requests",
                    self.url
                )));
            }
        };
        if self.size > 0 && size != self.size {
            return Err(service(format!("{} changed while it was read", self.url)));
        }
        self.size = size;
        self.downloaded
            .set(self.downloaded.get().saturating_add(bytes.len() as u64));
        if self.blocks.len() >= BLOCKS {
            self.blocks.pop_front();
        }
        self.blocks.push_back((index, bytes));
        Ok(true)
    }

    fn request(&self, start: u64, end: u64) -> Result<Answer, FetchError> {
        let known = self.size;
        let answer = with_tries(&self.url, || {
            let response = self
                .agent
                .get(&self.url)
                .header("Range", format!("bytes={start}-{end}"))
                .call()?;
            match response.status().as_u16() {
                206 => {}
                200 => return Ok(Ok(Answer::Whole)),
                404 => return Ok(Ok(Answer::Missing)),
                code => return Err(ureq::Error::StatusCode(code)),
            }
            let range = response
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string();
            let Some((first, last, size)) = content_range(&range) else {
                return Ok(Err(format!("a Content-Range of \"{range}\"")));
            };
            // the first answer may end earlier than asked: at the end of the file
            let wanted = end.min(size.saturating_sub(1));
            if first != start || last != wanted || size <= start || (known > 0 && size != known) {
                return Ok(Err(format!(
                    "Content-Range \"{range}\" for bytes {start}-{end}"
                )));
            }
            let length = last - first + 1;
            let mut bytes = Vec::new();
            response
                .into_body()
                .with_config()
                .limit(length.saturating_add(1))
                .reader()
                .take(length.saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(ureq::Error::Io)?;
            if bytes.len() as u64 != length {
                return Ok(Err(format!(
                    "{} bytes for a range of {length}",
                    bytes.len()
                )));
            }
            Ok(Ok(Answer::Part(bytes, size)))
        })?;
        answer.map_err(|why| service(format!("{}: the server answered {why}", self.url)))
    }
}

/// The first and last byte and the size of the whole in `bytes 0-9/100`.
fn content_range(text: &str) -> Option<(u64, u64, u64)> {
    let (range, size) = text.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    let (first, last) = (first.parse().ok()?, last.parse().ok()?);
    (first <= last).then_some((first, last, size.parse().ok()?))
}

impl Read for RangeFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at >= self.size {
            return Ok(0);
        }
        let index = self.at / self.block;
        if !self.blocks.iter().any(|(i, _)| *i == index)
            && let Err(error) = self.fetch(index)
        {
            let text = error.to_string();
            self.error = Some(error);
            return Err(std::io::Error::other(text));
        }
        let offset = usize::try_from(self.at % self.block).map_err(std::io::Error::other)?;
        let rest = self
            .blocks
            .iter()
            .find(|(i, _)| *i == index)
            .and_then(|(_, bytes)| bytes.get(offset..))
            .unwrap_or_default();
        let copied = rest.len().min(buf.len());
        for (to, from) in buf.iter_mut().zip(rest) {
            *to = *from;
        }
        self.at = self.at.saturating_add(copied as u64);
        Ok(copied)
    }
}

impl Seek for RangeFile<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => self.size.checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}
