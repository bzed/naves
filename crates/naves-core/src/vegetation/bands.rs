// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Altitude bands: which trees grow at which real height (design 5.4).

use crate::climate::Climate;
use crate::fill::rng::hash_of;
use crate::heightmap::Heightmap;
use crate::project::{BandSetting, Project, Scale};

/// Two bands mix over this many metres of effective height, centred on the boundary (design 9.5).
pub const TRANSITION_M: f64 = 100.0;
/// The tree line wanders up and down by at most this many metres (real) with the noise.
pub const WANDER_M: f64 = 60.0;
/// A south-facing slope carries trees this many metres higher, a north-facing one lower (real metres).
pub const ASPECT_M: f64 = 80.0;
/// The slope (real degrees) from which the aspect term has its full size.
const ASPECT_FULL_DEG: f64 = 25.0;
/// The forest thins out over this many metres below the tree line.
pub const THIN_OVER_M: f64 = 250.0;
/// The trees of the last tree band stand singly this many metres into the belt above it (the Kampfzone).
pub const KAMPFZONE_M: f64 = 100.0;
/// Wavelengths of the noise in real metres.
const LONG_WAVE_M: f64 = 400.0;
const SHORT_WAVE_M: f64 = 120.0;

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
            // the tree line thins out by itself (design 9.5), so the band has the full density
            let mut tree_line = band(2000.0, 0.0, 1.0, &[("larix", 50.0), ("picea", 50.0)]);
            tree_line.bushes = own(&[("betula", 50.0), ("picea", 50.0)]);
            // the dwarf-pine belt: low conifer bushes (the game has no Pinus mugo), no trees
            let mut belt = band(2300.0, 0.0, 1.0, &[]);
            belt.bushes = own(&[("picea", 100.0)]);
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
                belt,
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

/// What the noise of the tree line depends on besides the place: the project's vegetation seed and the hemisphere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wander {
    /// `[vegetation] seed`.
    pub seed: u64,
    /// The map lies in the southern hemisphere (negative latitude), so that north-facing slopes carry trees higher.
    pub southern: bool,
}

impl Wander {
    /// The seed and hemisphere of a project.
    #[must_use]
    pub fn of(project: &Project) -> Wander {
        Wander {
            seed: project.vegetation.seed,
            southern: project.area.center_lat < 0.0,
        }
    }
}

/// How much the tree line has changed the plants at a height: the factor on the density of the forest, the largest
/// size class that still grows and the factor on the scale of a tree (design 9.5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeLine {
    /// Factor on the density of the band, 0.3 to 1.
    pub factor_density: f64,
    /// The largest size class (1 to 3) of a tree.
    pub max_size: u8,
    /// Factor on the scale of a tree, 0.8 to 1.
    pub scale: f64,
}

impl TreeLine {
    /// The effect `distance_m` below the tree line: none from 250 m down, then a smooth fall to 0.3 of the
    /// density and 0.8 of the scale at the line; no size 3 in the last 150 m, size 1 in the last 50 m. A distance
    /// that is not above 0 (at or above the line) counts as 0, one that is not a number as far away.
    #[must_use]
    pub fn below(distance_m: f64) -> TreeLine {
        let d = if distance_m.is_nan() {
            THIN_OVER_M
        } else {
            distance_m.max(0.0)
        };
        let u = (d / THIN_OVER_M).min(1.0);
        let smooth = u * u * (3.0 - 2.0 * u);
        TreeLine {
            factor_density: 0.3 + 0.7 * smooth,
            max_size: if d < 50.0 {
                1
            } else if d < 150.0 {
                2
            } else {
                3
            },
            scale: 0.8 + 0.2 * smooth,
        }
    }
}

/// Whether a band has a tree species with a share above 0.
#[must_use]
pub fn has_trees(band: &Band) -> bool {
    band.trees.iter().any(|(_, share)| *share > 0.0)
}

/// Whether a band is a belt of bushes: it has bushes and no trees (the dwarf-pine belt, design 9.5).
#[must_use]
pub fn is_belt(band: &Band) -> bool {
    !has_trees(band) && band.bushes.iter().any(|(_, share)| *share > 0.0)
}

/// The real height of the tree line: the top of the last band that has trees; `None` without such a band.
#[must_use]
pub fn tree_line_m(bands: &[Band]) -> Option<f64> {
    bands.iter().rev().find(|b| has_trees(b)).map(|b| b.below_m)
}

