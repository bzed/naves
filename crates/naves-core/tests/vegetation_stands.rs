// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The character of a forest stand (design 9.9): size, species, age and closeness as functions of seed and place.

#![expect(
    clippy::cast_precision_loss,
    reason = "test helper code; the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::climate::Climate;
use naves_core::project::Scale;
use naves_core::vegetation::bands::default_bands;
use naves_core::vegetation::forest::Wood;
use naves_core::vegetation::stands::{Age, CLOSEST, LOOSEST, Stand, stand_at};

const SEED: u64 = 20_261_221;

fn scale(h: f64) -> Scale {
    Scale {
        horizontal: h,
        height: 1.0,
    }
}

fn big_wood(h: f64) -> Wood {
    // 4 km2 real, in map square metres
    Wood {
        first_cell: (3, 4),
        area_m2: 4.0e6 * h * h,
    }
}

/// The areas (real ha) of the stands whose samples do not touch the border of a 3 km square sampled every 25 m real.
fn stand_areas(h: f64) -> Vec<f64> {
    let n = 120_i32;
    let step = 25.0 * h;
    let mut count: BTreeMap<u64, usize> = BTreeMap::new();
    let mut border: Vec<u64> = Vec::new();
    for j in 0..n {
        for i in 0..n {
            let at = (f64::from(i) * step, f64::from(j) * step);
            let s = stand_at(SEED, &scale(h), Some(big_wood(h)), at);
            *count.entry(s.key).or_default() += 1;
            if i == 0 || j == 0 || i == n - 1 || j == n - 1 {
                border.push(s.key);
            }
        }
    }
    count
        .into_iter()
        .filter(|(k, _)| !border.contains(k))
        .map(|(_, c)| c as f64 * 625.0 / 10_000.0)
        .collect()
}

#[test]
fn a_small_wood_is_one_stand() {
    let wood = Wood {
        first_cell: (10, 20),
        area_m2: 3.0 * 10_000.0, // 3 ha at scale 1
    };
    let mut keys = std::collections::BTreeSet::new();
    for i in 0..50 {
        for j in 0..50 {
            let at = (f64::from(i) * 37.0, f64::from(j) * 41.0);
            keys.insert(stand_at(SEED, &scale(1.0), Some(wood), at).key);
        }
    }
    assert_eq!(keys.len(), 1);
    // another wood is another stand
    let other = Wood {
        first_cell: (11, 20),
        ..wood
    };
    assert_ne!(
        stand_at(SEED, &scale(1.0), Some(wood), (0.0, 0.0)).key,
        stand_at(SEED, &scale(1.0), Some(other), (0.0, 0.0)).key
    );
    // the 5 ha limit is real metres: 3 ha real at scale 0.5 is 0.75 ha of map, still one stand
    let wood_half = Wood {
        first_cell: (10, 20),
        area_m2: 3.0 * 10_000.0 * 0.25,
    };
    assert_eq!(
        stand_at(SEED, &scale(0.5), Some(wood_half), (0.0, 0.0)).key,
        stand_at(SEED, &scale(0.5), Some(wood_half), (500.0, 300.0)).key
    );
    // 2 ha of map at scale 0.5 is 8 ha real: split
    let wood_large = Wood {
        first_cell: (10, 20),
        area_m2: 2.0 * 10_000.0,
    };
    assert_ne!(
        stand_at(SEED, &scale(0.5), Some(wood_large), (0.0, 0.0)).key,
        stand_at(SEED, &scale(0.5), Some(wood_large), (500.0, 300.0)).key
    );
}

#[test]
fn a_large_forest_is_split() {
    let areas = stand_areas(1.0);
    assert!(areas.len() > 20, "{} stands", areas.len());
    let mean = areas.iter().sum::<f64>() / areas.len() as f64;
    let inside =
        areas.iter().filter(|a| (0.8..=8.0).contains(*a)).count() as f64 / areas.len() as f64;
    assert!((2.0..=5.0).contains(&mean), "mean {mean}");
    assert!(inside > 0.95, "inside {inside}");
}

#[test]
fn the_scale_does_not_change_the_real_size() {
    let a = stand_areas(1.0);
    let b = stand_areas(0.5);
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let (ma, mb) = (mean(&a), mean(&b));
    assert!((2.0..=5.0).contains(&mb), "mean {mb}");
    assert!((ma - mb).abs() / ma < 0.25, "{ma} vs {mb}");
}

fn many(n: i32) -> Vec<Stand> {
    // places 1 km apart on a line of cells: independent stands
    (0..n)
        .map(|i| {
            let at = (f64::from(i % 64) * 1000.0, f64::from(i / 64) * 1000.0);
            stand_at(SEED, &scale(1.0), Some(big_wood(1.0)), at)
        })
        .collect()
}

