// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the default altitude bands hold: they are Europe's (measured density design 10), and the warnings of a map
//! that they do not fit.

use crate::heightmap::Heightmap;
use crate::project::Project;
use crate::vegetation::bands::{project_bands, tree_line_m};

/// A very rough outline of Europe as `(longitude, latitude)`, with the British Isles, Iceland, the north side of the
/// Caucasus and up to the Urals. The corners are hundreds of kilometres apart and it is only meant to tell a map in
/// Europe from one that clearly is not: coasts are given room into the sea, a strip of North Africa or of Turkey near
/// the line may fall on either side (the Aegean islands and both sides of the Bosporus are inside), and Svalbard,
/// Madeira, the Azores, the Canaries and Cyprus are left out.
const EUROPE: [(f64, f64); 27] = [
    (-11.0, 36.0),
    (-2.0, 35.8),
    (3.0, 37.6),
    (11.0, 37.5),
    (12.0, 35.5),
    (24.0, 34.5),
    (28.6, 35.8),
    (28.5, 36.6),
    (27.3, 37.7),
    (26.8, 39.2),
    (26.6, 40.0),
    (29.5, 40.7),
    (29.6, 41.4),
    (31.0, 42.5),
    (37.0, 44.0),
    (42.0, 43.0),
    (49.0, 42.0),
    (50.0, 46.0),
    (56.0, 48.0),
    (60.0, 51.0),
    (60.0, 60.0),
    (68.0, 69.0),
    (30.0, 72.0),
    (-12.0, 70.0),
    (-26.0, 66.5),
    (-25.0, 63.0),
    (-12.0, 52.0),
];

/// Whether the place lies inside the rough outline of Europe; no for a position that is no number.
#[must_use]
pub fn in_europe(lat: f64, lon: f64) -> bool {
    let mut inside = false;
    for (a, b) in EUROPE.iter().zip(EUROPE.iter().cycle().skip(1)) {
        if (a.1 > lat) != (b.1 > lat) && lon < (b.0 - a.0) * (lat - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    inside && lat.is_finite() && lon.is_finite()
}

/// The warnings of the vegetation stage about a map that the default bands do not fit: one outside Europe that uses
/// them, and one with no ground below the tree line of the bands and no tree cover file, where little or no forest
/// grows (the line of a place moves with its aspect and the noise, so that a slope just above it can carry trees).
#[must_use]
pub fn map_warnings(project: &Project, hm: &Heightmap) -> Vec<String> {
    let mut warnings = Vec::new();
    if project.vegetation.bands.is_empty()
        && !in_europe(project.area.center_lat, project.area.center_lon)
    {
        warnings.push(
            "the map's centre lies outside Europe, and the default altitude bands are Europe's: their species and \
             heights are used; [[vegetation.band]] in naves.toml sets others"
                .to_owned(),
        );
    }
    let height_scale = if project.scale.height > 0.0 {
        project.scale.height
    } else {
        1.0
    };
    // (a height that is no number is never the lowest)
    let lowest = hm.h.iter().copied().fold(f32::INFINITY, f32::min);
    if project.sources.tree_cover.is_empty()
        && lowest.is_finite()
        && let Some(line) = tree_line_m(&project_bands(project))
        && f64::from(lowest) / height_scale >= line
    {
        let remedy = if project.vegetation.bands.is_empty() {
            "with measured tree cover the tree line can move up: `naves treecover fetch` gets it"
        } else {
            "higher [[vegetation.band]] in naves.toml put the forest there"
        };
        warnings.push(format!(
            "the whole map lies above the tree line ({line} m), so little or no forest grows; {remedy}"
        ));
    }
    warnings
}
