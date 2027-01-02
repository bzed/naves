// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves treecover fetch`: downloads measured tree cover for a project and lists it in `sources.tree_cover`.
//!
//! There are two sources: the Copernicus Tree Cover Density of 10 m for Europe (see [`eu`]), listed first, and the
//! worldwide Hansen Global Forest Change data (see [`hansen`]). Each writes a file of its own, in the format
//! `naves_core::treecover` reads: one 8-bit band in EPSG:4326, 0 to 100 percent of the ground under crowns, 255 no
//! measurement. All quirks of a source are resolved here; the build knows the file format only. Nothing in
//! `naves build` calls this module.

pub mod eu;
pub mod hansen;

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use naves_core::heightmap::MapGeo;
use naves_core::landcover::GeoWindow;
use naves_core::project::{Project, TreeCoverFile};
use tiff::ColorType;
use tiff::decoder::Decoder;
use tiff::tags::{SampleFormat, Tag};

use crate::dem_fetch::{MARGIN_M, fetch_window};
use crate::geotiff_write::{CoverMosaic, write_cover};
use crate::imagery_fetch::FetchError;
pub use eu::EU_BASE;
pub use hansen::{HANSEN_BASE, TileShape, hansen_tiles, hansen_url};

/// The folder inside the project the files go to.
pub const TREECOVER_DIR: &str = "treecover";
/// The file of the EU source.
const EU_FILE: &str = "eu_tcd_2018.tif";
/// The credit the Copernicus data policy asks for, with the changes noted.
const EU_CREDIT: &str = "Generated using European Union's Copernicus Land Monitoring Service information, \
                         https://doi.org/10.2909/486f77da-d605-423e-93a9-680760ab6791; © European Union, \
                         Copernicus Land Monitoring Service 2018, European Environment Agency (EEA); changed by Náves";
const EU_LICENCE: &str = "Copernicus Land Monitoring Service data policy: full, open and free access \
                          (https://land.copernicus.eu/en/data-policy)";
/// The file of the Hansen source.
const HANSEN_FILE: &str = "hansen_gfc_v1.13.tif";
/// The credit the Hansen source asks for, with the changes noted as CC BY 4.0 demands.
const HANSEN_CREDIT: &str = "Hansen/UMD/Google/USGS/NASA, Global Forest Change v1.13, \
                             https://glad.earthengine.app/view/global-forest-change; changed by Náves";
/// A 0 counts as a measurement only if there is tree cover within this many real metres.
const REACH_M: f64 = 1000.0;
/// Real metres per degree of latitude.
const METRES_PER_DEGREE: f64 = 111_319.49;
/// Largest side of a file in pixels, the limit of the reader of the files.
const MAX_SIDE: u32 = 16_000;

/// A source of tree cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Copernicus HRL Tree Cover Density 2018, the area of the EEA, 10 m.
    Eu,
    /// Hansen Global Forest Change, worldwide, 30 m.
    Hansen,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Eu => "EU",
            Source::Hansen => "Hansen",
        }
    }

    /// The entry of the file of this source in `sources.tree_cover`.
    fn entry(self) -> TreeCoverFile {
        let (file, attribution, licence) = match self {
            Source::Eu => (EU_FILE, EU_CREDIT, EU_LICENCE),
            Source::Hansen => (HANSEN_FILE, HANSEN_CREDIT, "CC BY 4.0"),
        };
        TreeCoverFile {
            // always a slash: a project written on Windows must still find its files on Linux
            path: PathBuf::from(format!("{TREECOVER_DIR}/{file}")),
            attribution: attribution.to_string(),
            licence: licence.to_string(),
            non_commercial: false,
            low_growth: self == Source::Eu,
        }
    }
}

/// Where the sources live.
#[derive(Debug, Clone, Copy)]
pub struct Endpoints<'a> {
    /// The base address of the EU's image service.
    pub eu: &'a str,
    /// The base address of the Hansen tiles.
    pub hansen: &'a str,
}

impl Default for Endpoints<'static> {
    fn default() -> Self {
        Endpoints {
            eu: EU_BASE,
            hansen: HANSEN_BASE,
        }
    }
}

/// What to fetch.
#[derive(Debug, Clone, Copy, Default)]
pub struct TreeCoverRequest {
    /// Only this source; `None` for both, the EU first.
    pub source: Option<Source>,
    /// Fetch again what is already there.
    pub refresh: bool,
}

