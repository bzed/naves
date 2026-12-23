// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tree line (design 9.5): the effective height, the transition between two bands, the thinning towards the
//! tree line and the dwarf-pine belt, as functions of a position.

#![expect(
    clippy::cast_precision_loss,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use naves_core::climate::Climate;
use naves_core::heightmap::Heightmap;
use naves_core::project::{Project, ProjectError, Scale};
use naves_core::vegetation::bands::{
    Band, TreeLine, TreeLineProfile, Wander, band_for, default_bands, effective_height_m,
    faces_away_from_sun, in_dense_stand, in_dwarf_patch, is_belt, position_roll, project_bands,
    tree_line_m, tree_may_grow_at, with_tree_line,
};

const SIZE: u32 = 256;
const CELL: f32 = 4.0;

/// A ground of 1024 m that is `base` at the south-west corner and rises `rise_x` towards the east and `rise_y`
/// towards the north per metre.
fn ramp(base: f32, rise_x: f32, rise_y: f32) -> Heightmap {
    let mut h = Vec::new();
    for row in 0..SIZE {
        for col in 0..SIZE {
            h.push(base + rise_x * col as f32 * CELL + rise_y * row as f32 * CELL);
        }
    }
    Heightmap {
        size: SIZE,
        cell_m: CELL,
        h,
    }
}

fn flat(height: f32) -> Heightmap {
    ramp(height, 0.0, 0.0)
}

fn half_scale() -> Scale {
    Scale {
        horizontal: 0.5,
        height: 1.0,
    }
}

fn one_to_one() -> Scale {
    Scale {
        horizontal: 1.0,
        height: 1.0,
    }
}

/// The tree line of the alpine profile for `seed`.
fn wander(seed: u64, southern: bool) -> Wander {
    Wander {
        seed,
        southern,
        profile: TreeLineProfile::Alpine,
    }
}

fn bands() -> Vec<Band> {
    default_bands(Climate::Temperate)
}

#[test]
fn the_boundary_of_a_band_is_not_one_contour() {
    // along a constant real height just below the 800 m boundary the band changes at several places
    let hm = flat(795.0);
    let bands = bands();
    let mut changes = 0;
    let (mut lowest, mut highest) = (f64::MAX, f64::MIN);
    let mut sides = [false, false];
    for row in 0..8 {
        let y = 60.0 + 120.0 * f64::from(row);
        let mut last = None;
        for i in 0..200 {
            let x = 5.0 * f64::from(i);
            let eff = effective_height_m(&hm, &half_scale(), (x, y), wander(7, false));
            lowest = lowest.min(eff);
            highest = highest.max(eff);
            let upper = band_for(&bands, eff, 0.5).map(|b| b.below_m) == Some(1400.0);
            sides[usize::from(upper)] = true;
            if last.is_some_and(|l| l != upper) {
                changes += 1;
            }
            last = Some(upper);
        }
    }
    assert!(changes >= 8, "the band changed {changes} times");
    assert_eq!(sides, [true, true]);
    assert!(
        highest - lowest > 60.0 && highest - lowest <= 120.0 + 1e-9,
        "the noise spans {lowest} to {highest}"
    );
}

