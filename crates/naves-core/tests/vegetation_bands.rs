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
use naves_core::project::Scale;
use naves_core::vegetation::bands::{
    Band, TreeLine, band_for, default_bands, effective_height_m, position_roll, tree_line_m,
    tree_may_grow_at,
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
            let eff = effective_height_m(&hm, &half_scale(), (x, y), 7, false);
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
    let sunny = effective_height_m(&south_facing, &scale, at, 3, false);
    let shady = effective_height_m(&north_facing, &scale, at, 3, false);
    assert!(
        sunny - shady > 150.0 && sunny - shady < 160.0 + 1e-6,
        "{sunny} against {shady}"
    );
    // a map of the southern hemisphere swaps the signs
    let sunny_south = effective_height_m(&south_facing, &scale, at, 3, true);
    let shady_south = effective_height_m(&north_facing, &scale, at, 3, true);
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
            3,
            false,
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
    assert_eq!(TreeLine::below(200.0).max_size, 3);
    assert_eq!(TreeLine::below(149.0).max_size, 2);
    assert_eq!(TreeLine::below(60.0).max_size, 2);
    assert_eq!(TreeLine::below(49.0).max_size, 1);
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
    assert!(tree_may_grow_at(&bands, 1500.0));
    assert!(tree_may_grow_at(&bands, 2040.0));
    assert!(tree_may_grow_at(&bands, 2099.0));
    assert!(!tree_may_grow_at(&bands, 2101.0));
    assert!(!tree_may_grow_at(&bands, 2500.0));
    assert!(!tree_may_grow_at(&bands, f64::NAN));
    // no tree band below, no tree: the Kampfzone belongs to the trees under it
    let only_bushes = vec![Band {
        below_m: 3000.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: Vec::new(),
        bushes: vec![("picea".to_owned(), 1.0)],
    }];
    assert!(!tree_may_grow_at(&only_bushes, 100.0));
}

#[test]
fn the_tree_line_is_a_pure_function_of_the_seed_and_the_place() {
    let hm = ramp(1900.0, 0.1, 0.2);
    let at = (333.3, 444.4);
    let a = effective_height_m(&hm, &half_scale(), at, 11, false);
    assert!((a - effective_height_m(&hm, &half_scale(), at, 11, false)).abs() < 1e-12);
    // another seed gives another noise at some places
    let differs = (0..40).any(|i| {
        let p = (20.0 * f64::from(i) + 5.0, 300.0);
        (effective_height_m(&hm, &half_scale(), p, 11, false)
            - effective_height_m(&hm, &half_scale(), p, 12, false))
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
        (effective_height_m(&hm, &half_scale(), far, 11, false)
            - effective_height_m(&changed, &half_scale(), far, 11, false))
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
