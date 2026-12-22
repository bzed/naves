// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves treecover fetch`: downloads measured tree cover for a project and lists it in `sources.tree_cover`.
//!
//! The source is the worldwide Hansen Global Forest Change data (see [`hansen`]). The written file is the one
//! `naves_core::treecover` reads: one 8-bit band in EPSG:4326, 0 to 100 percent of the ground under crowns, 255 no
//! measurement. All quirks of a source are resolved here; the build knows the file format only. Nothing in
//! `naves build` calls this module.

pub mod hansen;

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use naves_core::heightmap::MapGeo;
use naves_core::landcover::GeoWindow;
use naves_core::project::{Project, TreeCoverFile};
use tiff::decoder::Decoder;
use tiff::tags::Tag;

use crate::dem_fetch::{MARGIN_M, fetch_window};
use crate::geotiff_write::{CoverMosaic, write_cover};
use crate::imagery_fetch::FetchError;
pub use hansen::{HANSEN_BASE, TileShape, hansen_tiles, hansen_url};

/// The folder inside the project the files go to.
pub const TREECOVER_DIR: &str = "treecover";
/// The file of the Hansen source.
const HANSEN_FILE: &str = "hansen_gfc_v1.13.tif";
/// The credit the Hansen source asks for, with the changes noted as CC BY 4.0 demands.
const HANSEN_CREDIT: &str = "Hansen/UMD/Google/USGS/NASA, Global Forest Change v1.13, \
                             https://glad.earthengine.app/view/global-forest-change; changed by Náves";
/// A 0 counts as a measurement only if there is tree cover within this many real metres.
const REACH_M: f64 = 1000.0;
/// Real metres per degree of latitude.
const METRES_PER_DEGREE: f64 = 111_319.49;

/// A source of tree cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Hansen Global Forest Change, worldwide, 30 m.
    Hansen,
}

/// Where the sources live.
#[derive(Debug, Clone, Copy)]
pub struct Endpoints<'a> {
    /// The base address of the Hansen tiles.
    pub hansen: &'a str,
}

impl Default for Endpoints<'static> {
    fn default() -> Self {
        Endpoints {
            hansen: HANSEN_BASE,
        }
    }
}

/// What to fetch.
#[derive(Debug, Clone, Copy, Default)]
pub struct TreeCoverRequest {
    /// Only this source; `None` for all.
    pub source: Option<Source>,
    /// Fetch again what is already there.
    pub refresh: bool,
}

/// Fetches the tree cover of the map's window into the project's `treecover` folder and lists it in
/// `sources.tree_cover` of `naves.toml` (an entry with the same path is replaced where it stands, a new one is
/// added at the end). A file that is there and covers the window is kept unless `request.refresh`. Where nothing
/// is measured in the whole window, no file is written. `naves.toml` is saved once, at the end, and only if the
/// list changed. `progress` gets short lines; it is only called from the calling thread. Returns the paths of the
/// files (relative, `/`-separated).
///
/// # Errors
///
/// [`FetchError`] if the project cannot be projected or saved, the window is too large or covers no tile, a
/// request fails, an answer cannot be used, or a file cannot be written.
pub fn fetch_treecover(
    project_dir: &Path,
    project: &Project,
    endpoints: &Endpoints<'_>,
    request: &TreeCoverRequest,
    progress: &dyn Fn(&str),
) -> Result<Vec<PathBuf>, FetchError> {
    fetch(
        project_dir,
        project,
        endpoints,
        *request,
        progress,
        TileShape::HANSEN,
    )
}

/// [`fetch_treecover`] for tests, whose synthetic tiles are far smaller than the real ones.
///
/// # Errors
///
/// As [`fetch_treecover`].
#[cfg(any(test, feature = "test-util"))]
pub fn fetch_treecover_with_tiles(
    project_dir: &Path,
    project: &Project,
    endpoints: &Endpoints<'_>,
    request: &TreeCoverRequest,
    progress: &dyn Fn(&str),
    shape: TileShape,
) -> Result<Vec<PathBuf>, FetchError> {
    fetch(project_dir, project, endpoints, *request, progress, shape)
}