#[test]
fn the_transition_mixes_both_bands_over_100_m() {
    let bands = bands();
    // the share of rolls that pick the band above the 800 m boundary
    let upper = |eff: f64, below: f64| -> f64 {
        let n = 1000;
        let picks = (0..n)
            .filter(|k| {
                let roll = (f64::from(*k) + 0.5) / f64::from(n);
                band_for(&bands, eff, roll).is_some_and(|b| b.below_m > below)
            })
            .count();
        picks as f64 / 1000.0
    };
    for (eff, expected) in [
        (700.0, 0.0),
        (749.0, 0.0),
        (775.0, 0.25),
        (800.0, 0.5),
        (825.0, 0.75),
        (851.0, 1.0),
        (900.0, 1.0),
    ] {
        let got = upper(eff, 800.0);
        assert!((got - expected).abs() < 0.01, "{eff} m: {got}");
    }
    // the last band ends the same way: the belt of the dwarf pines gives way to nothing
    let nothing = |eff: f64| {
        let n = 1000;
        let none = (0..n)
            .filter(|k| band_for(&bands, eff, (f64::from(*k) + 0.5) / f64::from(n)).is_none())
            .count();
        none as f64 / 1000.0
    };
    assert!(nothing(2200.0) < 0.001);
    assert!((nothing(2300.0) - 0.5).abs() < 0.01);
    assert!(nothing(2400.0) > 0.999);
    // a height that is not a number picks no band
    assert!(band_for(&bands, f64::NAN, 0.3).is_none());
}

#[test]
fn a_south_slope_carries_trees_higher() {
    // 30 degrees (real, at scale 1:1), the same height at the probe, the slope turned the other way
    let rise = 0.577;
    let south_facing = ramp(1500.0 - rise * 512.0, 0.0, rise);
    let north_facing = ramp(1500.0 + rise * 512.0, 0.0, -rise);
    let at = (512.0, 512.0);
    let scale = one_to_one();
    let sunny = effective_height_m(&south_facing, &scale, at, wander(3, false));
    let shady = effective_height_m(&north_facing, &scale, at, wander(3, false));
    assert!(
        sunny - shady > 150.0 && sunny - shady < 160.0 + 1e-6,
        "{sunny} against {shady}"
    );
    // a map of the southern hemisphere swaps the signs
    let sunny_south = effective_height_m(&south_facing, &scale, at, wander(3, true));
    let shady_south = effective_height_m(&north_facing, &scale, at, wander(3, true));
    assert!(
        shady_south - sunny_south > 150.0,
        "{shady_south} {sunny_south}"
    );
    // flat ground has no aspect: only the noise, of at most 60 m
    for i in 0..50 {
        let eff = effective_height_m(
            &flat(1500.0),
            &scale,
            (10.0 * f64::from(i), 300.0),
            wander(3, false),
        );
        assert!((eff - 1500.0).abs() <= 60.0 + 1e-6, "{eff}");
    }
}

#[test]
fn trees_get_smaller_and_sparser_towards_the_tree_line() {
    let far = TreeLine::below(300.0);
    assert!((far.factor_density - 1.0).abs() < 1e-12);
    assert_eq!(far.max_size, 3);
    assert!((far.scale - 1.0).abs() < 1e-12);
    let line = TreeLine::below(0.0);
    assert!((line.factor_density - 0.3).abs() < 1e-12);
    assert_eq!(line.max_size, 1);
    assert!((line.scale - 0.8).abs() < 1e-12);
    // smooth and never going back up
    let mut last = TreeLine::below(250.0);
    let mut d = 250.0;
    while d >= 0.0 {
        let now = TreeLine::below(d);
        assert!(now.factor_density <= last.factor_density + 1e-12, "{d}");
        assert!(now.scale <= last.scale + 1e-12, "{d}");
        assert!(now.max_size <= last.max_size, "{d}");
        assert!(
            (now.factor_density - last.factor_density).abs() < 0.03,
            "a step at {d}"
        );
        last = now;
        d -= 2.0;
    }
    // no size 3 in the last 150 m, size 1 preferred in the last 50 m
    // no size 3 in the last 250 m, only size 1 in the last 100 m
    assert_eq!(TreeLine::below(250.0).max_size, 3);
    assert_eq!(TreeLine::below(249.0).max_size, 2);
    assert_eq!(TreeLine::below(100.0).max_size, 2);
    assert_eq!(TreeLine::below(99.0).max_size, 1);
    // from 250 to 800 m below, the chance of a size 3 rises evenly from 0 to 1
    for (distance, chance) in [
        (100.0, 0.0),
        (250.0, 0.0),
        (525.0, 0.5),
        (800.0, 1.0),
        (2000.0, 1.0),
    ] {
        let got = TreeLine::below(distance).big_chance;
        assert!((got - chance).abs() < 1.0e-12, "{distance}: {got}");
    }
    // the other profiles keep their limits
    for profile in [TreeLineProfile::Boreal, TreeLineProfile::Dry] {
        let at = |d| TreeLine::below_for(profile, d);
        assert_eq!((at(150.0).max_size, at(149.0).max_size), (3, 2));
        assert_eq!((at(50.0).max_size, at(49.0).max_size), (2, 1));
        assert!((at(150.0).big_chance - 1.0).abs() < 1.0e-12 && at(149.0).big_chance <= 0.0);
    }
    // the line is the top of the last band that has trees; a height above it counts as at the line
    assert_eq!(tree_line_m(&bands()), Some(2000.0));
    assert_eq!(tree_line_m(&[]), None);
    assert!((TreeLine::below(-40.0).factor_density - 0.3).abs() < 1e-12);
}

