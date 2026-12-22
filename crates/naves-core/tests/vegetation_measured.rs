// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The forest follows the measured tree cover.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::print_stdout,
    reason = "test helper code; failing loudly is the point, the numbers are tiny and the figures are printed"
)]

#[path = "common/veg.rs"]
mod veg;

use std::collections::BTreeMap;

use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::GeneratedObject;
use naves_core::project::{FillForm, FillSetting, TreeCoverFile};
use naves_core::surround::Surroundings;
use naves_core::treecover::TreeCover;
use naves_core::vegetation::fills::share_at;
use naves_core::vegetation::measured::{MeasuredCover, spacing_for_cover};
use naves_core::vegetation::tags::Kind as ModelKind;
use naves_formats::osm::{Node, OsmData, Way};
use veg::{Veg, covered_rect, flat_sized, plain, project};

/// A digest (FNV-1a) of plants: model, place, turn and size, to the millimetre.
fn digest(objects: &[GeneratedObject]) -> (usize, u64) {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for o in objects {
        let line = format!(
            "{}|{:.3}|{:.3}|{:.3}|{:.3};",
            o.model, o.x, o.y, o.yaw, o.scale
        );
        for byte in line.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    (objects.len(), hash)
}

/// A forest on a flat foot and a slope of 37 degrees that rises past the tree line.
fn mountain() -> Veg {
    let hm = Heightmap {
        size: 256,
        cell_m: 1000.0 / 256.0,
        h: (0..256_u32)
            .flat_map(|row| {
                let h = 1500.0 + row.saturating_sub(64) as f32 * 3.0;
                std::iter::repeat_n(h, 256)
            })
            .collect(),
    };
    let mut p = project();
    p.vegetation.density_variation = 0.5;
    Veg::new(
        p,
        Some(&|x, y| {
            if (100.0..900.0).contains(&x) && (100.0..900.0).contains(&y) {
                10
            } else {
                30
            }
        }),
        OsmData::default(),
        Surroundings::default(),
        hm,
    )
}

/// The plants of [`mountain`] as they were before the measured cover came (commit 37f6049a).
const DIGEST_WITHOUT_A_FILE: (usize, u64) = (15074, 14_489_924_211_729_209_998);

#[test]
fn no_file_changes_nothing() {
    let v = mountain();
    assert_eq!(
        digest(&v.run(100.0, 100.0, 900.0, 900.0)),
        DIGEST_WITHOUT_A_FILE
    );
}

// ---- the measured cover ----

/// The seeds every figure is averaged over.
const SEEDS: std::ops::Range<u64> = 0..5;
/// The side of a real hectare on a map at half scale.
const HECTARE: f64 = 50.0;

fn in_square(x: f64, y: f64, from: f64, to: f64) -> bool {
    (from..to).contains(&x) && (from..to).contains(&y)
}

/// A flat map with forest in the square from `from` to `to`.
fn wood(from: f64, to: f64) -> Veg {
    plain(
        project(),
        Some(&move |x, y| if in_square(x, y, from, to) { 10 } else { 30 }),
    )
}

/// Gives `v` tree cover data: `value(x, y)` in percent at every map place, 255 for none.
fn measure(v: &mut Veg, value: impl Fn(f64, f64) -> u8 + 'static) {
    v.p.sources.tree_cover = vec![TreeCoverFile {
        path: "cover.tif".into(),
        attribution: "test".into(),
        licence: "CC0".into(),
        non_commercial: false,
        low_growth: false,
    }];
    let geo = MapGeo::new(&v.p).unwrap();
    let window = geo.window(0.0).unwrap();
    let cover = TreeCover::from_fns(
        vec![(
            false,
            Box::new(move |lat, lon| {
                let (x, y) = geo.to_map(lat, lon).unwrap();
                value(x, y)
            }),
        )],
        window,
        0.000_01,
    );
    v.measured = Some(MeasuredCover::new(&v.p, &cover, &v.forest).unwrap());
}

fn measured_of(v: &Veg) -> &MeasuredCover {
    v.measured.as_ref().unwrap()
}

/// The trees of the `forest` fill.
fn forest_trees(objects: &[GeneratedObject]) -> Vec<&GeneratedObject> {
    objects
        .iter()
        .filter(|o| o.id.feature.starts_with("forest:") || o.id.feature.starts_with("forest/"))
        .collect()
}

/// The covered share of the rectangle by the crowns of the forest trees, averaged over the [`SEEDS`].
fn mean_cover(runs: &[(Veg, Vec<GeneratedObject>)], from: (f64, f64), side: (f64, f64)) -> f64 {
    let sum: f64 = runs
        .iter()
        .map(|(v, objects)| covered_rect(v, &forest_trees(objects), from, side))
        .sum();
    sum / runs.len() as f64
}

/// One run per seed of the plants of the box on a map made by `make`, with the data of `measured`.
fn run_seeds(
    make: impl Fn() -> Veg,
    measured: Option<&MeasuredCover>,
    from: f64,
    to: f64,
) -> Vec<(Veg, Vec<GeneratedObject>)> {
    SEEDS
        .map(|seed| {
            let mut v = make();
            v.measured = measured.cloned();
            v.p.vegetation.seed = seed;
            let objects = v.run(from, from, to, to);
            (v, objects)
        })
        .collect()
}

#[test]
fn the_crowns_cover_what_was_measured() {
    for percent in [35_u8, 50, 70, 90] {
        let mut base = wood(300.0, 500.0);
        measure(&mut base, move |_, _| percent);
        let runs = run_seeds(|| wood(300.0, 500.0), base.measured.as_ref(), 300.0, 500.0);
        let mut hectares = Vec::new();
        for i in 0..3 {
            for j in 0..3 {
                let from = (
                    325.0 + f64::from(i) * HECTARE,
                    325.0 + f64::from(j) * HECTARE,
                );
                hectares.push(mean_cover(&runs, from, (HECTARE, HECTARE)));
            }
        }
        println!("measured {percent} %: {hectares:.3?}");
        let wanted = f64::from(percent) / 100.0;
        for got in hectares {
            if percent == 90 {
                assert!(got >= 0.65, "90 %: a hectare has {got}");
            } else {
                assert!(
                    (got - wanted).abs() <= 0.10,
                    "{percent} %: a hectare has {got}"
                );
            }
        }
    }
}

#[test]
fn a_step_in_the_data_shows_within_50_m() {
    // a wood of 4.8 ha real is one stand; 80 % west of x = 400, 40 % east of it
    let mut base = wood(345.0, 455.0);
    measure(&mut base, |x, _| if x < 400.0 { 80 } else { 40 });
    let runs = run_seeds(|| wood(345.0, 455.0), base.measured.as_ref(), 345.0, 455.0);
    // strips of 40 m real around 50 m real from the line, away from the edge of the wood
    let west = mean_cover(&runs, (365.0, 362.0), (20.0, 76.0));
    let east = mean_cover(&runs, (415.0, 362.0), (20.0, 76.0));
    println!("step: west {west:.3}, east {east:.3}");
    assert!((west - 0.8).abs() <= 0.10, "west {west}");
    assert!((east - 0.4).abs() <= 0.10, "east {east}");
    // the data never changes the species of a stand
    let (mut main, mut all) = ([0_usize; 2], [0_usize; 2]);
    for (v, objects) in &runs {
        let trees = forest_trees(objects);
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for o in &trees {
            *by.entry(v.tag(o).species.as_str()).or_default() += 1;
        }
        let species = *by.iter().max_by_key(|(_, n)| **n).unwrap().0;
        for o in &trees {
            let half = usize::from(o.x >= 400.0);
            all[half] += 1;
            main[half] += usize::from(v.tag(o).species == species);
        }
    }
    let share = |h: usize| main[h] as f64 / all[h] as f64;
    println!(
        "step: main species {:.3} west, {:.3} east",
        share(0),
        share(1)
    );
    assert!(
        (share(0) - share(1)).abs() < 0.05,
        "{} and {}",
        share(0),
        share(1)
    );
}

#[test]
fn a_meadow_does_not_thin_the_edge_of_a_wood() {
    let mut v = wood(300.0, 500.0);
    // the data is 80 % exactly where the outline says forest, and 0 % on the meadow around it
    let outline = v.forest.clone();
    measure(
        &mut v,
        move |x, y| if outline.is_forest((x, y)) { 80 } else { 0 },
    );
    let cell = v.surfaces.cell_m;
    let centre = |i: usize| (i as f64 + 0.5) * cell;
    let cells = (500.0 / cell) as usize + 3;
    let mut checked = 0;
    for i in (280.0 / cell) as usize..cells {
        for j in (280.0 / cell) as usize..cells {
            let forest = |i: usize, j: usize| v.forest.is_forest((centre(i), centre(j)));
            let outermost = forest(i, j)
                && !(forest(i - 1, j) && forest(i + 1, j) && forest(i, j - 1) && forest(i, j + 1));
            if outermost {
                let got = measured_of(&v)
                    .forest_cover((centre(i), centre(j)))
                    .unwrap();
                assert!(got >= 0.78, "{got} at {} {}", centre(i), centre(j));
                checked += 1;
            }
        }
    }
    assert!(checked > 700, "{checked} cells on the outline");
    assert!(measured_of(&v).forest_cover((200.0, 200.0)).is_none());
}

#[test]
fn the_share_of_measured_cells_is_reported() {
    // the west half of the wood is measured: the disc reaches 12.5 map m over the line, half of it must be measured
    let mut v = wood(300.0, 500.0);
    measure(&mut v, |x, _| if x < 400.0 { 60 } else { 255 });
    let m = measured_of(&v);
    assert!(
        (m.measured_share() - 0.5).abs() < 0.02,
        "{}",
        m.measured_share()
    );
    let [by_file] = m.share_by_file() else {
        panic!("{:?}", m.share_by_file());
    };
    assert!((by_file - 0.5).abs() < 0.02, "{by_file}");
    assert_eq!(m.forest_cover((350.0, 400.0)), Some(0.6));
    assert_eq!(m.forest_cover((450.0, 400.0)), None);
    assert_eq!(m.forest_cover((f64::NAN, 400.0)), None);
}

#[test]
fn a_cover_gives_a_closeness_and_a_share() {
    let near = |a: f64, b: f64| (a - b).abs() < 1.0e-9;
    let none = spacing_for_cover(0.0);
    assert!(
        near(none.closeness, 0.85) && near(none.share, 0.0),
        "{none:?}"
    );
    let full = spacing_for_cover(1.0);
    assert!(near(full.share, 1.0) && full.closeness >= 0.65, "{full:?}");
    let mut last = (0.86, 0.0);
    for percent in 1..=100 {
        let s = spacing_for_cover(f64::from(percent) / 100.0);
        assert!((0.65..=0.85).contains(&s.closeness) && (0.0..=1.0).contains(&s.share));
        // never looser for more cover, never fewer trees
        assert!(
            s.closeness <= last.0 && s.share >= last.1,
            "{percent}: {s:?}"
        );
        last = (s.closeness, s.share);
    }
    assert!(near(spacing_for_cover(f64::NAN).share, 0.0));
}

#[test]
fn half_a_map_without_data_is_random_there() {
    let without = wood(300.0, 700.0);
    let mut with = wood(300.0, 700.0);
    measure(&mut with, |x, _| if x < 500.0 { 70 } else { 255 });
    // more than 100 m real into the unmeasured half
    let east = |objects: Vec<GeneratedObject>| -> Vec<GeneratedObject> {
        objects.into_iter().filter(|o| o.x > 550.0).collect()
    };
    let a = east(without.run(300.0, 300.0, 700.0, 700.0));
    let b = east(with.run(300.0, 300.0, 700.0, 700.0));
    assert!(forest_trees(&a).len() > 200);
    assert_eq!(digest(&a), digest(&b));
}

#[test]
fn a_narrow_wood_that_the_data_misses_keeps_trees() {
    let make = || {
        plain(
            project(),
            Some(&|x, y| {
                if (495.5..504.5).contains(&x) && (200.0..800.0).contains(&y) {
                    10
                } else {
                    30
                }
            }),
        )
    };
    let mut v = make();
    measure(&mut v, |_, _| 0);
    // The data is read and says nothing grows here; the floor, which is not part of `forest_cover`, then lets the
    // forest fill grow all the same: without it the share along the middle of the wood is 0.
    let input = v.input();
    let mut share = 0.0;
    for i in 0..600 {
        let at = (500.0, 200.5 + f64::from(i));
        assert_eq!(measured_of(&v).forest_cover(at), Some(0.0));
        share += share_at(&input, "forest", at);
    }
    share /= 600.0;
    println!("narrow wood: mean share {share:.3}");
    assert!(share > 0.05, "{share}");
    // And the wood is not bare on the map. Every tree counts, those of the soft edge too: they are what keeps such a
    // wood wooded, so this holds without the floor as well.
    let objects = v.run(490.0, 200.0, 510.0, 800.0);
    let trees = objects
        .iter()
        .filter(|o| v.tag(o).kind == ModelKind::Tree)
        .count();
    assert!(trees >= 6, "{trees} trees on 600 m");
}

#[test]
fn a_wood_that_the_data_misses_keeps_a_tenth() {
    let mut base = wood(300.0, 500.0);
    measure(&mut base, |_, _| 0);
    let runs = run_seeds(|| wood(300.0, 500.0), base.measured.as_ref(), 300.0, 500.0);
    let got = mean_cover(&runs, (325.0, 325.0), (150.0, 150.0));
    println!("measured 0 %: {got:.3}");
    assert!((0.05..=0.15).contains(&got), "{got}");
}

#[test]
fn at_the_tree_line_nothing_may_grow() {
    // the default tree line of the temperate climate is at 2000 m: 100 m below it
    let mut v = wood(300.0, 500.0);
    v.hm = flat_sized(1000.0);
    v.hm.h.iter_mut().for_each(|h| *h = 1900.0);
    let before = forest_trees(&v.run(300.0, 300.0, 500.0, 500.0)).len();
    assert!(before > 100, "{before} trees without data");
    measure(&mut v, |_, _| 0);
    assert_eq!(forest_trees(&v.run(300.0, 300.0, 500.0, 500.0)).len(), 0);
}

#[test]
fn the_floor_ends_where_the_forest_thins_out() {
    // at half the height scale: the default tree line is at 2000 m real, the forest thins from 250 m below it, and the
    // tree line wanders by up to 60 m
    let shares = |real_m: f64| -> Vec<f64> {
        let mut v = wood(300.0, 500.0);
        v.p.scale.height = 0.5;
        v.hm.h.iter_mut().for_each(|h| *h = (real_m * 0.5) as f32);
        measure(&mut v, |_, _| 0);
        let input = v.input();
        let step = |i: u32| 330.0 + f64::from(i) * 10.0;
        (0..15)
            .flat_map(|i| (0..15).map(move |j| (step(i), step(j))))
            .map(|at| share_at(&input, "forest", at))
            .collect()
    };
    // 320 m below the line: the floor holds, a share of 0.1 / 0.58 in clumps
    let below = shares(1680.0);
    let mean = below.iter().sum::<f64>() / below.len() as f64;
    assert!((0.08..=0.25).contains(&mean), "{mean}");
    // 180 m below it: nothing may grow
    let near = shares(1820.0);
    assert!(near.iter().all(|&s| s <= 0.0), "{near:?}");
}

#[test]
fn a_step_in_the_data_is_smoothed_over_25_m() {
    // 80 % west of x = 400, 40 % east of it; at half scale 25 m real are 12.5 map m
    let mut v = wood(300.0, 500.0);
    assert!((v.p.scale.horizontal - 0.5).abs() < 1.0e-9);
    measure(&mut v, |x, _| if x < 400.0 { 80 } else { 40 });
    let cover = |x: f64| measured_of(&v).forest_cover((x, 400.0)).unwrap();
    let line = cover(400.0);
    assert!((0.55..=0.65).contains(&line), "at the line {line}");
    // 10 m real on either side
    let (west, east) = (cover(395.0), cover(405.0));
    assert!((0.66..=0.75).contains(&west), "west {west}");
    assert!((0.45..=0.54).contains(&east), "east {east}");
    // beyond 25 m real and a cell, the data itself
    let far = 12.5 + v.surfaces.cell_m;
    for d in [far, far + 2.0, 40.0] {
        let (west, east) = (cover(400.0 - d), cover(400.0 + d));
        assert!((west - 0.8).abs() < 1.0e-9, "west {west} at {d}");
        assert!((east - 0.4).abs() < 1.0e-9, "east {east} at {d}");
    }
}

#[test]
fn density_works_on_top_of_the_data() {
    let mut v = wood(300.0, 500.0);
    measure(&mut v, |_, _| 50);
    let count = |v: &mut Veg, density: f64| {
        v.p.vegetation.density = density;
        forest_trees(&v.run(300.0, 300.0, 500.0, 500.0)).len()
    };
    let (none, one, two) = (count(&mut v, 0.0), count(&mut v, 1.0), count(&mut v, 2.0));
    assert_eq!(none, 0);
    assert!(one > 100 && two >= one, "{one} and {two}");
}

#[test]
fn a_projects_own_forest_fill_ignores_the_data() {
    let mut v = wood(300.0, 500.0);
    v.p.fills.push(FillSetting {
        id: "forest".into(),
        form: FillForm::Tree,
        spacing_m: 8.0,
        density_per_ha: 100.0,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        models: BTreeMap::new(),
    });
    let without = v.run(300.0, 300.0, 500.0, 500.0);
    measure(&mut v, |_, _| 20);
    assert!(forest_trees(&without).len() > 100);
    assert_eq!(digest(&v.run(300.0, 300.0, 500.0, 500.0)), digest(&without));
}

#[test]
fn a_steep_measured_slope_is_not_halved() {
    let make = || {
        let mut v = wood(300.0, 500.0);
        let rise = 40.0_f64.to_radians().tan();
        for (i, h) in v.hm.h.iter_mut().enumerate() {
            *h = 100.0 + ((i % 256) as f64 * 1000.0 / 256.0 * rise) as f32;
        }
        assert!(v.hm.sample(400.0, 400.0).slope_deg() > 39.0);
        v
    };
    let mut base = make();
    measure(&mut base, |_, _| 70);
    let runs = run_seeds(make, base.measured.as_ref(), 300.0, 500.0);
    let got = mean_cover(&runs, (325.0, 325.0), (150.0, 150.0));
    println!("on 40 degrees: {got:.3}");
    assert!((got - 0.7).abs() <= 0.10, "{got}");
}

#[test]
fn one_tile_alone_equals_the_tile_of_the_map() {
    let mut v = wood(100.0, 900.0);
    measure(&mut v, |x, y| ((x + y) / 20.0).clamp(0.0, 100.0) as u8);
    let all = v.run(100.0, 100.0, 900.0, 900.0);
    let inside = |o: &&GeneratedObject| in_square(o.x, o.y, 256.0, 512.0);
    let of_map: Vec<_> = all.iter().filter(inside).cloned().collect();
    let alone = v.run(300.0, 300.0, 500.0, 500.0);
    let of_tile: Vec<_> = alone.iter().filter(inside).cloned().collect();
    assert!(forest_trees(&of_map).len() > 100);
    assert_eq!(digest(&of_map), digest(&of_tile));
}

// ---- calibration ----

/// A forest of 16 ha real whose area names the species `species`, so that the stands are of them.
fn calibration_forest(species: &str) -> Veg {
    let p = project();
    let geo = MapGeo::new(&p).unwrap();
    let mut data = OsmData::default();
    let corners = [
        (300.0, 300.0),
        (500.0, 300.0),
        (500.0, 500.0),
        (300.0, 500.0),
    ];
    let mut nodes = Vec::new();
    for (i, (x, y)) in corners.into_iter().enumerate() {
        let (lat, lon) = geo.to_geo(x, y).unwrap();
        let id = i64::try_from(i).unwrap() + 1;
        data.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: BTreeMap::new(),
            },
        );
        nodes.push(id);
    }
    nodes.push(1);
    let tags = [("landuse", "forest"), ("species", species)]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into();
    data.ways.insert(1, Way { id: 1, nodes, tags });
    Veg::new(
        p,
        Some(&|x, y| {
            if in_square(x, y, 300.0, 500.0) {
                10
            } else {
                30
            }
        }),
        data,
        Surroundings::default(),
        flat_sized(1000.0),
    )
}

