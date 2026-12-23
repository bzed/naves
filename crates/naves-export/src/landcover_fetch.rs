// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fetching land cover for a project from the ESA `WorldCover` mosaic.
//!
//! `naves landcover fetch` downloads the 3° × 3° GeoTIFF tiles of the map's window (the one [`fetch_window`] gives,
//! with the margin the reader needs) into the `landcover` folder and lists them in `sources.land_cover`. The tile
//! maths here is pure: the network and the file writing come in later. Nothing in `naves build` calls this module.
//!
//! The server's answers are untrusted: every download has a size limit, the name of a tile is built here (never
//! taken from an answer) and an answer that is not a GeoTIFF is refused rather than written.

use std::path::{Path, PathBuf};
use std::time::Duration;

use naves_core::landcover::GeoWindow;
use naves_core::project::Project;

use crate::dem_fetch::fetch_window;
use crate::geotiff_write::write_atomic;
use crate::imagery_fetch::{FetchError, Limited, http_error, too_large, with_tries};

/// Where the tiles of the 2021 v200 mosaic live.
pub const WORLDCOVER_BASE: &str = "https://esa-worldcover.s3.eu-central-1.amazonaws.com";
/// Degrees per side of a `WorldCover` tile.
pub const TILE_DEG: i32 = 3;
/// The folder inside the project the tiles go to.
pub const LANDCOVER_DIR: &str = "landcover";
/// Largest answer accepted for one tile, in bytes.
pub const MAX_TILE_BYTES: u64 = 200 << 20;

/// Start of the file name of a tile, as the mosaic server names it.
const FILE_PREFIX: &str = "ESA_WorldCover_10m_2021_v200_";
/// End of the file name of a tile, as the mosaic server names it.
const FILE_SUFFIX: &str = "_Map.tif";
/// The folder of the map rasters below [`WORLDCOVER_BASE`].
const MAP_PATH: &str = "v200/2021/map";

/// The tiles that cover `window`, named by their south-west corner (`N45E012`), sorted and without duplicates.
///
/// A tile spans [`TILE_DEG`] degrees of latitude and longitude, from the multiple of [`TILE_DEG`] at or below its
/// south and west edges. Both edges belong to the window, so a window that ends exactly on a tile border needs the
/// tile beyond it as well (its last row and column lie there). A window that is not a box of finite edges needs no
/// tile.
#[must_use]
pub fn worldcover_tiles(window: &GeoWindow) -> Vec<String> {
    let GeoWindow {
        south,
        west,
        north,
        east,
    } = *window;
    if ![south, west, north, east].iter().all(|v| v.is_finite()) || south >= north || west >= east {
        return Vec::new();
    }
    let mut tiles = Vec::new();
    for lat in tile_corners(south, north, 90.0) {
        for lon in tile_corners(west, east, 180.0) {
            tiles.push(tile_name(lat, lon));
        }
    }
    tiles.sort_unstable();
    tiles.dedup();
    tiles
}

/// The south-west corners in degrees of the tiles from `from` to `to` (both inclusive), clamped to ±`limit`.
fn tile_corners(from: f64, to: f64, limit: f64) -> Vec<i32> {
    let tile = f64::from(TILE_DEG);
    let index = |v: f64| v.clamp(-limit, limit) / tile;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to ±180 degrees, so the count of tiles is a whole number far below 2^31"
    )]
    let index = |v: f64| index(v).floor() as i32;
    (index(from)..=index(to)).map(|i| i * TILE_DEG).collect()
}

/// The name of the tile whose south-west corner is `lat` degrees north and `lon` degrees east: `N`/`S` and two
/// digits, `E`/`W` and three, as the mosaic names its files (`N45E012`, `S03W003`).
fn tile_name(lat: i32, lon: i32) -> String {
    let (ns, ew) = (
        if lat < 0 { 'S' } else { 'N' },
        if lon < 0 { 'W' } else { 'E' },
    );
    let (lat, lon) = (lat.unsigned_abs(), lon.unsigned_abs());
    format!("{ns}{lat:02}{ew}{lon:03}")
}

/// The file name of `tile` in the mosaic, `ESA_WorldCover_10m_2021_v200_N45E012_Map.tif`.
#[must_use]
pub fn worldcover_file(tile: &str) -> String {
    format!("{FILE_PREFIX}{tile}{FILE_SUFFIX}")
}

/// The address of `tile` below `base`: `{base}/v200/2021/map/ESA_WorldCover_10m_2021_v200_{tile}_Map.tif`.
#[must_use]
pub fn worldcover_url(base: &str, tile: &str) -> String {
    format!(
        "{}/{MAP_PATH}/{}",
        base.trim_end_matches('/'),
        worldcover_file(tile)
    )
}