#[test]
fn the_default_temperate_bands_end_in_a_belt_of_bushes() {
    let bands = bands();
    assert_eq!(bands.len(), 5);
    let belt = bands.last().unwrap();
    assert!((belt.below_m - 2300.0).abs() < 1e-9);
    assert_eq!(belt.trees.len(), 0);
    assert_eq!(belt.bushes.len(), 1);
    // a tree may stand where a band with trees can still be picked, and in the lowest 100 m of the belt
    assert!(tree_may_grow_at(&bands, TreeLineProfile::Alpine, 1500.0));
    assert!(tree_may_grow_at(&bands, TreeLineProfile::Alpine, 2040.0));
    assert!(tree_may_grow_at(&bands, TreeLineProfile::Alpine, 2099.0));
    assert!(!tree_may_grow_at(&bands, TreeLineProfile::Alpine, 2101.0));
    assert!(!tree_may_grow_at(&bands, TreeLineProfile::Alpine, 2500.0));
    assert!(!tree_may_grow_at(&bands, TreeLineProfile::Alpine, f64::NAN));
    // no tree band below, no tree: the Kampfzone belongs to the trees under it
    let only_bushes = vec![Band {
        below_m: 3000.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: Vec::new(),
        bushes: vec![("picea".to_owned(), 1.0)],
    }];
    assert!(!tree_may_grow_at(
        &only_bushes,
        TreeLineProfile::Alpine,
        100.0
    ));
}

#[test]
fn the_tree_line_is_a_pure_function_of_the_seed_and_the_place() {
    let hm = ramp(1900.0, 0.1, 0.2);
    let at = (333.3, 444.4);
    let a = effective_height_m(&hm, &half_scale(), at, wander(11, false));
    assert!((a - effective_height_m(&hm, &half_scale(), at, wander(11, false))).abs() < 1e-12);
    // another seed gives another noise at some places
    let differs = (0..40).any(|i| {
        let p = (20.0 * f64::from(i) + 5.0, 300.0);
        (effective_height_m(&hm, &half_scale(), p, wander(11, false))
            - effective_height_m(&hm, &half_scale(), p, wander(12, false)))
        .abs()
            > 1.0
    });
    assert!(differs);
    // the ground far away does not enter: change it, and the height here is the same
    let mut changed = hm.clone();
    for row in 0..40 {
        for col in 0..40 {
            changed.h[(row * SIZE + col) as usize] += 500.0;
        }
    }
    let far = (900.0, 900.0);
    assert!(
        (effective_height_m(&hm, &half_scale(), far, wander(11, false))
            - effective_height_m(&changed, &half_scale(), far, wander(11, false)))
        .abs()
            < 1e-12
    );
    // the roll of a place is in 0..1, the same on every call and not the same at every place
    let rolls: Vec<f64> = (0..200)
        .map(|i| position_roll(11, (f64::from(i) * 3.7, f64::from(i) * 1.3)))
        .collect();
    assert!(rolls.iter().all(|r| (0.0..1.0).contains(r)));
    assert!((position_roll(11, at) - position_roll(11, at)).abs() < 1e-12);
    let mean = rolls.iter().sum::<f64>() / 200.0;
    assert!((0.4..0.6).contains(&mean), "{mean}");
    assert!((position_roll(11, at) - position_roll(12, at)).abs() > 1e-9);
}

