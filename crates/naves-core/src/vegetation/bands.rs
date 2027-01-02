// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Altitude bands: which trees grow at which real height (design 5.4).

use crate::climate::Climate;
use crate::fill::rng::{HashPrefix, hash_of};
use crate::heightmap::Heightmap;
use crate::project::{BandSetting, Project, Scale};
use crate::vegetation::measured::ASSUMED_BELT_REAL_M;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Two bands mix over this many metres of effective height, centred on the boundary (design 9.5). Every tree-line
/// profile uses it: the table of design 9.6 gives no other value.
pub const TRANSITION_M: f64 = 100.0;
/// The slope (real degrees) from which the aspect term has its full size.
const ASPECT_FULL_DEG: f64 = 25.0;
/// Wavelengths of the noise in real metres.
const LONG_WAVE_M: f64 = 400.0;
const SHORT_WAVE_M: f64 = 120.0;
/// The species of the small pines that stand in the dwarf-pine belt beside its bushes (the game has no *Pinus mugo*).
pub const DWARF_PINE_SPECIES: &str = "pinussylvestris";

/// Which species stand in a dense stand of the forest below the tree line (design 9.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandRule {
    /// The band's needleleaved trees, whatever the species.
    Conifers,
    /// The trees of this species prefix only (lower case).
    Species(&'static str),
}

/// The numbers of one tree-line profile (design 9.6): how the tree line wanders, thins out and ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileData {
    /// The tree line wanders up and down by at most this many metres (real) with the noise.
    pub wander_m: f64,
    /// Metres (real) that a slope facing the sun carries trees higher at full slope; negative where the shady
    /// (moist) slope carries them higher.
    pub aspect_m: f64,
    /// The forest thins out over this many metres below the tree line.
    pub thin_over_m: f64,
    /// The factor on the density at the tree line (the density falls to it).
    pub thin_floor: f64,
    /// No tree of size 3 stands within this many metres below the line that sizes follow.
    pub no_big_trees_m: f64,
    /// From this many metres below that line every tree of size 3 may stand; between it and
    /// [`ProfileData::no_big_trees_m`] the chance rises evenly from 0 to 1. Not above `no_big_trees_m` for a step.
    pub big_trees_full_m: f64,
    /// Only trees of size 1 stand within this many metres below that line.
    pub small_only_m: f64,
    /// The depth of the belt of bushes above the tree line in the default bands (real metres).
    pub belt_m: f64,
    /// The bush species prefixes and shares of the belt in the default bands.
    pub belt_bushes: &'static [(&'static str, f64)],
    /// The trees of the last tree band stand singly this many metres into the belt above it (the Kampfzone); 0
    /// for no trees in the belt.
    pub kampfzone_m: f64,
    /// The share (0 to 1) of the area, in the last [`ProfileData::thin_over_m`] below the line, that lies in dense
    /// stands.
    pub stand_share: f64,
    /// What stands in those stands.
    pub stand_rule: StandRule,
    /// Stands only grow on the slopes where the tree line lies lower (the shady side of a dry map).
    pub stands_on_shade_only: bool,
    /// The belt has closed thickets in the same stands (hedge spacing).
    pub belt_thickets: bool,
    /// The share (0 to 1) of the belt's ground that its patches cover.
    pub patch_cover: f64,
    /// The share of the plants of a patch that are small pines.
    pub small_pine_share: f64,
}

/// Which tree line a map has (design 9.6): the numbers of the alpine one are those of design 9.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeLineProfile {
    /// The Alps: tall forest, small sparse conifers, dwarf-pine belt, nothing. The temperate climate's.
    Alpine,
    /// Northern forest: birch and spruce thin out over a short distance, a sparse belt of dwarf birch and spruce
    /// bushes. The cold climate's.
    Boreal,
    /// Dry mountains: open pine woodland, scrub above, the moist (shady) slopes carry trees higher. The dry
    /// climate's.
    Dry,
}