/// The agent the tiles are fetched with: `https` only, unless `base` is a plain `http` address (a mirror, or the
/// server the tests run on this machine).
pub(crate) fn agent_for(base: &str) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(!base.starts_with("http://"))
        .max_redirects(5)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_mins(30)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .user_agent(concat!("naves/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Whether `bytes` start with the magic of a TIFF file, either byte order.
pub(crate) fn is_tiff(bytes: &[u8]) -> bool {
    bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*")
}

/// Downloads one tile, at most [`MAX_TILE_BYTES`] bytes, through three tries.
///
/// # Errors
///
/// [`FetchError::Http`] if the request fails or the answer is larger than [`MAX_TILE_BYTES`],
/// [`FetchError::Service`] if the answer is not a GeoTIFF (an error page of the server, say).
fn download(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, FetchError> {
    let bytes = get_limited(agent, url, MAX_TILE_BYTES)?;
    if !is_tiff(&bytes) {
        return Err(FetchError::Service {
            source_id: "WorldCover".to_string(),
            why: format!("{url} is not a GeoTIFF; the server may have answered with an error page"),
        });
    }
    Ok(bytes)
}

/// The body of a status 200 answer of at most `max_bytes` bytes, through three tries. `agent` is one of
/// [`agent_for`].
///
/// # Errors
///
/// [`FetchError::Http`] if the request fails or the answer is larger than `max_bytes`.
pub(crate) fn get_limited(
    agent: &ureq::Agent,
    url: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, FetchError> {
    let response = with_tries(url, || {
        let response = agent.get(url).call()?;
        match response.status().as_u16() {
            200 => Ok(response),
            code => Err(ureq::Error::StatusCode(code)),
        }
    })?;
    let mut body = response.into_body();
    let mut reader = body
        .with_config()
        .limit(max_bytes.saturating_add(1))
        .reader();
    let mut bytes = Vec::new();
    let mut limited = Limited::new(&mut bytes, max_bytes);
    std::io::copy(&mut reader, &mut limited).map_err(|e| {
        if limited.exceeded {
            too_large(url, max_bytes)
        } else {
            http_error(url, e)
        }
    })?;
    Ok(bytes)
}

/// Fetches the `WorldCover` tiles of a project into its `landcover` folder and lists them in `sources.land_cover` of
/// `naves.toml`. A tile whose file is already there is not fetched again; the others are downloaded one at a time,
/// each written atomically. `progress` gets short lines about every tile; it is only called from the calling
/// thread. Returns the paths listed in `naves.toml` (relative, `/`-separated).
///
/// `project` is what the window comes from; `naves.toml` is read again for the list, so that a change made during
/// the download stays. It is only written when a tile is missing from
/// `sources.land_cover`, and a failed fetch leaves `naves.toml` as it was (the tiles already written stay).
///
/// # Errors
///
/// [`FetchError`] if the project cannot be projected or saved, the window covers no tile, a request fails, an
/// answer is not a GeoTIFF or too large, or a file cannot be written.
pub fn fetch_landcover(
    project_dir: &Path,
    project: &Project,
    base: &str,
    progress: &dyn Fn(&str),
) -> Result<Vec<PathBuf>, FetchError> {
    let window = fetch_window(project)?;
    let tiles = worldcover_tiles(&window);
    if tiles.is_empty() {
        return Err(FetchError::Other(format!(
            "the window of the map ({:.4}..{:.4} N, {:.4}..{:.4} E) covers no WorldCover tile",
            window.south, window.north, window.west, window.east
        )));
    }
    let agent = agent_for(base);
    let mut listed = Vec::with_capacity(tiles.len());
    for tile in &tiles {
        // always a slash: a project written on Windows must still find its files on Linux
        let relative = PathBuf::from(format!("{LANDCOVER_DIR}/{}", worldcover_file(tile)));
        let path = project_dir.join(&relative);
        if path.is_file() {
            progress(&format!("{tile}: already there, not fetched again"));
        } else {
            let url = worldcover_url(base, tile);
            progress(&format!("{tile}: fetching {url}"));
            let bytes = download(&agent, &url)?;
            write_atomic(&path, &bytes)?;
            progress(&format!("wrote {}", relative.display()));
        }
        listed.push(relative);
    }

    // read again: the project may have been changed while the tiles were downloaded
    let mut project = Project::load(project_dir)?;
    let mut changed = false;
    for relative in &listed {
        if !project.sources.land_cover.contains(relative) {
            project.sources.land_cover.push(relative.clone());
            changed = true;
        }
    }
    if changed {
        project.save(project_dir)?;
    }
    Ok(listed)
}