#[test]
fn each_climate_has_its_own_tree_line_profile() {
    assert_eq!(
        TreeLineProfile::for_climate(Climate::Temperate),
        TreeLineProfile::Alpine
    );
    assert_eq!(
        TreeLineProfile::for_climate(Climate::Cold),
        TreeLineProfile::Boreal
    );
    assert_eq!(
        TreeLineProfile::for_climate(Climate::Dry),
        TreeLineProfile::Dry
    );
    // the table of design 9.6
    let [alpine, boreal, dry] = [
        TreeLineProfile::Alpine,
        TreeLineProfile::Boreal,
        TreeLineProfile::Dry,
    ]
    .map(TreeLineProfile::data);
    assert!((alpine.aspect_m - 80.0).abs() < 1e-9 && (boreal.aspect_m - 40.0).abs() < 1e-9);
    assert!(
        (dry.aspect_m + 80.0).abs() < 1e-9,
        "the shady side is higher"
    );
    assert!((alpine.thin_over_m - 250.0).abs() < 1e-9);
    assert!((boreal.thin_over_m - 150.0).abs() < 1e-9);
    assert!((dry.thin_over_m - 300.0).abs() < 1e-9);
    assert!((dry.thin_floor - 0.2).abs() < 1e-9 && (alpine.thin_floor - 0.3).abs() < 1e-9);
    assert!((alpine.belt_m - 300.0).abs() < 1e-9);
    assert!((boreal.belt_m - 150.0).abs() < 1e-9);
    assert!((dry.belt_m - 200.0).abs() < 1e-9);
    assert!((alpine.stand_share - 0.25).abs() < 1e-9);
    assert!((boreal.stand_share - 0.10).abs() < 1e-9);
    assert!((dry.stand_share - 0.15).abs() < 1e-9);
    assert!(alpine.belt_thickets && !boreal.belt_thickets && !dry.belt_thickets);
    // the thinning of each: the same at 0 m and far away, the profile's own in between
    for profile in [
        TreeLineProfile::Alpine,
        TreeLineProfile::Boreal,
        TreeLineProfile::Dry,
    ] {
        let data = profile.data();
        let at_line = TreeLine::below_for(profile, 0.0);
        assert!((at_line.factor_density - data.thin_floor).abs() < 1e-12);
        assert!((at_line.scale - 0.8).abs() < 1e-12);
        assert_eq!(at_line.max_size, 1);
        let far = TreeLine::below_for(profile, data.thin_over_m + 1.0);
        assert!((far.factor_density - 1.0).abs() < 1e-12);
        assert_eq!(far.max_size, 3);
    }
    // the boreal forest thins over 150 m: 200 m below the line it is whole, 60 m below it is not
    assert!(
        (TreeLine::below_for(TreeLineProfile::Boreal, 200.0).factor_density - 1.0).abs() < 1e-12
    );
    assert!(TreeLine::below_for(TreeLineProfile::Boreal, 60.0).factor_density < 0.8);
    assert!(TreeLine::below_for(TreeLineProfile::Dry, 250.0).factor_density < 0.99);
    // the default bands of each climate end in the belt of its profile
    let top = |climate: Climate| -> (f64, f64) {
        let bands = default_bands(climate);
        let line = tree_line_m(&bands).unwrap();
        (line, bands.last().unwrap().below_m - line)
    };
    assert_eq!(top(Climate::Temperate), (2000.0, 300.0));
    assert_eq!(top(Climate::Cold), (1200.0, 150.0));
    assert_eq!(top(Climate::Dry), (1500.0, 200.0));
}