#[test]
#[ignore = "prints the calibration"]
fn calibration() {
    let mixes = [
        ("spruce", "Picea abies"),
        ("beech", "Fagus sylvatica"),
        ("oak", "Quercus robur"),
        ("mixed", "Picea abies;Fagus sylvatica;Quercus robur"),
    ];
    let mut sum = 0.0;
    let mut n = 0.0;
    for k in [0.65_f64, 0.70, 0.75, 0.80, 0.85] {
        for (name, species) in mixes {
            // without data the variation 0 gives every stand k = 0.65, and the density divides k by its square root
            let runs: Vec<_> = SEEDS
                .map(|seed| {
                    let mut v = calibration_forest(species);
                    v.p.vegetation.seed = seed;
                    v.p.vegetation.density = (0.65 / k) * (0.65 / k);
                    let objects = v.run(300.0, 300.0, 500.0, 500.0);
                    (v, objects)
                })
                .collect();
            // 9 ha real in the middle, away from the edge of the wood
            let cover = mean_cover(&runs, (325.0, 325.0), (150.0, 150.0));
            sum += cover * k * k;
            n += 1.0;
            println!(
                "k {k:.2} {name:7} cover {cover:.3} cover*k^2 {:.3}",
                cover * k * k
            );
        }
    }
    println!("C = {:.3}", sum / n);
}