/// Fetches the tree cover of the map's window into the project's `treecover` folder, one file per source, and
/// lists the files in `sources.tree_cover` of `naves.toml`: an entry with the same path is replaced where it
/// stands, a new Hansen entry is added at the end, and a new EU entry before the Hansen one. A file that is there
/// and covers the window is kept unless `request.refresh`. Where a source measures nothing in the whole window, it
/// writes no file; the EU is asked only for maps that touch its area. `naves.toml` is saved once, at the end, and
/// only if the list changed; it is read again then, so that a change made during the download stays.
/// `progress` gets short lines; it is only called from the calling thread. Returns the
/// paths of the files (relative, `/`-separated), the EU's first.
///
/// A default run (no source asked for) whose EU source fails goes on with the Hansen data, which covers the world,
/// and says so in one `warning:` line with the way to the EU data; a file the EU wrote earlier stays and stays
/// listed. An explicit source never takes the other one: it ends with its error.
///
/// # Errors
///
/// [`FetchError`] if the project cannot be projected or saved, or a source fails: the window is too large or covers
/// no tile, a request fails, an answer cannot be used, or a file cannot be written. The message names the source;
/// when both sources of a default run failed, it names both. Files already written stay, and `naves.toml` is not
/// changed.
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
    let window = fetch_window(project)?;
    let wide = MapGeo::new(project)?.window((MARGIN_M + REACH_M) * project.scale.horizontal)?;
    let sources = match request.source {
        None => vec![Source::Eu, Source::Hansen],
        Some(source) => vec![source],
    };
    // the files to list, and whether each was kept as it was
    let mut found = Vec::new();
    // the failure of the EU source in a default run, which the Hansen data stands in for
    let mut eu_failed = None;
    for source in sources {
        let relative = source.entry().path;
        let path = project_dir.join(&relative);
        let name = source.name();
        if !request.refresh && covers(&path, &window) {
            progress(&format!(
                "{name}: already there and covers the map, not fetched again"
            ));
            found.push((source, true));
            continue;
        }
        if source == Source::Eu && !eu::touches(&wide) {
            progress("EU: the map is outside the area of the EU data, not asked");
        } else {
            match fetch_source(source, &path, project, endpoints, &wide, shape, progress) {
                Ok(true) => {
                    progress(&format!("wrote {}", relative.display()));
                    found.push((source, false));
                    continue;
                }
                Ok(false) => progress(&format!(
                    "{name}: no measurement anywhere in the window, no file written"
                )),
                // a default run goes on with Hansen, which covers the world; an explicit source ends with its error
                Err(error) if stands_in(request.source, source, &error) => {
                    progress(&warning_line(&error));
                    eu_failed = Some(error);
                }
                Err(error) => {
                    if let Some(eu) = eu_failed {
                        return Err(both_failed(&eu, &error));
                    }
                    return Err(failed(source, &wide, error));
                }
            }
        }
        let listed = project.sources.tree_cover.iter();
        if path.is_file() && listed.map(|f| &f.path).any(|p| *p == relative) {
            progress(&format!(
                "the old {} and its entry in naves.toml stay",
                relative.display()
            ));
        }
    }
    list(project_dir, &found)?;
    Ok(found
        .into_iter()
        .map(|(source, _)| source.entry().path)
        .collect())
}

/// Fetches the window `wide` from `source` and writes it to `path`; `false`, and no file, if nothing is measured.
fn fetch_source(
    source: Source,
    path: &Path,
    project: &Project,
    endpoints: &Endpoints<'_>,
    wide: &GeoWindow,
    shape: TileShape,
    progress: &dyn Fn(&str),
) -> Result<bool, FetchError> {
    let lat = project.area.center_lat;
    let (cover, bounds, pixel_m) = match source {
        Source::Eu => {
            let (cover, bounds) = eu::fetch_cover(endpoints.eu, wide, lat, progress)?;
            (cover, bounds, (eu::PIXEL_M, eu::PIXEL_M))
        }
        Source::Hansen => {
            let (cover, bounds) = hansen::fetch_cover(endpoints.hansen, wide, shape, progress)?;
            let pixel = (bounds.north - bounds.south) / f64::from(cover.height);
            let north_m = pixel * METRES_PER_DEGREE;
            (cover, bounds, (north_m * lat.to_radians().cos(), north_m))
        }
    };
    write_measured(path, cover, bounds, pixel_m)
}