#[test]
fn a_dry_map_carries_trees_higher_on_north_slopes() {
    let rise = 0.577;
    let south_facing = ramp(1500.0 - rise * 512.0, 0.0, rise);
    let north_facing = ramp(1500.0 + rise * 512.0, 0.0, -rise);
    let at = (512.0, 512.0);
    let scale = one_to_one();
    let dry = |southern| Wander {
        seed: 3,
        southern,
        profile: TreeLineProfile::Dry,
    };
    let sunny = effective_height_m(&south_facing, &scale, at, dry(false));
    let shady = effective_height_m(&north_facing, &scale, at, dry(false));
    // up to 80 m the other way round than the alpine profile: 160 m between the two, less the noise
    assert!(shady - sunny > 100.0, "{shady} {sunny}");
    // in the southern hemisphere the sun is in the north
    let sunny_south = effective_height_m(&north_facing, &scale, at, dry(true));
    let shady_south = effective_height_m(&south_facing, &scale, at, dry(true));
    assert!(
        shady_south - sunny_south > 100.0,
        "{shady_south} {sunny_south}"
    );
    // the boreal aspect is 40 m: half the alpine difference, in the alpine direction
    let boreal = |hm: &Heightmap| {
        effective_height_m(
            hm,
            &scale,
            at,
            Wander {
                seed: 3,
                southern: false,
                profile: TreeLineProfile::Boreal,
            },
        )
    };
    let diff = boreal(&south_facing) - boreal(&north_facing);
    assert!((50.0..100.0).contains(&diff), "{diff}");
    // which slopes count as facing away from the sun
    assert!(faces_away_from_sun(&north_facing, &scale, false, at));
    assert!(!faces_away_from_sun(&south_facing, &scale, false, at));
    assert!(faces_away_from_sun(&south_facing, &scale, true, at));
    assert!(!faces_away_from_sun(&flat(1500.0), &scale, false, at));
}

#[test]
fn the_stand_and_patch_noise_cover_their_share() {
    let scale = half_scale();
    let share = |f: &dyn Fn((f64, f64)) -> bool| -> f64 {
        let mut hit = 0;
        let n = 120;
        for i in 0..n {
            for j in 0..n {
                if f((f64::from(i) * 23.0 + 3.0, f64::from(j) * 23.0 + 5.0)) {
                    hit += 1;
                }
            }
        }
        f64::from(hit) / f64::from(n * n)
    };
    for want in [0.10, 0.15, 0.25] {
        let got = share(&|at| in_dense_stand(17, &scale, want, at));
        assert!(
            (got - want).abs() < 0.04,
            "stands: wanted {want}, got {got}"
        );
    }
    for want in [0.35, 0.4, 0.7] {
        let got = share(&|at| in_dwarf_patch(17, &scale, want, at));
        assert!(
            (got - want).abs() < 0.05,
            "patches: wanted {want}, got {got}"
        );
    }
    assert!(!in_dense_stand(17, &scale, 0.0, (10.0, 10.0)));
    assert!(in_dense_stand(17, &scale, 1.0, (10.0, 10.0)));
    // the stand noise is its own: it does not follow the patches
    let both =
        share(&|at| in_dense_stand(17, &scale, 0.25, at) && in_dwarf_patch(17, &scale, 0.25, at));
    assert!(both < 0.15, "{both}");
}