fn fetch(
    project_dir: &Path,
    project: &Project,
    endpoints: &Endpoints<'_>,
    request: TreeCoverRequest,
    progress: &dyn Fn(&str),
    shape: TileShape,
) -> Result<Vec<PathBuf>, FetchError> {
    // Hansen is the only source so far, so every request means it
    let Source::Hansen = request.source.unwrap_or(Source::Hansen);
    let relative = PathBuf::from(TREECOVER_DIR).join(HANSEN_FILE);
    let path = project_dir.join(&relative);
    let kept = !request.refresh && covers(&path, &fetch_window(project)?);
    if kept {
        progress("Hansen: already there and covers the map, not fetched again");
    } else {
        let wide = MapGeo::new(project)?.window((MARGIN_M + REACH_M) * project.scale.horizontal)?;
        let (mut cover, bounds) = hansen::fetch_cover(endpoints.hansen, &wide, shape, progress)?;
        let pixel = (bounds.north - bounds.south) / f64::from(cover.height);
        let north_m = pixel * METRES_PER_DEGREE;
        let east_m = north_m * project.area.center_lat.to_radians().cos();
        unmeasure_far_zeros(&mut cover, (east_m, north_m), REACH_M);
        if cover.data.iter().all(|&v| v > 100) {
            progress("Hansen: no measurement anywhere in the window, no file written");
            let listed = project.sources.tree_cover.iter();
            if path.is_file() && listed.map(|f| &f.path).any(|p| *p == relative) {
                progress(&format!(
                    "the old {} and its entry in naves.toml stay",
                    relative.display()
                ));
            }
            return Ok(Vec::new());
        }
        write_cover(&path, &cover, bounds)?;
        progress(&format!("wrote {}", relative.display()));
    }
    list(project_dir, project, &relative, kept)?;
    Ok(vec![relative])
}

/// Adds the Hansen file to `sources.tree_cover`. A freshly written file replaces an entry of the same path where
/// it stands; a kept one leaves it as the user has it.
fn list(
    project_dir: &Path,
    project: &Project,
    relative: &Path,
    kept: bool,
) -> Result<(), FetchError> {
    let entry = TreeCoverFile {
        path: relative.to_path_buf(),
        attribution: HANSEN_CREDIT.to_string(),
        licence: "CC BY 4.0".to_string(),
        non_commercial: false,
        low_growth: false,
    };
    let mut project = project.clone();
    let files = &mut project.sources.tree_cover;
    match files.iter_mut().find(|f| f.path == relative) {
        Some(old) if kept || *old == entry => return Ok(()),
        Some(old) => *old = entry,
        None => files.push(entry),
    }
    project.save(project_dir)?;
    Ok(())
}

/// Whether the GeoTIFF at `path`, as [`write_cover`] wrote it, contains `window`. A file that cannot be read does
/// not.
pub(crate) fn covers(path: &Path, window: &GeoWindow) -> bool {
    let read = || -> Option<bool> {
        let mut decoder = Decoder::new(BufReader::new(File::open(path).ok()?)).ok()?;
        let (width, height) = decoder.dimensions().ok()?;
        let scale = decoder.get_tag_f64_vec(Tag::ModelPixelScaleTag).ok()?;
        let tie = decoder.get_tag_f64_vec(Tag::ModelTiepointTag).ok()?;
        let (&[x, y, ..], &[_, _, _, west, north, ..]) = (scale.as_slice(), tie.as_slice()) else {
            return None;
        };
        Some(
            west <= window.west
                && north >= window.north
                && west + x * f64::from(width) >= window.east
                && north - y * f64::from(height) <= window.south,
        )
    };
    read().unwrap_or(false)
}