/// Writes `cover`, of pixels of `pixel_m` (east, north) real metres, to `path` with its far zeros as no
/// measurement; `false`, and no file, if nothing is measured.
fn write_measured(
    path: &Path,
    mut cover: CoverMosaic,
    bounds: GeoWindow,
    pixel_m: (f64, f64),
) -> Result<bool, FetchError> {
    unmeasure_far_zeros(&mut cover, pixel_m, REACH_M);
    if cover.data.iter().all(|&v| v > 100) {
        return Ok(false);
    }
    write_cover(path, &cover, bounds)?;
    Ok(true)
}

/// Whether the other source stands in for the error of `source`: only for the EU, only in a default run (the Hansen
/// data covers the world), and never for a file that cannot be written, which is not the source's fault.
fn stands_in(requested: Option<Source>, source: Source, error: &FetchError) -> bool {
    requested.is_none() && source == Source::Eu && reason(error).is_some()
}

/// The reason within `error`, without the name the message begins with; `None` for a file that cannot be written.
fn reason(error: &FetchError) -> Option<String> {
    match error {
        FetchError::Io { .. } => None,
        FetchError::Service { why, .. } => Some(why.clone()),
        other => Some(other.to_string()),
    }
}

/// The error of a source that failed, with the way around it. A file that cannot be written is not the source's
/// fault and is left as it is.
fn failed(source: Source, window: &GeoWindow, error: FetchError) -> FetchError {
    let Some(why) = reason(&error) else {
        return error;
    };
    let other = match source {
        Source::Eu => Some(("hansen", "Hansen")),
        Source::Hansen => eu::touches(window).then_some(("eu", "EU")),
    };
    let hint = other.map_or_else(String::new, |(option, name)| {
        format!("; `naves treecover fetch --source {option}` fetches the {name} data only")
    });
    FetchError::Other(format!("the {} source failed: {why}{hint}", source.name()))
}

/// The warning of a default run whose EU source failed: what failed, what the map takes instead, and how to get
/// the EU data once its service answers again.
fn warning_line(error: &FetchError) -> String {
    let why = reason(error).unwrap_or_else(|| error.to_string());
    format!(
        "warning: the EU source failed: {why}; the map takes the Hansen data instead, and `naves treecover fetch \
         --source eu` fetches the EU data when its service answers again"
    )
}

/// The error of a default run whose EU source failed first and the Hansen one after it: it names both and their
/// reasons, since neither source gave anything.
fn both_failed(eu: &FetchError, hansen: &FetchError) -> FetchError {
    let why = |error: &FetchError| reason(error).unwrap_or_else(|| error.to_string());
    FetchError::Other(format!(
        "the EU source failed: {}; the Hansen source failed: {}; try again later, or ask for one source alone with \
         `naves treecover fetch --source eu` or `--source hansen`",
        why(eu),
        why(hansen)
    ))
}

/// Adds the files to `sources.tree_cover`. A freshly written file replaces an entry of the same path where it
/// stands; a kept one leaves it as the user has it. A new EU entry goes before a listed Hansen file. The project is
/// read again here: it may have been changed while the files were downloaded.
fn list(project_dir: &Path, found: &[(Source, bool)]) -> Result<(), FetchError> {
    let project = Project::load(project_dir)?;
    let mut changed = project.clone();
    let files = &mut changed.sources.tree_cover;
    for &(source, kept) in found {
        let entry = source.entry();
        match files.iter_mut().find(|f| f.path == entry.path) {
            Some(old) if !kept => *old = entry,
            Some(_) => {}
            None => {
                let hansen = Source::Hansen.entry().path;
                let before = (source == Source::Eu)
                    .then(|| files.iter().position(|f| f.path == hansen))
                    .flatten();
                files.insert(before.unwrap_or(files.len()), entry);
            }
        }
    }
    if *files != project.sources.tree_cover {
        changed.save(project_dir)?;
    }
    Ok(())
}

/// Whether the image of `decoder` is one band of unsigned 8-bit values.
fn is_gray8<R: std::io::Read + std::io::Seek>(
    decoder: &mut Decoder<R>,
) -> Result<bool, tiff::TiffError> {
    let format = decoder.find_tag_unsigned_vec::<u16>(Tag::SampleFormat)?;
    let unsigned = format.is_none_or(|f| f == [SampleFormat::Uint.to_u16()]);
    Ok(decoder.colortype()? == ColorType::Gray(8) && unsigned)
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