#[test]
fn half_the_stands_are_monocultures() {
    let stands = many(4000);
    let share = stands.iter().filter(|s| s.monoculture).count() as f64 / 4000.0;
    assert!((0.47..=0.53).contains(&share), "{share}");
}

#[test]
fn ages_have_their_shares() {
    let stands = many(4000);
    let share = |a: Age| stands.iter().filter(|s| s.age == a).count() as f64 / 4000.0;
    assert!((share(Age::Young) - 0.20).abs() <= 0.03);
    assert!((share(Age::Middle) - 0.35).abs() <= 0.03);
    assert!((share(Age::Old) - 0.45).abs() <= 0.03);
    assert_eq!(Age::Young.sizes(), &[(1, 0.8), (2, 0.2)]);
    assert_eq!(Age::Middle.sizes(), &[(1, 0.15), (2, 0.70), (3, 0.15)]);
    assert_eq!(Age::Old.sizes(), &[(1, 0.05), (2, 0.25), (3, 0.70)]);
}

fn lowest_band() -> Vec<(String, f64)> {
    default_bands(Climate::Temperate)
        .into_iter()
        .next()
        .map(|b| b.trees)
        .unwrap_or_default()
}

fn of(list: &[(String, f64)], name: &str) -> f64 {
    list.iter()
        .find(|(n, _)| n == name)
        .map_or(f64::NAN, |(_, w)| *w)
}

#[test]
fn a_monoculture_gives_its_main_species_95_percent() {
    let species = lowest_band();
    let mut checked = 0;
    for s in many(400).iter().filter(|s| s.monoculture) {
        let w = s.weights(&species, &[]);
        assert_eq!(w.len(), species.len());
        let total: f64 = w.iter().map(|(_, x)| x).sum();
        assert!((total - 1.0).abs() < 1e-9, "{total}");
        let max = w.iter().map(|(_, x)| *x).fold(0.0, f64::max);
        assert!((max - 0.95).abs() < 1e-9, "{max}");
        // the same again
        assert_eq!(w, s.weights(&species, &[]));
        checked += 1;
    }
    assert!(checked > 100);
    // a single species gets everything
    let one = [("fagus".to_owned(), 5.0)];
    let s = many(400).into_iter().find(|s| s.monoculture).unwrap();
    assert_eq!(s.weights(&one, &[]), vec![("fagus".to_owned(), 1.0)]);
    // zero shares give zeros
    let zero = [("fagus".to_owned(), 0.0), ("picea".to_owned(), f64::NAN)];
    assert!(s.weights(&zero, &[]).iter().all(|(_, w)| *w == 0.0));
}

#[test]
fn spruce_leads_the_monocultures() {
    let species = lowest_band();
    let mono: Vec<Stand> = many(4000).into_iter().filter(|s| s.monoculture).collect();
    let spruce = mono
        .iter()
        .filter(|s| {
            let w = s.weights(&species, &[]);
            of(&w, "picea") > 0.9
        })
        .count() as f64
        / mono.len() as f64;
    assert!(spruce > 0.5, "{spruce}");
}

#[test]
fn a_mixed_stand_keeps_every_species() {
    let species = lowest_band();
    let total: f64 = species.iter().map(|(_, s)| s).sum();
    let mut lo = f64::MAX;
    let mut hi = 0.0_f64;
    for s in many(400).iter().filter(|s| !s.monoculture) {
        let w = s.weights(&species, &[]);
        for ((n, share), (n2, weight)) in species.iter().zip(&w) {
            assert_eq!(n, n2);
            let f = weight / (share / total);
            lo = lo.min(f);
            hi = hi.max(f);
            assert!((0.3 - 1e-9..=1.7 + 1e-9).contains(&f), "{n} {f}");
        }
        // the order of the list does not matter
        let mut rev = species.clone();
        rev.reverse();
        let wr = s.weights(&rev, &[]);
        for (n, weight) in &wr {
            assert!((of(&w, n) - weight).abs() < 1e-12);
        }
    }
    assert!(lo < 0.4 && hi > 1.6, "factors only span {lo} .. {hi}");
}