/// Every 0 with no value of 1 to 100 within `reach_m` becomes 255. `pixel_m` is (east, north).
pub(crate) fn unmeasure_far_zeros(cover: &mut CoverMosaic, pixel_m: (f64, f64), reach_m: f64) {
    let (east, north) = pixel_m;
    let width = usize::try_from(cover.width).unwrap_or(0);
    if width == 0 || !(east > 0.0 && north > 0.0) {
        return;
    }
    // per pixel: columns to the nearest tree cover in the same row
    let mut near = vec![u32::MAX; cover.data.len()];
    for (row, distances) in cover.data.chunks(width).zip(near.chunks_mut(width)) {
        let pass = |order: &mut dyn Iterator<Item = (&u8, &mut u32)>| {
            let mut since = u32::MAX;
            for (&value, distance) in order {
                since = if (1..=100).contains(&value) {
                    0
                } else {
                    since.saturating_add(1)
                };
                *distance = (*distance).min(since);
            }
        };
        pass(&mut row.iter().zip(distances.iter_mut()));
        pass(&mut row.iter().zip(distances.iter_mut()).rev());
    }
    // for a row `dy` rows away: the most columns that are still within reach
    let spans: Vec<u32> = (0_u32..)
        .map(|dy| f64::from(dy) * north)
        .take_while(|&dy_m| dy_m <= reach_m)
        .take(cover.data.len() / width)
        .map(|dy_m| columns((reach_m * reach_m - dy_m * dy_m).sqrt() / east))
        .collect();
    for (at, value) in cover.data.iter_mut().enumerate() {
        if *value != 0 {
            continue;
        }
        let reached = spans.iter().enumerate().any(|(dy, &span)| {
            let rows = dy.saturating_mul(width);
            [at.checked_sub(rows), at.checked_add(rows)]
                .into_iter()
                .flatten()
                .any(|other| near.get(other).is_some_and(|&d| d <= span))
        });
        if !reached {
            *value = 255;
        }
    }
}

/// The whole columns in `span` (not negative), at most `u32::MAX - 1`, which is below "no tree in this row".
fn columns(span: f64) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the range of u32 before the cast"
    )]
    let span = span.clamp(0.0, f64::from(u32::MAX - 1)).floor() as u32;
    span
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of pixels of 100 m with tree cover in the first one only.
    fn row_after_reach(values: [u8; 14]) -> Vec<u8> {
        let mut cover = CoverMosaic {
            width: 14,
            height: 1,
            data: values.to_vec(),
        };
        unmeasure_far_zeros(&mut cover, (100.0, 100.0), 1000.0);
        cover.data
    }

    #[test]
    fn a_zero_900_m_from_trees_stays_and_1200_m_is_no_measurement() {
        let mut values = [0; 14];
        values[0] = 1;
        let data = row_after_reach(values);
        assert_eq!(data[9], 0, "900 m");
        assert_eq!(data[10], 0, "1000 m is within reach");
        assert_eq!(data[12], 255, "1200 m");
    }

    #[test]
    fn no_measurement_is_no_tree() {
        let mut values = [0; 14];
        values[0] = 255;
        assert_eq!(row_after_reach(values)[1], 255);
    }

    #[test]
    fn the_reach_is_a_circle_over_rows() {
        let mut data = vec![0; 20 * 20];
        data[0] = 50;
        let mut cover = CoverMosaic {
            width: 20,
            height: 20,
            data,
        };
        unmeasure_far_zeros(&mut cover, (100.0, 100.0), 1000.0);
        let at = |x: usize, y: usize| cover.data[y * 20 + x];
        assert_eq!(at(6, 8), 0, "1000 m");
        assert_eq!(at(8, 8), 255, "1131 m");
        assert_eq!(at(0, 10), 0);
        assert_eq!(at(0, 11), 255);
    }
}