#[test]
fn the_profile_can_be_set_in_the_project_file() {
    let base = Project::new("t", 47.585, 12.965, 2000.0);
    assert_eq!(base.vegetation.tree_line_profile, None);
    assert_eq!(Wander::of(&base).profile, TreeLineProfile::Alpine);
    let text = toml::to_string(&base).unwrap();
    assert!(!text.contains("tree_line_profile"), "{text}");
    let with = |value: &str| {
        let text = text.replace(
            "[vegetation]",
            &format!("[vegetation]\ntree_line_profile = \"{value}\""),
        );
        Project::parse(&text)
    };
    for (name, profile) in [
        ("alpine", TreeLineProfile::Alpine),
        ("boreal", TreeLineProfile::Boreal),
        ("dry", TreeLineProfile::Dry),
    ] {
        let p = with(name).unwrap();
        assert_eq!(p.vegetation.tree_line_profile, Some(profile));
        assert_eq!(Wander::of(&p).profile, profile);
        // it survives a round trip
        let again = Project::parse(&toml::to_string(&p).unwrap()).unwrap();
        assert_eq!(again.vegetation.tree_line_profile, Some(profile));
    }
    // the climate's default is used without it, and a profile overrides the climate's
    let mut cold = base.clone();
    cold.climate = Climate::Cold;
    assert_eq!(Wander::of(&cold).profile, TreeLineProfile::Boreal);
    cold.vegetation.tree_line_profile = Some(TreeLineProfile::Dry);
    assert_eq!(Wander::of(&cold).profile, TreeLineProfile::Dry);
    // the belt above the tree line takes the profile's depth
    let mut temperate = base;
    temperate.vegetation.tree_line_profile = Some(TreeLineProfile::Boreal);
    let bands = project_bands(&temperate);
    assert!((bands.last().unwrap().below_m - 2150.0).abs() < 1e-9);
    // an unknown profile is refused
    assert!(
        matches!(with("tundra"), Err(ProjectError::Parse(_))),
        "unknown name"
    );
}

#[test]
fn a_tree_does_not_grow_in_a_belt_between_two_tree_bands() {
    let tree_band = |below_m: f64| Band {
        below_m,
        broadleaved: 0.0,
        density: 1.0,
        trees: vec![("picea".to_owned(), 1.0)],
        bushes: Vec::new(),
    };
    let belt = Band {
        trees: Vec::new(),
        bushes: vec![("picea".to_owned(), 1.0)],
        ..tree_band(1000.0)
    };
    // trees to 500 m, a belt of bushes to 1000 m, trees again to 1500 m
    let bands = vec![tree_band(500.0), belt, tree_band(1500.0)];
    let alpine = TreeLineProfile::Alpine;
    assert!(tree_may_grow_at(&bands, alpine, 300.0));
    assert!(tree_may_grow_at(&bands, alpine, 540.0));
    // the upper band's own upper limit used to let a tree stand in the belt
    assert!(!tree_may_grow_at(&bands, alpine, 800.0));
    assert!(tree_may_grow_at(&bands, alpine, 1100.0));
}

#[test]
fn the_bands_end_at_the_new_line() {
    let defaults = default_bands(Climate::Temperate);
    let tops = |line: f64| -> Vec<f64> {
        with_tree_line(&defaults, line)
            .iter()
            .map(|b| b.below_m)
            .collect()
    };
    assert_eq!(tops(1700.0), [800.0, 1400.0, 1700.0, 1850.0]);
    assert_eq!(tops(2600.0), [800.0, 1400.0, 1800.0, 2600.0, 2750.0]);
    // exactly at the top of a band: the band above goes, none is left empty
    assert_eq!(tops(1400.0), [800.0, 1400.0, 1550.0]);
    // below the lowest band
    assert_eq!(tops(500.0), [500.0, 650.0]);
    assert_eq!(tops(f64::NAN), [800.0, 1400.0, 1800.0, 2000.0, 2300.0]);
    // the trees and bushes are those of the bands that stay, and the belt is still the belt
    let moved = with_tree_line(&defaults, 1700.0);
    assert_eq!(moved[2].trees, defaults[2].trees);
    assert!(is_belt(&moved[3]));
    assert_eq!(moved[3].bushes, defaults[4].bushes);
    assert_eq!(tree_line_m(&moved), Some(1700.0));
    // again on bands that are cut already
    assert_eq!(with_tree_line(&moved, 1700.0), moved);
}