#[test]
fn the_rolls_are_independent() {
    let stands = many(4000);
    for mono in [true, false] {
        let group: Vec<&Stand> = stands.iter().filter(|s| s.monoculture == mono).collect();
        let n = group.len() as f64;
        let share = |a: Age| group.iter().filter(|s| s.age == a).count() as f64 / n;
        assert!((share(Age::Young) - 0.20).abs() <= 0.04, "{mono}");
        assert!((share(Age::Middle) - 0.35).abs() <= 0.04, "{mono}");
        assert!((share(Age::Old) - 0.45).abs() <= 0.04, "{mono}");
        // closeness 0.65 + 0.4 * 0.5 * roll, roll uniform: the mean is 0.75
        let mean = group.iter().map(|s| s.closeness(0.5)).sum::<f64>() / n;
        assert!((mean - 0.75).abs() < 0.01, "{mono} {mean}");
    }
}

#[test]
fn a_species_listed_twice_gives_a_name_its_part_once() {
    let s = many(400).into_iter().find(|s| !s.monoculture).unwrap();
    let list = [
        ("fagus".to_owned(), 30.0),
        ("fagus".to_owned(), 20.0),
        ("picea".to_owned(), 50.0),
    ];
    let w = s.weights(&list, &["fagus".to_owned()]);
    assert_eq!(w.len(), 3);
    assert!((w[0].1 - 0.95).abs() < 1e-9);
    assert!(w[1].1.abs() < 1e-12);
    assert!((w[2].1 - 0.05).abs() < 1e-9);
}

#[test]
fn osm_names_win() {
    let species = lowest_band();
    let mono = many(400).into_iter().find(|s| s.monoculture).unwrap();
    let mixed = many(400).into_iter().find(|s| !s.monoculture).unwrap();
    for s in [mono, mixed] {
        // a name that is a band entry
        let w = s.weights(&species, &["fagus".to_owned()]);
        assert_eq!(w.len(), species.len());
        assert!((of(&w, "fagus") - 0.95).abs() < 1e-9);
        let total: f64 = w.iter().map(|(_, x)| x).sum();
        assert!((total - 1.0).abs() < 1e-9);
        // a name that starts with a band prefix replaces it
        let w = s.weights(&species, &["quercusrobur".to_owned()]);
        assert_eq!(w.len(), species.len() + 1);
        assert!(of(&w, "quercus").abs() < 1e-12);
        assert!((of(&w, "quercusrobur") - 0.95).abs() < 1e-9);
        assert_eq!(w.last().map(|(n, _)| n.as_str()), Some("quercusrobur"));
        // two names share the 95 %
        let w = s.weights(&species, &["fagus".to_owned(), "acer".to_owned()]);
        assert!((of(&w, "fagus") - 0.475).abs() < 1e-9);
        assert!((of(&w, "acer") - 0.475).abs() < 1e-9);
        let rest: f64 = w
            .iter()
            .filter(|(n, _)| n != "fagus" && n != "acer")
            .map(|(_, x)| x)
            .sum();
        assert!((rest - 0.05).abs() < 1e-9);
        // a name the band does not have is appended
        let w = s.weights(&species, &["malus".to_owned()]);
        assert!((of(&w, "malus") - 0.95).abs() < 1e-9);
    }
}

#[test]
fn closeness_stays_in_its_range() {
    for s in many(500) {
        for v in [0.0, 0.5, 1.0] {
            let k = s.closeness(v);
            assert!((CLOSEST..=LOOSEST).contains(&k), "{k}");
            assert!(k <= CLOSEST + 0.4 * v + 1e-12);
        }
        assert!((s.closeness(0.0) - CLOSEST).abs() < 1e-12);
        assert!((s.closeness(f64::NAN) - CLOSEST).abs() < 1e-12);
    }
    let ks: Vec<f64> = many(500).iter().map(|s| s.closeness(1.0)).collect();
    assert!(ks.iter().any(|k| *k > 0.8) && ks.iter().any(|k| *k < 0.7));
}

#[test]
fn stands_depend_on_seed_and_place_only() {
    let at = (1234.5, 987.25);
    let a = stand_at(SEED, &scale(1.0), Some(big_wood(1.0)), at);
    let b = stand_at(SEED, &scale(1.0), Some(big_wood(1.0)), at);
    assert_eq!(a, b);
    let c = stand_at(SEED + 1, &scale(1.0), Some(big_wood(1.0)), at);
    assert_ne!(a.key, c.key);
    // bad input does not panic
    for bad in [f64::NAN, f64::INFINITY, -1.0e300] {
        let _ = stand_at(SEED, &scale(1.0), None, (bad, 0.0));
        let _ = stand_at(SEED, &scale(bad), None, (1.0, 2.0));
    }
    let _ = stand_at(SEED, &scale(0.0), None, (1.0, 2.0));
    let _ = stand_at(
        SEED,
        &scale(1.0),
        Some(Wood {
            first_cell: (u32::MAX, u32::MAX),
            area_m2: f64::NAN,
        }),
        (0.0, 0.0),
    );
}