impl TreeLineProfile {
    /// The profile that a climate has unless the project says otherwise.
    #[must_use]
    pub fn for_climate(climate: Climate) -> TreeLineProfile {
        match climate {
            Climate::Temperate => TreeLineProfile::Alpine,
            Climate::Cold => TreeLineProfile::Boreal,
            Climate::Dry => TreeLineProfile::Dry,
        }
    }

    /// The numbers of the profile.
    #[must_use]
    pub fn data(self) -> ProfileData {
        match self {
            TreeLineProfile::Alpine => ProfileData {
                wander_m: 60.0,
                aspect_m: 80.0,
                thin_over_m: 250.0,
                thin_floor: 0.3,
                no_big_trees_m: 250.0,
                big_trees_full_m: 800.0,
                small_only_m: 200.0,
                belt_m: 300.0,
                belt_bushes: &[("picea", 100.0)],
                kampfzone_m: 100.0,
                stand_share: 0.25,
                stand_rule: StandRule::Conifers,
                stands_on_shade_only: false,
                belt_thickets: true,
                patch_cover: 0.7,
                small_pine_share: 0.35,
            },
            TreeLineProfile::Boreal => ProfileData {
                wander_m: 60.0,
                aspect_m: 40.0,
                thin_over_m: 150.0,
                thin_floor: 0.3,
                no_big_trees_m: 150.0,
                big_trees_full_m: 150.0,
                small_only_m: 50.0,
                belt_m: 150.0,
                belt_bushes: &[("betula", 50.0), ("picea", 50.0)],
                kampfzone_m: 0.0,
                stand_share: 0.10,
                stand_rule: StandRule::Species("picea"),
                stands_on_shade_only: false,
                belt_thickets: false,
                patch_cover: 0.35,
                small_pine_share: 0.0,
            },
            TreeLineProfile::Dry => ProfileData {
                wander_m: 60.0,
                aspect_m: -80.0,
                thin_over_m: 300.0,
                thin_floor: 0.2,
                no_big_trees_m: 150.0,
                big_trees_full_m: 150.0,
                small_only_m: 50.0,
                belt_m: 200.0,
                // the band has no bushes: its belt takes the small models of its trees (design 9.5)
                belt_bushes: &[("pinus", 70.0), ("olea", 30.0)],
                kampfzone_m: 0.0,
                stand_share: 0.15,
                stand_rule: StandRule::Species("pinus"),
                stands_on_shade_only: true,
                belt_thickets: false,
                patch_cover: 0.4,
                small_pine_share: 0.0,
            },
        }
    }
}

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

/// The default bands of a climate (design 5.4), in ascending order of height, with the belt of bushes above the tree
/// line that the climate's own [`TreeLineProfile`] has.
#[must_use]
pub fn default_bands(climate: Climate) -> Vec<Band> {
    default_bands_for(climate, TreeLineProfile::for_climate(climate))
}