/// The effect of the tree line at an effective height; none when there is no tree band.
#[must_use]
pub fn tree_line_at(bands: &[Band], effective_m: f64) -> TreeLine {
    tree_line_m(bands).map_or_else(
        || TreeLine::below(THIN_OVER_M),
        |top| TreeLine::below(top - effective_m),
    )
}

/// Whether a tree may stand at an effective height: a band with trees can still be picked there (the transition
/// reaches 50 m over its top), or it is in the lowest [`KAMPFZONE_M`] of a belt of bushes right above such a band.
#[must_use]
pub fn tree_may_grow_at(bands: &[Band], effective_m: f64) -> bool {
    if effective_m.is_nan() {
        return false;
    }
    bands.iter().enumerate().any(|(i, b)| {
        has_trees(b)
            && (effective_m < b.below_m + TRANSITION_M / 2.0
                || (effective_m < b.below_m + KAMPFZONE_M && bands.get(i + 1).is_some_and(is_belt)))
    })
}

/// Whether a band that is a belt of bushes may hold a plant at an effective height: from 50 m under the top of the
/// band below it (the transition) up to 50 m over its own top.
#[must_use]
pub fn belt_may_hold_at(bands: &[Band], effective_m: f64) -> bool {
    bands.iter().enumerate().any(|(i, b)| {
        let from = i
            .checked_sub(1)
            .and_then(|k| bands.get(k))
            .map_or(f64::NEG_INFINITY, |under| {
                under.below_m - TRANSITION_M / 2.0
            });
        is_belt(b) && effective_m >= from && effective_m < b.below_m + TRANSITION_M / 2.0
    })
}

/// The smooth value noise in 0..1 of a lattice with the given wavelength (map metres): the hash of the corners
/// is blended with the smoothstep, so that the result is a pure function of the seed, the salt and the place.
fn value_noise(seed: u64, salt: u32, at: (f64, f64), wavelength_m: f64) -> f64 {
    let wave = if wavelength_m > 0.0 {
        wavelength_m
    } else {
        1.0
    };
    let (gx, gy) = (at.0 / wave, at.1 / wave);
    let (fx, fy) = (gx - gx.floor(), gy - gy.floor());
    let cell = |v: f64| -> i32 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "clamped to a range that fits in an i32; NaN becomes 0"
        )]
        let i = v.floor().clamp(-1.0e9, 1.0e9) as i32;
        i
    };
    let (i, j) = (cell(gx), cell(gy));
    let corner = |di: i32, dj: i32| -> f64 {
        let h = hash_of(
            seed,
            &["tree_line"],
            (i.saturating_add(di), j.saturating_add(dj)),
            salt,
        );
        unit_of(h)
    };
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (smooth(fx), smooth(fy));
    let south = corner(0, 0) * (1.0 - sx) + corner(1, 0) * sx;
    let north = corner(0, 1) * (1.0 - sx) + corner(1, 1) * sx;
    south * (1.0 - sy) + north * sy
}

/// A hash as a number in 0..1.
fn unit_of(hash: u64) -> f64 {
    f64::from(u32::try_from(hash >> 32).unwrap_or(0)) / 4_294_967_296.0
}

fn horizontal(scale: &Scale) -> f64 {
    if scale.horizontal > 0.0 {
        scale.horizontal
    } else {
        1.0
    }
}

/// The noise that decides where a gap in the thinning forest opens first: 0 to 1, with the short wavelength
/// (120 m real) and a lattice of its own (not the wander's).
#[must_use]
pub fn clump_noise(seed: u64, scale: &Scale, at: (f64, f64)) -> f64 {
    value_noise(seed, 5, at, SHORT_WAVE_M * horizontal(scale))
}

/// The density factor `factor` of the tree line at a place whose clump noise is `clump`: the same mean, but the
/// gaps open where the noise is low and the trees stay in clumps where it is high.
#[must_use]
pub fn clumped_factor(factor: f64, clump: f64) -> f64 {
    let n = ((clump - 0.5) * 1.5 + 0.5).clamp(0.0, 1.0);
    let room = factor.min(1.0 - factor).max(0.0);
    (factor + (n - 0.5) * 2.0 * room).clamp(0.0, 1.0)
}

/// Whether a place lies in a patch of the dwarf-pine belt: a thresholded noise of patches of about 20 to 80 m
/// (real) with open ground between them.
#[must_use]
pub fn in_dwarf_patch(seed: u64, scale: &Scale, at: (f64, f64)) -> bool {
    let h = horizontal(scale);
    let n = 0.65 * value_noise(seed, 3, at, 120.0 * h) + 0.35 * value_noise(seed, 4, at, 40.0 * h);
    n > 0.5
}

