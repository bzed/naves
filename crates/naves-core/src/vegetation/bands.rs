// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Altitude bands: which trees grow at which real height (design 5.4).

use crate::climate::Climate;
use crate::project::{BandSetting, Project};

/// The trees of one altitude band.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    /// The band reaches up to this real height in metres; the next band starts there.
    pub below_m: f64,
    /// The share of broadleaved trees, 0 to 1.
    pub broadleaved: f64,
    /// Factor on the density of the forest, 0 to 1.
    pub density: f64,
    /// Tree species prefixes and their shares. A prefix matches the start of a tag's `species`, without case.
    pub trees: Vec<(String, f64)>,
    /// Bush species prefixes and their shares (the bush models of size class 1 are meant).
    pub bushes: Vec<(String, f64)>,
}

fn band(below_m: f64, broadleaved: f64, density: f64, trees: &[(&str, f64)]) -> Band {
    Band {
        below_m,
        broadleaved,
        density,
        trees: own(trees),
        bushes: Vec::new(),
    }
}

fn own(list: &[(&str, f64)]) -> Vec<(String, f64)> {
    list.iter().map(|&(n, s)| (n.to_owned(), s)).collect()
}

/// The default bands of a climate (design 5.4), in ascending order of height.
#[must_use]
pub fn default_bands(climate: Climate) -> Vec<Band> {
    match climate {
        Climate::Temperate => {
            let mut tree_line = band(2000.0, 0.0, 0.3, &[("larix", 50.0), ("picea", 50.0)]);
            tree_line.bushes = own(&[("betula", 50.0), ("picea", 50.0)]);
            vec![
                band(
                    800.0,
                    0.6,
                    1.0,
                    &[
                        ("fagus", 25.0),
                        ("quercus", 12.0),
                        ("fraxinus", 8.0),
                        ("acer", 8.0),
                        ("betula", 7.0),
                        ("picea", 30.0),
                        ("pinus", 10.0),
                    ],
                ),
                band(
                    1400.0,
                    0.35,
                    1.0,
                    &[
                        ("picea", 50.0),
                        ("fagus", 35.0),
                        ("larix", 10.0),
                        ("acer", 5.0),
                    ],
                ),
                band(1800.0, 0.0, 1.0, &[("picea", 70.0), ("larix", 30.0)]),
                tree_line,
            ]
        }
        Climate::Cold => vec![band(1200.0, 0.5, 1.0, &[("betula", 50.0), ("picea", 50.0)])],
        Climate::Dry => vec![band(1500.0, 0.3, 1.0, &[("pinus", 70.0), ("olea", 30.0)])],
    }
}

/// The bands of a project: its `[[vegetation.band]]` when it has any, else the defaults of its climate.
#[must_use]
pub fn project_bands(project: &Project) -> Vec<Band> {
    if project.vegetation.bands.is_empty() {
        return default_bands(project.climate);
    }
    project.vegetation.bands.iter().map(from_setting).collect()
}

fn from_setting(s: &BandSetting) -> Band {
    // BTreeMap order: sorted by species, so the same file gives the same band
    let list = |m: &std::collections::BTreeMap<String, f64>| {
        m.iter().map(|(n, v)| (n.clone(), *v)).collect()
    };
    Band {
        below_m: s.below_m,
        broadleaved: s.broadleaved,
        density: s.density,
        trees: list(&s.trees),
        bushes: list(&s.bushes),
    }
}

/// The band that a real height (metres) falls into: the first whose `below_m` is above it; `None` above the last
/// band (no trees) and for a height that is not a number.
#[must_use]
pub fn band_at(bands: &[Band], real_height_m: f64) -> Option<&Band> {
    if real_height_m.is_nan() {
        return None;
    }
    bands.iter().find(|b| real_height_m < b.below_m)
}

/// The real height in metres of a map position: the height of the terrain there divided by the height scale (a scale
/// that is not above 0 counts as 1).
#[must_use]
pub fn real_height_m(hm: &crate::heightmap::Heightmap, height_scale: f64, at: (f64, f64)) -> f64 {
    f64::from(hm.sample(at.0, at.1).height)
        / if height_scale > 0.0 {
            height_scale
        } else {
            1.0
        }
}