/// [`default_bands`] with the belt above the tree line of `profile` (its depth and bushes; design 9.6).
#[must_use]
pub fn default_bands_for(climate: Climate, profile: TreeLineProfile) -> Vec<Band> {
    let mut bands = match climate {
        Climate::Temperate => {
            // the tree line thins out by itself (design 9.5), so the band has the full density
            let mut tree_line = band(2000.0, 0.0, 1.0, &[("larix", 50.0), ("picea", 50.0)]);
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
    };
    // the belt above the last band: low bushes, no trees (the game has no Pinus mugo; design 9.5, 9.6)
    let data = profile.data();
    if let Some(top) = bands.last().map(|b| b.below_m)
        && data.belt_m > 0.0
    {
        let mut belt = band(top + data.belt_m, 0.0, 1.0, &[]);
        belt.bushes = own(data.belt_bushes);
        bands.push(belt);
    }
    bands
}

/// The bands of a project: its `[[vegetation.band]]` when it has any, else the defaults of its climate.
#[must_use]
pub fn project_bands(project: &Project) -> Vec<Band> {
    if project.vegetation.bands.is_empty() {
        return default_bands_for(project.climate, Wander::of(project).profile);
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

/// What the tree line depends on besides the place: the project's vegetation seed, the hemisphere and the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wander {
    /// `[vegetation] seed`.
    pub seed: u64,
    /// The map lies in the southern hemisphere (negative latitude), so that north-facing slopes carry trees higher.
    pub southern: bool,
    /// The numbers of the tree line (design 9.6).
    pub profile: TreeLineProfile,
}

impl Wander {
    /// The seed, hemisphere and profile of a project: the `tree_line_profile` of its `[vegetation]` section, else
    /// the profile of its climate.
    #[must_use]
    pub fn of(project: &Project) -> Wander {
        Wander {
            seed: project.vegetation.seed,
            southern: project.area.center_lat < 0.0,
            profile: project
                .vegetation
                .tree_line_profile
                .unwrap_or_else(|| TreeLineProfile::for_climate(project.climate)),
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
    /// Where `max_size` is 3: the chance that a tree of size 3 may stand, 0 to 1; else 0.
    pub big_chance: f64,
    /// Factor on the scale of a tree, 0.8 to 1.
    pub scale: f64,
}

impl TreeLine {
    /// The effect `distance_m` below the tree line of the alpine profile; see [`TreeLine::below_for`].
    #[must_use]
    pub fn below(distance_m: f64) -> TreeLine {
        TreeLine::below_for(TreeLineProfile::Alpine, distance_m)
    }

    /// The effect `distance_m` below the tree line of `profile`: none from [`ProfileData::thin_over_m`] down (250 m
    /// alpine), then a smooth fall to [`ProfileData::thin_floor`] of the density (0.3) and 0.8 of the scale at the
    /// line; no size 3 in the last [`ProfileData::no_big_trees_m`], size 1 in the last [`ProfileData::small_only_m`],
    /// and from there down to [`ProfileData::big_trees_full_m`] a rising chance of a size 3. A distance that is not
    /// above 0 (at or above the line) counts as 0, one that is not a number as far away.
    #[must_use]
    pub fn below_for(profile: TreeLineProfile, distance_m: f64) -> TreeLine {
        let data = profile.data();
        let d = if distance_m.is_nan() {
            f64::INFINITY
        } else {
            distance_m.max(0.0)
        };
        let u = (d / data.thin_over_m).min(1.0);
        let smooth = u * u * (3.0 - 2.0 * u);
        TreeLine {
            factor_density: data.thin_floor + (1.0 - data.thin_floor) * smooth,
            max_size: if d < data.small_only_m {
                1
            } else if d < data.no_big_trees_m {
                2
            } else {
                3
            },
            big_chance: if d < data.no_big_trees_m {
                0.0
            } else if data.big_trees_full_m > data.no_big_trees_m {
                ((d - data.no_big_trees_m) / (data.big_trees_full_m - data.no_big_trees_m)).min(1.0)
            } else {
                1.0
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

/// The line that the sizes of the trees follow (measured density design 10): the highest trees of the data where they
/// lie below the tree line of the bands, else that tree line; `None` without a band with trees.
#[must_use]
pub fn size_line_m(bands: &[Band], highest_trees_m: Option<f64>) -> Option<f64> {
    let line = tree_line_m(bands)?;
    Some(highest_trees_m.filter(|&h| h < line).unwrap_or(line))
}

/// The bands with the tree line at `line_m` and a belt of [`ASSUMED_BELT_REAL_M`] above it (measured density
/// design 5.5): bands with trees that begin at or above the line go, the last one left ends at it, and the belt above
/// it ends [`ASSUMED_BELT_REAL_M`] higher. The first band begins below every height, so it always stays. Unchanged
/// for a line that is no number and for bands without trees; no belt is made where there is none.
#[must_use]
pub fn with_tree_line(bands: &[Band], line_m: f64) -> Vec<Band> {
    let begins_below = |i: usize| {
        i.checked_sub(1)
            .and_then(|k| bands.get(k))
            .is_none_or(|under| under.below_m < line_m)
    };
    let kept = bands
        .iter()
        .enumerate()
        .rposition(|(i, b)| has_trees(b) && begins_below(i));
    let (Some(last), true) = (kept, line_m.is_finite()) else {
        return bands.to_vec();
    };
    let mut moved: Vec<Band> = bands.iter().take(last + 1).cloned().collect();
    if let Some(top) = moved.last_mut() {
        top.below_m = line_m;
    }
    // the belt above the old tree line
    let old_top = bands.iter().rposition(has_trees).unwrap_or(last);
    if let Some(belt) = bands.iter().skip(old_top + 1).find(|b| is_belt(b)) {
        moved.push(Band {
            below_m: line_m + ASSUMED_BELT_REAL_M,
            ..belt.clone()
        });
    }
    moved
}

/// The effect of the tree line of `profile` at an effective height; none when there is no tree band.
#[must_use]
pub fn tree_line_at(bands: &[Band], profile: TreeLineProfile, effective_m: f64) -> TreeLine {
    tree_line_m(bands).map_or_else(
        || TreeLine::below_for(profile, f64::INFINITY),
        |top| TreeLine::below_for(profile, top - effective_m),
    )
}

/// The lowest effective height at which band `i` can be picked: 50 m under the top of the band below it (the
/// transition); no limit for the first band.
fn picked_from(bands: &[Band], i: usize) -> f64 {
    i.checked_sub(1)
        .and_then(|k| bands.get(k))
        .map_or(f64::NEG_INFINITY, |under| {
            under.below_m - TRANSITION_M / 2.0
        })
}

/// Whether a tree may stand at an effective height: a band with trees can still be picked there (from 50 m under
/// the top of the band below it to 50 m over its own top; the transition), or it is in the lowest
/// [`ProfileData::kampfzone_m`] of a belt of bushes right above such a band.
#[must_use]
pub fn tree_may_grow_at(bands: &[Band], profile: TreeLineProfile, effective_m: f64) -> bool {
    if effective_m.is_nan() {
        return false;
    }
    let kampf_m = profile.data().kampfzone_m;
    bands.iter().enumerate().any(|(i, b)| {
        has_trees(b)
            && effective_m >= picked_from(bands, i)
            && (effective_m < b.below_m + TRANSITION_M / 2.0
                || (kampf_m > 0.0
                    && effective_m < b.below_m + kampf_m
                    && bands.get(i + 1).is_some_and(is_belt)))
    })
}

/// Whether a band that is a belt of bushes may hold a plant at an effective height: from 50 m under the top of the
/// band below it (the transition) up to 50 m over its own top.
#[must_use]
pub fn belt_may_hold_at(bands: &[Band], effective_m: f64) -> bool {
    bands.iter().enumerate().any(|(i, b)| {
        is_belt(b)
            && effective_m >= picked_from(bands, i)
            && effective_m < b.below_m + TRANSITION_M / 2.0
    })
}

/// Whether a band that is a belt of bushes may hold a plant somewhere between two effective heights: the range of
/// `lowest_m` to `highest_m` meets the range of [`belt_may_hold_at`] of a belt band. A range with a NaN end holds
/// nothing.
#[must_use]
pub fn belt_may_hold_between(bands: &[Band], lowest_m: f64, highest_m: f64) -> bool {
    bands.iter().enumerate().any(|(i, b)| {
        is_belt(b)
            && highest_m >= picked_from(bands, i)
            && lowest_m < b.below_m + TRANSITION_M / 2.0
    })
}

/// How far the effective height of a plant can lie from the real height of its place, up and down: the profile's
/// wander and the largest aspect term (see [`effective_height_m`]).
#[must_use]
pub fn effective_margin_m(profile: TreeLineProfile) -> f64 {
    let data = profile.data();
    data.wander_m + data.aspect_m.abs()
}

/// `v` rounded down, clamped to a range that fits in an `i32` (0 for NaN), and what the rounding took off.
fn cell_and_part(v: f64) -> (i32, f64) {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to a range that fits in an i32; NaN becomes 0"
    )]
    let whole = |v: f64| v.clamp(-1.0e9, 1.0e9) as i32;
    if v.abs() < 1.0e9 {
        // without a call of `floor`, which is a function of the C library on the baseline processor
        let towards_0 = whole(v);
        let i = if f64::from(towards_0) > v {
            towards_0 - 1
        } else {
            towards_0
        };
        return (i, v - f64::from(i));
    }
    (whole(v.floor()), v - v.floor())
}

/// The smooth value noise in 0..1 of a lattice with the given wavelength (map metres): the hash of the corners
/// is blended with the smoothstep, so that the result is a pure function of the seed, the lattice and the place.
pub(crate) fn value_noise(seed: u64, lattice: u32, at: (f64, f64), wavelength_m: f64) -> f64 {
    let wave = if wavelength_m > 0.0 {
        wavelength_m
    } else {
        1.0
    };
    let (gx, gy) = (at.0 / wave, at.1 / wave);
    let ((i, fx), (j, fy)) = (cell_and_part(gx), cell_and_part(gy));
    let prefix = HashPrefix::new(seed, &["tree_line"]);
    let corner = |di: i32, dj: i32| -> f64 {
        let h = prefix.hash((i.saturating_add(di), j.saturating_add(dj)), lattice);
        unit_of(h)
    };
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (smooth(fx), smooth(fy));
    let south = corner(0, 0) * (1.0 - sx) + corner(1, 0) * sx;
    let north = corner(0, 1) * (1.0 - sx) + corner(1, 1) * sx;
    south * (1.0 - sy) + north * sy
}

/// A hash as a number in 0..1.
pub(crate) fn unit_of(hash: u64) -> f64 {
    f64::from(u32::try_from(hash >> 32).unwrap_or(0)) / 4_294_967_296.0
}

pub(super) fn horizontal(scale: &Scale) -> f64 {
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

/// Whether a clump noise of `clump` ([`clump_noise`], or any other noise of one octave) is among the lowest `share` of
/// its values: in the thinning forest, the gaps that open first.
pub(super) fn in_deep_gap(clump: f64, share: f64) -> bool {
    static SORTED: OnceLock<Vec<f64>> = OnceLock::new();
    share > 0.0 && clump <= exceeded_by(&SORTED, one_octave, 1.0, 1.0 - share)
}

/// A noise of one octave, for the distribution of its values.
fn one_octave(seed: u64, h: f64, at: (f64, f64)) -> f64 {
    value_noise(seed, 5, at, 5.0 * h)
}

/// The wavelengths of the noise of the patches (real metres).
const PATCH_WAVES_M: (f64, f64) = (120.0, 40.0);

/// The noise of the patches of the dwarf-pine belt: 0 to 1, wavelengths 120 m and 40 m real.
fn patch_noise(seed: u64, h: f64, at: (f64, f64)) -> f64 {
    0.65 * value_noise(seed, 3, at, PATCH_WAVES_M.0 * h)
        + 0.35 * value_noise(seed, 4, at, PATCH_WAVES_M.1 * h)
}

/// The noise of the dense stands (design 9.6): its own lattices (lattices 6 and 7), wavelengths 150 m and 50 m real.
fn stand_noise(seed: u64, h: f64, at: (f64, f64)) -> f64 {
    0.65 * value_noise(seed, 6, at, 150.0 * h) + 0.35 * value_noise(seed, 7, at, 50.0 * h)
}

/// The noise of the density across the map (design 9.8): its own lattices (lattices 8 and 9), wavelengths 600 m and
/// 200 m real.
fn density_noise(seed: u64, h: f64, at: (f64, f64)) -> f64 {
    0.65 * value_noise(seed, 8, at, 600.0 * h) + 0.35 * value_noise(seed, 9, at, 200.0 * h)
}

/// The factor on the density of a forest at `at`, between `1 - variation` and 1 (design 9.8): 1 where the density
/// noise is high, `1 - variation` where it is low. The noise of two octaves keeps near its middle, so it is
/// stretched first, and the whole range is used. A pure function of the seed and the place; `variation` 0 gives 1
/// everywhere.
#[must_use]
pub fn density_variation_factor(seed: u64, scale: &Scale, variation: f64, at: (f64, f64)) -> f64 {
    let variation = variation.clamp(0.0, 1.0);
    if variation <= 0.0 {
        return 1.0;
    }
    let n = ((density_noise(seed, horizontal(scale), at) - 0.5) * 2.6 + 0.5).clamp(0.0, 1.0);
    1.0 - variation * (1.0 - n)
}

/// The most that the noise moves the forest's outline, in real metres, either way (design 9.9).
pub const EDGE_SHIFT_REAL_M: f64 = 6.0;

/// How far the noise of the forest edge moves the distance to the outline at `at`, in real metres, between
/// `-EDGE_SHIFT_REAL_M` and `EDGE_SHIFT_REAL_M` (design 9.9): two octaves of 45 m and 17 m real on lattices 32 and 33.
/// The noise of two octaves keeps near its middle, so it is stretched (like the density noise) and clamped, and the
/// whole range is used.
#[must_use]
pub fn edge_shift_real_m(seed: u64, scale: &Scale, at: (f64, f64)) -> f64 {
    let h = horizontal(scale);
    let n = 0.65 * value_noise(seed, 32, at, 45.0 * h) + 0.35 * value_noise(seed, 33, at, 17.0 * h);
    let n = ((n - 0.5) * 2.6 + 0.5).clamp(0.0, 1.0);
    (n - 0.5) * 2.0 * EDGE_SHIFT_REAL_M
}

/// The noise of the clumps of the hedge outside the forest (design 9.9): wavelengths 30 m and 12 m real, lattices 34
/// and 35.
fn edge_clump_noise(seed: u64, h: f64, at: (f64, f64)) -> f64 {
    0.65 * value_noise(seed, 34, at, 30.0 * h) + 0.35 * value_noise(seed, 35, at, 12.0 * h)
}

/// The share of the ground outside the forest that has no hedge bushes (the lower part of the clump noise).
const EDGE_GAP_SHARE: f64 = 0.4;

/// Whether `at` lies in a clump of the hedge outside the forest: not where the clump noise is in its lower 40 %.
#[must_use]
pub fn in_edge_clump(seed: u64, scale: &Scale, at: (f64, f64)) -> bool {
    static SORTED: OnceLock<Vec<f64>> = OnceLock::new();
    let h = horizontal(scale);
    edge_clump_noise(seed, h, at)
        > exceeded_by(&SORTED, edge_clump_noise, 6.0, 1.0 - EDGE_GAP_SHARE)
}

/// The value that a noise exceeds over the share `cover` of the area: the quantile of the noise over a grid of
/// 256 x 256 places (a fixed seed, a step of a fifth of the long wavelength, so about 50 long waves across).
fn exceeded_by(
    cache: &'static OnceLock<Vec<f64>>,
    noise: fn(u64, f64, (f64, f64)) -> f64,
    step_m: f64,
    cover: f64,
) -> f64 {
    if cover.is_nan() || cover <= 0.0 {
        return f64::INFINITY;
    }
    if cover >= 1.0 {
        return f64::NEG_INFINITY;
    }
    let sorted = cache.get_or_init(|| {
        let mut values = Vec::with_capacity(256 * 256);
        for i in 0..256_u32 {
            for j in 0..256_u32 {
                let at = (f64::from(i) * step_m, f64::from(j) * step_m);
                values.push(noise(0x5eed, 1.0, at));
            }
        }
        values.sort_by(f64::total_cmp);
        values
    });
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "an index into 65536 values, from a number clamped to 0..1"
    )]
    let at = (((1.0 - cover) * sorted.len() as f64).floor() as usize).min(sorted.len() - 1);
    sorted.get(at).copied().unwrap_or(f64::INFINITY)
}

/// Whether a place lies in a patch of the dwarf-pine belt: a thresholded noise of patches of about 20 to 80 m
/// (real) with open ground between them; the patches cover the share `cover` of the ground (design 9.6).
#[must_use]
pub fn in_dwarf_patch(seed: u64, scale: &Scale, cover: f64, at: (f64, f64)) -> bool {
    let h = horizontal(scale);
    patch_noise(seed, h, at) > patch_threshold(cover)
}

/// The value of the patch noise above which a place lies in a patch, so that the patches cover `cover` of the ground.
fn patch_threshold(cover: f64) -> f64 {
    static SORTED: OnceLock<Vec<f64>> = OnceLock::new();
    exceeded_by(&SORTED, patch_noise, 24.0, cover)
}

/// About how far `at`, a place inside a patch of [`in_dwarf_patch`], lies from the patch's edge, in real metres: the
/// noise's excess over the threshold divided by its slope at the place. An estimate, cheap and good near the edge;
/// infinite without an edge (a cover of 1) or where the noise is flat.
#[must_use]
pub fn dwarf_patch_depth_real_m(seed: u64, scale: &Scale, cover: f64, at: (f64, f64)) -> f64 {
    let h = horizontal(scale);
    let step = PATCH_SLOPE_STEP_REAL_M * h;
    let noise = |dx: f64, dy: f64| patch_noise(seed, h, (at.0 + dx, at.1 + dy));
    let slope = (noise(step, 0.0) - noise(-step, 0.0)).hypot(noise(0.0, step) - noise(0.0, -step))
        / (2.0 * PATCH_SLOPE_STEP_REAL_M);
    let above = noise(0.0, 0.0) - patch_threshold(cover);
    if above <= 0.0 {
        0.0
    } else if slope > 0.0 {
        above / slope
    } else {
        f64::INFINITY
    }
}

/// The half step of the slope of the patch noise, real metres.
const PATCH_SLOPE_STEP_REAL_M: f64 = 2.0;

/// Whether a place lies in a dense stand (design 9.6): a thresholded noise of stands of about 30 to 150 m (real)
/// across, which cover the share `share` of the ground.
#[must_use]
pub fn in_dense_stand(seed: u64, scale: &Scale, share: f64, at: (f64, f64)) -> bool {
    static SORTED: OnceLock<Vec<f64>> = OnceLock::new();
    let h = horizontal(scale);
    stand_noise(seed, h, at) > exceeded_by(&SORTED, stand_noise, 30.0, share)
}

/// A number in `0..1` that belongs to a map position and the project seed: the roll that picks one of two bands in
/// their transition. Every caller that asks about the same place gets the same number, so the share of a fill and
/// its choice of model agree on the band.
#[must_use]
pub fn position_roll(seed: u64, at: (f64, f64)) -> f64 {
    place_roll(seed, "band_roll", at)
}

/// [`position_roll`] for another purpose: the same place gets an independent number for every `what`.
pub(super) fn place_roll(seed: u64, what: &str, at: (f64, f64)) -> f64 {
    let fold = |v: f64| -> i32 {
        let bits = v.to_bits();
        let hi = u32::try_from(bits >> 32).unwrap_or(0);
        let lo = u32::try_from(bits & 0xffff_ffff).unwrap_or(0);
        i32::from_ne_bytes((hi ^ lo.rotate_left(7)).to_ne_bytes())
    };
    unit_of(hash_of(seed, &[what], (fold(at.0), fold(at.1)), 0))
}

/// How the ground around `at` faces: the cosine of the slope's direction towards the south (1 faces south, -1
/// north) and the slope's strength, 0 on flat ground to 1 from 25 degrees real. The gradient is taken over about
/// 15 m real either side (not one cell: a DEM is rough). `None` on flat ground.
fn facing_of(hm: &Heightmap, scale: &Scale, at: (f64, f64)) -> Option<(f64, f64)> {
    let height_scale = if scale.height > 0.0 {
        scale.height
    } else {
        1.0
    };
    let h = horizontal(scale);
    let d = (15.0 * h).max(f64::from(hm.cell_m));
    let height = |x: f64, y: f64| f64::from(hm.sample(x, y).height);
    let gx = (height(at.0 + d, at.1) - height(at.0 - d, at.1)) / (2.0 * d);
    let gy = (height(at.0, at.1 + d) - height(at.0, at.1 - d)) / (2.0 * d);
    let steep = gx.hypot(gy);
    if steep > 0.0 && steep.is_finite() {
        let slope_deg = (steep * h / height_scale).atan().to_degrees();
        // the ground rises to the north where the slope faces south
        Some((gy / steep, (slope_deg / ASPECT_FULL_DEG).clamp(0.0, 1.0)))
    } else {
        None
    }
}

/// Whether the slope at `at` faces away from the sun (north in the northern hemisphere, south in the southern) and
/// is steep enough to count: the shady, moist side that a dry map's stands grow on.
#[must_use]
pub fn faces_away_from_sun(hm: &Heightmap, scale: &Scale, southern: bool, at: (f64, f64)) -> bool {
    let sign = if southern { -1.0 } else { 1.0 };
    facing_of(hm, scale, at)
        .is_some_and(|(south, strength)| sign * south < -0.25 && strength >= 0.2)
}

/// The part of the noise in [`effective_height_m`], up to the profile's wander either way.
fn wander_noise_m(scale: &Scale, at: (f64, f64), wander: Wander) -> f64 {
    let h = horizontal(scale);
    let long = value_noise(wander.seed, 0, at, LONG_WAVE_M * h);
    let short = value_noise(wander.seed, 1, at, SHORT_WAVE_M * h);
    wander.profile.data().wander_m * (0.6 * (2.0 * long - 1.0) + 0.4 * (2.0 * short - 1.0))
}

/// The most that a [`value_noise`] of the wavelength `wave_m` differs between two places whose distances along the two
/// axes sum up to `apart_m`: the smoothstep between two corners of 0 to 1 rises by 1.5 a wavelength at most.
fn noise_change(wave_m: f64, apart_m: f64) -> f64 {
    1.5 * apart_m / wave_m
}

/// The least and the most of [`effective_height_m`] minus the real height of the place, at the places whose distances to
/// `at` along the two axes sum up to `apart_m` at most.
pub(super) fn effective_shift_around_m(
    scale: &Scale,
    at: (f64, f64),
    apart_m: f64,
    wander: Wander,
) -> (f64, f64) {
    let data = wander.profile.data();
    let h = horizontal(scale);
    let change = data.wander_m
        * 2.0
        * (0.6 * noise_change(LONG_WAVE_M * h, apart_m)
            + 0.4 * noise_change(SHORT_WAVE_M * h, apart_m));
    let noise = wander_noise_m(scale, at, wander);
    let reach = change + data.aspect_m.abs();
    (noise - reach, noise + reach)
}

/// Whether one of the places whose distances to `at` along the two axes sum up to `apart_m` at most can lie in a patch
/// ([`in_dwarf_patch`]) of a belt of this `cover` or less.
pub(super) fn dwarf_patch_around(
    seed: u64,
    scale: &Scale,
    cover: f64,
    at: (f64, f64),
    apart_m: f64,
) -> bool {
    let h = horizontal(scale);
    let change = 0.65 * noise_change(PATCH_WAVES_M.0 * h, apart_m)
        + 0.35 * noise_change(PATCH_WAVES_M.1 * h, apart_m);
    patch_noise(seed, h, at) + change > patch_threshold(cover)
}

/// The height at which a plant at `at` counts for the altitude bands: the real height, plus a smooth seeded noise
/// (two octaves of 400 m and 120 m real, up to the profile's wander, 60 m), plus up to the profile's aspect (80 m
/// alpine) on a slope that faces the sun and minus that on one that faces away, in proportion to the slope (full
/// from 25 degrees; none on flat ground). On a map of the southern hemisphere (`wander.southern`: the area's
/// latitude is negative) the signs of the aspect swap. A pure function of the seed, the ground around the place
/// and the place.
#[must_use]
pub fn effective_height_m(hm: &Heightmap, scale: &Scale, at: (f64, f64), wander: Wander) -> f64 {
    let data = wander.profile.data();
    let height_scale = if scale.height > 0.0 {
        scale.height
    } else {
        1.0
    };
    let real = f64::from(hm.sample(at.0, at.1).height) / height_scale;
    let noise = wander_noise_m(scale, at, wander);
    let aspect = facing_of(hm, scale, at).map_or(0.0, |(facing_south, strength)| {
        let sign = if wander.southern { -1.0 } else { 1.0 };
        data.aspect_m * sign * facing_south * strength
    });
    real + noise + aspect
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