/// A number in `0..1` that belongs to a map position and the project seed: the roll that picks one of two bands in
/// their transition. Every caller that asks about the same place gets the same number, so the share of a fill and
/// its choice of model agree on the band.
#[must_use]
pub fn position_roll(seed: u64, at: (f64, f64)) -> f64 {
    let fold = |v: f64| -> i32 {
        let bits = v.to_bits();
        let hi = u32::try_from(bits >> 32).unwrap_or(0);
        let lo = u32::try_from(bits & 0xffff_ffff).unwrap_or(0);
        i32::from_ne_bytes((hi ^ lo.rotate_left(7)).to_ne_bytes())
    };
    unit_of(hash_of(seed, &["band_roll"], (fold(at.0), fold(at.1)), 0))
}

/// The height at which a plant at `at` counts for the altitude bands: the real height, plus a smooth seeded noise
/// (two octaves of 400 m and 120 m real, up to 60 m), plus up to 80 m on a south-facing slope and minus up to 80 m
/// on a north-facing one, in proportion to the slope (full from 25 degrees; none on flat ground). On a map of the
/// southern hemisphere (`southern`: the area's latitude is negative) the signs of the aspect swap. A pure function
/// of the seed, the ground around the place and the place.
#[must_use]
pub fn effective_height_m(
    hm: &Heightmap,
    scale: &Scale,
    at: (f64, f64),
    seed: u64,
    southern: bool,
) -> f64 {
    let height_scale = if scale.height > 0.0 {
        scale.height
    } else {
        1.0
    };
    let h = horizontal(scale);
    let real = f64::from(hm.sample(at.0, at.1).height) / height_scale;
    let long = value_noise(seed, 0, at, LONG_WAVE_M * h);
    let short = value_noise(seed, 1, at, SHORT_WAVE_M * h);
    let wander = WANDER_M * (0.6 * (2.0 * long - 1.0) + 0.4 * (2.0 * short - 1.0));
    // the gradient over about 15 m real either side (not one cell: a DEM is rough)
    let d = (15.0 * h).max(f64::from(hm.cell_m));
    let height = |x: f64, y: f64| f64::from(hm.sample(x, y).height);
    let gx = (height(at.0 + d, at.1) - height(at.0 - d, at.1)) / (2.0 * d);
    let gy = (height(at.0, at.1 + d) - height(at.0, at.1 - d)) / (2.0 * d);
    let steep = gx.hypot(gy);
    let aspect = if steep > 0.0 && steep.is_finite() {
        let slope_deg = (steep * h / height_scale).atan().to_degrees();
        let strength = (slope_deg / ASPECT_FULL_DEG).clamp(0.0, 1.0);
        // the ground rises to the north where the slope faces south
        let facing_south = gy / steep;
        let sign = if southern { -1.0 } else { 1.0 };
        ASPECT_M * sign * facing_south * strength
    } else {
        0.0
    };
    real + wander + aspect
}

/// The index of the band that a plant at an effective height belongs to: the band whose range holds it, except
/// within 50 m of a boundary, where the plant picks the band above with a probability that runs linearly from 0
/// to 1 over [`TRANSITION_M`] centred on the boundary (`roll` in `0..1` decides). `None` above the last band (and
/// for a height that is not a number).
#[must_use]
pub fn band_index_for(bands: &[Band], effective_m: f64, roll: f64) -> Option<usize> {
    if effective_m.is_nan() {
        return None;
    }
    let half = TRANSITION_M / 2.0;
    let own = bands.iter().position(|b| effective_m < b.below_m);
    if let Some(i) = own
        && let Some(b) = bands.get(i)
        && effective_m >= b.below_m - half
    {
        let upper = (effective_m - (b.below_m - half)) / TRANSITION_M;
        if roll < upper {
            return (i + 1 < bands.len()).then_some(i + 1);
        }
    }
    let below = match own {
        Some(i) => i.checked_sub(1),
        None => bands.len().checked_sub(1),
    };
    if let Some(k) = below
        && let Some(b) = bands.get(k)
        && effective_m < b.below_m + half
    {
        let upper = (effective_m - (b.below_m - half)) / TRANSITION_M;
        if roll >= upper {
            return Some(k);
        }
    }
    own
}

/// [`band_index_for`] as the band.
#[must_use]
pub fn band_for(bands: &[Band], effective_m: f64, roll: f64) -> Option<&Band> {
    band_index_for(bands, effective_m, roll).and_then(|i| bands.get(i))
}
