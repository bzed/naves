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

use naves_core::climate::Climate;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::GeneratedObject;
use naves_core::project::{BandSetting, FillForm, FillSetting, Project, TreeCoverFile};
use naves_core::surround::Surroundings;
use naves_core::treecover::TreeCover;
use naves_core::vegetation::bands::{
    TreeLineProfile, Wander, band_index_for, default_bands_for, effective_height_m, is_belt,
    position_roll, with_tree_line,
};
use naves_core::vegetation::fills::{
    VegetationInput, choose_model, project_presets, share_at, stand_bands, vegetation_fills,
};
use naves_core::vegetation::measured::{
    MeasuredCover, highest_trees_m, spacing_for_cover, tree_limit_m,
};
use naves_core::vegetation::tags::{Kind as ModelKind, Leaf};
use naves_core::vegetation::tree_line::drawn_tree_line_m;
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
    .without_belt_plants()
}

/// The plants of [`mountain`] without a file. Change it only together with a change of the placement itself (last: the
/// pines towards the tree line, also in the patches and thickets of the belt, and the closer small trees from 200 m below the line, the soft patch edges, measured density design 10).
const DIGEST_WITHOUT_A_FILE: (usize, u64) = (23563, 7_209_582_145_598_042_946);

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
fn the_floor_counts_only_within_25_m_of_the_edge() {
    // at half scale 25 m real are 12.5 map m: the wood is 200 m wide, the middle is far from the outline
    let mut v = wood(300.0, 500.0);
    measure(&mut v, |_, _| 0);
    let input = v.input();
    let mean = |points: &mut dyn Iterator<Item = (f64, f64)>| {
        let all: Vec<f64> = points.map(|at| share_at(&input, "forest", at)).collect();
        all.iter().sum::<f64>() / all.len() as f64
    };
    // the middle: nothing, as the data says
    let middle = mean(&mut (0..30).flat_map(|i| {
        (0..30).map(move |j| (340.0 + f64::from(i) * 4.0, 340.0 + f64::from(j) * 4.0))
    }));
    assert!(middle <= 0.0, "{middle}");
    // 11 map m (22 m real) inside the west edge: the floor holds
    let edge = mean(&mut (0..600).map(|i| (311.0, 320.0 + f64::from(i) * 0.25)));
    assert!(edge > 0.02, "{edge}");
    // 15 map m (30 m real) inside: no floor
    let inside = mean(&mut (0..600).map(|i| (315.0, 320.0 + f64::from(i) * 0.25)));
    assert!(inside <= 0.0, "{inside}");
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
        // a strip 11 map m (22 m real) inside the west edge
        let step = |i: u32| 320.0 + f64::from(i) * 0.7;
        (0..225)
            .map(move |i| (311.0, step(i)))
            .map(|at| share_at(&input, "forest", at))
            .collect()
    };
    // 320 m below the line: at the edge of the wood the floor holds, a share of 0.1 / 0.58 in clumps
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

#[test]
fn one_tile_alone_equals_the_map_also_where_small_trees_stand_closer() {
    // the ground rises through the zone of the small trees: from 1800 m on (200 m below the line)
    let mut v = forested_slope(project(), None);
    v.hm = slope(project(), 1500.0, 2300.0).hm;
    measure(&mut v, |_, _| 60);
    let all = v.run(0.0, 0.0, 999.0, 999.0);
    // the row of tiles across the lower border of the zone
    let inside =
        |o: &&GeneratedObject| (256.0..512.0).contains(&o.x) && (256.0..512.0).contains(&o.y);
    let of_map: Vec<_> = all.iter().filter(inside).cloned().collect();
    let alone = v.run(300.0, 300.0, 500.0, 500.0);
    let of_tile: Vec<_> = alone.iter().filter(inside).cloned().collect();
    assert_eq!(digest(&of_map), digest(&of_tile));
    // the least distances, over the tiles of the whole map
    let closest = |range: std::ops::Range<f64>| {
        let trees = trees_at(&v, &all, range);
        assert!(trees.len() > 500, "{}", trees.len());
        let mut least = f64::INFINITY;
        for (i, a) in trees.iter().enumerate() {
            for b in &trees[i + 1..] {
                least = least.min((a.x - b.x).hypot(a.y - b.y));
            }
        }
        least
    };
    let (zone, below) = (closest(1800.0..1990.0), closest(1500.0..1800.0));
    println!("closest trees: {zone:.3} m in the zone, {below:.3} m below it");
    assert!((2.0 - 1.0e-6..3.0).contains(&zone), "{zone}");
    assert!(below >= 3.0 - 1.0e-6, "{below}");
}

// ---- the belt and the tree line ----

/// A tree cover file of a test: whether it counts low growth, and its value at every map place (255 for none).
type File = (bool, Box<dyn Fn(f64, f64) -> u8>);

fn file(low_growth: bool, value: impl Fn(f64, f64) -> u8 + 'static) -> File {
    (low_growth, Box::new(value))
}

/// The tree cover of `files` on the map of `v`, with pixels of `pixel_deg`; the project lists the files.
fn tree_cover(v: &mut Veg, files: Vec<File>, pixel_deg: f64) -> TreeCover {
    v.p.sources.tree_cover = files
        .iter()
        .map(|(low_growth, _)| TreeCoverFile {
            path: "cover.tif".into(),
            attribution: "test".into(),
            licence: "CC0".into(),
            non_commercial: false,
            low_growth: *low_growth,
        })
        .collect();
    let window = MapGeo::new(&v.p).unwrap().window(0.0).unwrap();
    let files = files
        .into_iter()
        .map(|(low_growth, value)| {
            let geo = MapGeo::new(&v.p).unwrap();
            let by_place: Box<dyn Fn(f64, f64) -> u8> = Box::new(move |lat, lon| {
                let (x, y) = geo.to_map(lat, lon).unwrap();
                value(x, y)
            });
            (low_growth, by_place)
        })
        .collect();
    TreeCover::from_fns(files, window, pixel_deg)
}

/// Gives `v` the measured cover of `files`, with the belt.
fn measure_belt(v: &mut Veg, files: Vec<File>, limit_m: Option<f64>) {
    let cover = tree_cover(v, files, 0.000_01);
    let measured = MeasuredCover::new(&v.p, &cover, &v.forest).unwrap();
    v.measured = Some(measured.with_belt(&v.p, &cover, limit_m).unwrap());
}

/// Moves the bands of `v` to the tree line `line_m`.
fn move_tree_line(v: &mut Veg, line_m: f64) {
    v.bands = with_tree_line(&v.bands, line_m);
    v.stand_bands = stand_bands(&v.p, &v.bands, &v.tags);
}

/// A map of meadow whose ground rises to the north, from `south_m` to `north_m` real.
fn slope(mut p: Project, south_m: f64, north_m: f64) -> Veg {
    p.vegetation.density_variation = 0.0;
    let scale = p.scale.height;
    let hm = Heightmap {
        size: 256,
        cell_m: (1000.0 / 256.0) as f32,
        h: (0..256_u32)
            .flat_map(|row| {
                let real = south_m + (north_m - south_m) * f64::from(row) / 255.0;
                std::iter::repeat_n((real * scale) as f32, 256)
            })
            .collect(),
    };
    Veg::new(
        p,
        Some(&|_, _| 30),
        OsmData::default(),
        Surroundings::default(),
        hm,
    )
}

/// The limit of a map whose only file, one of tall trees, says `value(x, y, real height)`.
fn limit_of(v: &mut Veg, value: impl Fn(f64, f64, f64) -> u8 + 'static) -> Option<f64> {
    let hm = v.hm.clone();
    let scale = v.p.scale.height;
    let files = vec![file(false, move |x, y| {
        value(x, y, f64::from(hm.sample(x, y).height) / scale)
    })];
    let cover = tree_cover(v, files, 0.000_02);
    tree_limit_m(&v.p, &cover, &v.hm, &v.forest).unwrap()
}

/// Trees below `top_m`.
fn trees_below(top_m: f64) -> impl Fn(f64, f64, f64) -> u8 {
    move |_, _, h| if h < top_m { 80 } else { 0 }
}

#[test]
fn the_highest_trees_are_the_tree_line() {
    let mut v = slope(project(), 1000.0, 3200.0);
    assert_eq!(limit_of(&mut v, trees_below(1700.0)), Some(1700.0));
    assert_eq!(limit_of(&mut v, trees_below(2600.0)), Some(2600.0));
    // 400 m below the profile's 2000 m is the lowest that counts
    assert_eq!(limit_of(&mut v, trees_below(1600.0)), Some(1600.0));
    assert_eq!(limit_of(&mut v, trees_below(1550.0)), None);
    // trees are a cover of 30 % or more
    assert_eq!(
        limit_of(&mut v, |_, _, h| if h < 1700.0 { 29 } else { 0 }),
        None
    );
    assert_eq!(
        limit_of(&mut v, |_, _, h| if h < 1700.0 { 30 } else { 0 }),
        Some(1700.0)
    );
    // a step counts with trees on 10 % of its ground: 8 % up to 1900 m do not, 13 % do
    let strip = |east: f64| {
        move |x: f64, _: f64, h: f64| {
            if h < 1700.0 || (h < 1900.0 && x < east) {
                80
            } else {
                0
            }
        }
    };
    assert_eq!(limit_of(&mut v, strip(80.0)), Some(1700.0));
    assert_eq!(limit_of(&mut v, strip(130.0)), Some(1900.0));
    // the heights are real ones whatever the height scale
    let mut p = project();
    p.scale.height = 0.5;
    let mut half = slope(p, 1000.0, 3200.0);
    assert_eq!(limit_of(&mut half, trees_below(1700.0)), Some(1700.0));
}

/// Ground of 1700 m with terraces of `rows` vertex rows at the heights `at` (real).
fn terraces(rows: u32, at: &[f32]) -> Veg {
    let hm = Heightmap {
        size: 256,
        cell_m: (1000.0 / 256.0) as f32,
        h: (0..256_u32)
            .flat_map(|row| {
                let found = at.iter().enumerate().find(|(i, _)| {
                    let from = 40 + 60 * u32::try_from(*i).unwrap();
                    (from..from + rows).contains(&row)
                });
                std::iter::repeat_n(found.map_or(1700.0, |(_, h)| *h), 256)
            })
            .collect(),
    };
    Veg::new(
        project(),
        Some(&|_, _| 30),
        OsmData::default(),
        Surroundings::default(),
        hm,
    )
}

#[test]
fn two_steps_of_5_ha_real_lie_above_the_limit() {
    let low = || |_: f64, _: f64, h: f64| if h < 1720.0 { 80 } else { 0 };
    // at half scale a strip of 5 vertex rows is about 2 ha of the map and 8 ha real
    let mut v = terraces(5, &[1760.0, 1810.0]);
    assert_eq!(limit_of(&mut v, low()), Some(1750.0));
    // one step above is not enough
    assert_eq!(limit_of(&mut terraces(5, &[1760.0]), low()), None);
    // a step of less than 5 ha real does not count
    assert_eq!(limit_of(&mut terraces(1, &[1760.0, 1810.0]), low()), None);
}

#[test]
fn no_tree_line_on_flat_ground_hills_or_all_forest() {
    let mut flat = slope(project(), 1700.0, 1700.0);
    assert_eq!(limit_of(&mut flat, |_, _, _| 80), None);
    assert_eq!(
        limit_of(&mut flat, |x, _, _| if x < 500.0 { 80 } else { 0 }),
        None
    );
    // forest to the top
    let mut mountain = slope(project(), 1000.0, 3200.0);
    assert_eq!(limit_of(&mut mountain, |_, _, _| 80), None);
    // a hill of 600 m with a meadow above 500 m
    let mut hill = slope(project(), 0.0, 600.0);
    assert_eq!(limit_of(&mut hill, trees_below(500.0)), None);
    // all water: no tree anywhere, and no measurement at all
    assert_eq!(limit_of(&mut mountain, |_, _, _| 0), None);
    assert_eq!(limit_of(&mut mountain, |_, _, _| 255), None);
    // heights that are no numbers
    mountain.hm.h.iter_mut().for_each(|h| *h = f32::NAN);
    assert_eq!(limit_of(&mut mountain, |_, _, _| 80), None);
}

#[test]
fn unmeasured_ground_is_not_treeless_ground() {
    // forest to the top, but nothing is measured above 1800 m: no tree line can be seen
    let mut v = slope(project(), 1000.0, 3200.0);
    let unmeasured_above = |_: f64, _: f64, h: f64| if h < 1800.0 { 80 } else { 255 };
    assert_eq!(limit_of(&mut v, unmeasured_above), None);
    // trees on 20 % of the highest step with trees; a loss (255) on 60 % of that step changes nothing
    let mut v = slope(project(), 1000.0, 2200.0);
    let highest_step = |lost_east_m: f64| {
        move |x: f64, _: f64, h: f64| {
            if h < 1650.0 {
                80
            } else if h >= 1700.0 {
                0
            } else if x < lost_east_m {
                255
            } else if x % 100.0 < 20.0 {
                80
            } else {
                0
            }
        }
    };
    assert_eq!(limit_of(&mut v, highest_step(0.0)), Some(1700.0));
    assert_eq!(limit_of(&mut v, highest_step(600.0)), Some(1700.0));
}

#[test]
fn own_bands_are_kept() {
    let mut p = project();
    p.vegetation.bands = vec![BandSetting {
        below_m: 2000.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: [("picea".to_owned(), 1.0)].into(),
        bushes: BTreeMap::new(),
    }];
    let mut v = slope(p, 1000.0, 3200.0);
    assert_eq!(limit_of(&mut v, trees_below(1700.0)), None);
}

/// A map whose ground rises to the north from `south_m` to `north_m` real, with the land cover `code(x, real height)`
/// and the areas of `osm`.
fn drawn(
    p: Project,
    heights: (f64, f64),
    code: impl Fn(f64, f64) -> u8,
    osm: impl Fn(&MapGeo) -> OsmData,
) -> Veg {
    let (south_m, north_m) = heights;
    let bare = slope(p, south_m, north_m);
    let at_height = |x: f64, y: f64| code(x, south_m + (north_m - south_m) * y / 1000.0);
    let osm = osm(&bare.frame);
    Veg::new(
        bare.p,
        Some(&at_height),
        osm,
        Surroundings::default(),
        bare.hm,
    )
}

fn no_osm(_: &MapGeo) -> OsmData {
    OsmData::default()
}

fn drawn_line(v: &Veg) -> Option<f64> {
    drawn_tree_line_m(&v.p, &v.hm, &v.forest)
}

fn wood_below(top_m: f64) -> impl Fn(f64, f64) -> u8 {
    move |_, h| if h < top_m { 10 } else { 30 }
}

#[test]
fn the_drawn_wood_gives_the_tree_line() {
    let line = |heights, top_m| drawn_line(&drawn(project(), heights, wood_below(top_m), no_osm));
    assert_eq!(line((1000.0, 3200.0), 1745.0), Some(1750.0));
    // 400 m below the 2000 m of the profile is the lowest that counts
    assert_eq!(line((1000.0, 3200.0), 1595.0), Some(1600.0));
    assert_eq!(line((1000.0, 3200.0), 1545.0), None);
    // wood to the top, or on all but one step: no line can be seen
    assert_eq!(line((1000.0, 1900.0), 3000.0), None);
    assert_eq!(line((1000.0, 1800.0), 1745.0), None);
    // wood on 10 % of a step makes it one with trees, less does not
    let strip = |east: f64| {
        let code = move |x, h| {
            if h < 1695.0 || (h < 1895.0 && x < east) {
                10
            } else {
                30
            }
        };
        drawn_line(&drawn(project(), (1000.0, 3200.0), code, no_osm))
    };
    assert_eq!(strip(80.0), Some(1700.0));
    assert_eq!(strip(130.0), Some(1900.0));
    // the heights are real ones whatever the height scale
    let mut p = project();
    p.scale.height = 0.5;
    let half = drawn(p, (1000.0, 3200.0), wood_below(1745.0), no_osm);
    assert_eq!(drawn_line(&half), Some(1750.0));
}

/// A closed way around the rectangle from `low` to `high` (map metres), with the tag `key=value`.
fn area(frame: &MapGeo, low: (f64, f64), high: (f64, f64), key: &str, value: &str) -> OsmData {
    let corners = [low, (high.0, low.1), high, (low.0, high.1)];
    let mut osm = OsmData::default();
    for (id, (x, y)) in (1..).zip(corners) {
        let (lat, lon) = frame.to_geo(x, y).unwrap();
        osm.nodes.insert(
            id,
            Node {
                id,
                lat,
                lon,
                tags: BTreeMap::new(),
            },
        );
    }
    let way = Way {
        id: 1,
        nodes: vec![1, 2, 3, 4, 1],
        tags: [(key.to_owned(), value.to_owned())].into(),
    };
    osm.ways.insert(1, way);
    osm
}

#[test]
fn drawn_scrub_is_no_wood() {
    // the land cover sees trees up to 1945 m, and a map draws scrub from about 1745 m up
    let from = 1000.0 * 745.0 / 2200.0;
    let v = drawn(project(), (1000.0, 3200.0), wood_below(1945.0), |frame| {
        area(frame, (0.0, from), (1000.0, 999.0), "natural", "scrub")
    });
    assert_eq!(drawn_line(&v), Some(1750.0));
}

#[test]
fn drawn_wood_does_not_move_own_bands() {
    let mut p = project();
    p.vegetation.bands = vec![BandSetting {
        below_m: 2000.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: [("picea".to_owned(), 1.0)].into(),
        bushes: BTreeMap::new(),
    }];
    let v = drawn(p, (1000.0, 3200.0), wood_below(1745.0), no_osm);
    assert_eq!(drawn_line(&v), None);
}

#[test]
fn a_map_mostly_in_the_eu_keeps_its_bands() {
    let limit = |eu_east: f64| {
        // steps wide enough that the ground east of the EU data still holds 5 ha in each
        let mut v = slope(project(), 1000.0, 2200.0);
        let hm = v.hm.clone();
        let files = vec![
            file(true, move |x, _| if x < eu_east { 0 } else { 255 }),
            file(false, move |x, y| {
                if hm.sample(x, y).height < 1700.0 {
                    80
                } else {
                    0
                }
            }),
        ];
        let cover = tree_cover(&mut v, files, 0.000_02);
        tree_limit_m(&v.p, &cover, &v.hm, &v.forest).unwrap()
    };
    assert_eq!(limit(600.0), None);
    assert_eq!(limit(400.0), Some(1700.0));
    // the EU cells are not looked at: here they hold no tall trees, which would not matter
    assert_eq!(limit(1000.0), None);
}

/// The ground of the belt (its band, at the place) of a grid of 5 m: the effective height and the share of the two
/// belt fills, patch and thicket.
fn belt_points(v: &Veg) -> Vec<(f64, f64, f64)> {
    let input = v.input();
    let wander = Wander::of(&v.p);
    let mut points = Vec::new();
    for i in 0..199 {
        for j in 0..199 {
            let at = (2.5 + f64::from(i) * 5.0, 2.5 + f64::from(j) * 5.0);
            let effective = effective_height_m(&v.hm, &v.p.scale, at, wander);
            let roll = position_roll(wander.seed, at);
            let band = band_index_for(&v.bands, effective, roll);
            if band.and_then(|b| v.bands.get(b)).is_some_and(is_belt) {
                points.push((
                    effective,
                    share_at(&input, "dwarf_pine/patch", at),
                    share_at(&input, "dwarf_pine/thicket", at),
                ));
            }
        }
    }
    points
}

/// The share of the points that lie in a patch (not the few small trees of the Kampfzone).
fn patched(points: &[(f64, f64, f64)]) -> f64 {
    points.iter().filter(|p| p.1 > 0.0).count() as f64 / points.len() as f64
}

fn thickets(points: &[(f64, f64, f64)]) -> f64 {
    points.iter().filter(|p| p.2 >= 1.0).count() as f64 / points.len() as f64
}

#[test]
fn the_assumed_belt_fades_out() {
    let (mut low, mut high) = (Vec::new(), Vec::new());
    let mut below_limit = Vec::new();
    for seed in SEEDS {
        let mut p = project();
        p.vegetation.seed = seed;
        let mut v = slope(p, 1600.0, 2000.0);
        move_tree_line(&mut v, 1700.0);
        measure_belt(&mut v, vec![file(false, |_, _| 0)], Some(1700.0));
        let points = belt_points(&v);
        low.extend(points.iter().filter(|p| (1700.0..1725.0).contains(&p.0)));
        high.extend(points.iter().filter(|p| p.0 >= 1850.0));
        below_limit.extend(points.iter().filter(|p| p.0 < 1700.0).copied());
    }
    println!(
        "assumed belt: {:.3} of {} places 0 to 25 m above, {:.3} of {} from 150 m above",
        patched(&low),
        low.len(),
        patched(&high),
        high.len()
    );
    assert!(low.len() > 1000 && high.len() > 100);
    // the share is that of the places whose band is the belt ([`belt_points`]), picked by effective height, not of all
    // ground: near the band's lower edge the transition gives part of the ground to the forest
    assert!((0.2..=0.4).contains(&patched(&low)), "{}", patched(&low));
    assert!(patched(&high) <= 0.0 && thickets(&high) <= 0.0);
    // below the limit it is no more than at the limit
    assert!(patched(&below_limit) <= 0.4);
}

#[test]
fn the_assumed_belt_is_patchy_and_takes_the_larger_value() {
    let mut v = slope(project(), 1600.0, 2000.0);
    measure_belt(&mut v, vec![file(false, |_, _| 0)], Some(1700.0));
    let m = measured_of(&v);
    let at_limit: Vec<f64> = (0..400)
        .map(|i| {
            let at = (2.5 * f64::from(i), 500.0);
            m.belt_cover(&v.p, at, 1700.0).unwrap()
        })
        .collect();
    let (min, max) = at_limit
        .iter()
        .fold((1.0_f64, 0.0_f64), |(a, b), &c| (a.min(c), b.max(c)));
    assert!(min >= 0.15 - 1.0e-9 && max <= 0.45 + 1.0e-9, "{min} {max}");
    assert!(min < 0.2 && max > 0.4, "{min} {max}");
    // half way up half as much, and nothing from 150 m on
    let at = (500.0, 500.0);
    let cover = |e: f64| m.belt_cover(&v.p, at, e).unwrap();
    assert!((cover(1775.0) - cover(1700.0) / 2.0).abs() < 1.0e-9);
    assert!(cover(1850.0) <= 0.0 && cover(2500.0) <= 0.0);
    assert!((cover(1500.0) - cover(1700.0)).abs() < 1.0e-9);
    assert_eq!(m.belt_cover(&v.p, (f64::NAN, 500.0), 1700.0), None);
    // the data counts where it has more
    measure_belt(&mut v, vec![file(false, |_, _| 50)], Some(1700.0));
    let cover = measured_of(&v).belt_cover(&v.p, at, 1800.0).unwrap();
    assert!((cover - 0.5).abs() < 1.0e-9, "{cover}");
}

#[test]
fn without_the_belt_or_a_limit_the_noise_stays() {
    let mut v = slope(project(), 2180.0, 2180.0);
    measure(&mut v, |_, _| 80);
    assert_eq!(
        measured_of(&v).belt_cover(&v.p, (500.0, 500.0), 2180.0),
        None
    );
    measure_belt(&mut v, vec![file(false, |_, _| 80)], None);
    assert_eq!(
        measured_of(&v).belt_cover(&v.p, (500.0, 500.0), 2180.0),
        None
    );
}

#[test]
fn a_low_growth_measurement_within_5000_m_real_counts() {
    // 10 km real on a map of 1000 m
    let mut p = project();
    p.scale.horizontal = 0.1;
    p.area.real_extent_m = 10_000.0;
    let mut v = slope(p, 2180.0, 2180.0);
    // measured in the west 100 m real only
    let files = vec![file(true, |x, _| if x < 10.0 { 0 } else { 255 })];
    let cover = tree_cover(&mut v, files, 0.000_05);
    let measured = MeasuredCover::new(&v.p, &cover, &v.forest).unwrap();
    v.measured = Some(measured.with_belt(&v.p, &cover, None).unwrap());
    let belt = |x: f64| measured_of(&v).belt_cover(&v.p, (x, 500.0), 2180.0);
    // 4700 m and 5400 m real from the measurement
    assert_eq!(belt(480.0), Some(0.0));
    assert_eq!(belt(550.0), None);
}

#[test]
fn the_belt_cover_is_the_mean_of_25_m_real() {
    let mut v = slope(project(), 2180.0, 2180.0);
    measure_belt(
        &mut v,
        vec![file(true, |x, _| if x < 500.0 { 40 } else { 255 })],
        None,
    );
    let m = measured_of(&v);
    let cover = |x: f64| m.belt_cover(&v.p, (x, 500.0), 2180.0).unwrap();
    // at half scale 25 m real are 12.5 map m; an unmeasured cell counts as 0
    assert!((cover(480.0) - 0.4).abs() < 1.0e-9, "{}", cover(480.0));
    assert!((0.17..=0.23).contains(&cover(500.0)), "{}", cover(500.0));
    assert!((0.04..=0.16).contains(&cover(506.0)), "{}", cover(506.0));
    assert!(cover(520.0) <= 0.0, "{}", cover(520.0));
}

/// The plants of the belt.
fn belt_plants(objects: &[GeneratedObject]) -> Vec<&GeneratedObject> {
    objects
        .iter()
        .filter(|o| o.id.feature.starts_with("dwarf_pine"))
        .collect()
}

/// A flat map of the belt at `real_m` whose EU file says `value` everywhere, with the game's plants.
fn belt_map(real_m: f64, seed: u64, value: u8) -> Veg {
    let mut p = project();
    p.vegetation.seed = seed;
    // at half the height scale
    p.scale.height = 0.5;
    let mut v = slope(p, real_m, real_m).without_belt_plants();
    measure_belt(&mut v, vec![file(true, move |_, _| value)], None);
    v
}

#[test]
fn the_belt_follows_the_eu_down() {
    // 0 %, and the only measurement is far away: the west 40 m real, more than 1 km from the box
    let mut v = belt_map(2050.0, 0, 255);
    measure_belt(
        &mut v,
        vec![file(true, |x, _| if x < 20.0 { 0 } else { 255 })],
        None,
    );
    let objects = v.run(600.0, 0.0, 999.0, 999.0);
    let belt = belt_plants(&objects);
    let far: Vec<_> = belt.iter().filter(|o| o.x > 600.0).collect();
    assert!(far.len() > 10);
    assert!(far.iter().all(|o| v.tag(o).kind == ModelKind::Tree));
    // without data there are patches of bushes there
    v.measured = None;
    let without = v.run(600.0, 0.0, 999.0, 999.0);
    assert!(
        belt_plants(&without)
            .iter()
            .any(|o| v.tag(o).kind == ModelKind::Bush)
    );

    // 20 %
    let points: Vec<_> = SEEDS
        .flat_map(|seed| belt_points(&belt_map(2180.0, seed, 20)))
        .collect();
    println!("belt 20 %: {:.3} of {}", patched(&points), points.len());
    assert!(
        (0.15..=0.25).contains(&patched(&points)),
        "{}",
        patched(&points)
    );
    assert!(thickets(&points) <= 0.0);

    // 80 %: a closed thicket, in the plants too
    let points = belt_points(&belt_map(2180.0, 0, 80));
    assert!(thickets(&points) >= 1.0 && patched(&points) <= 0.0);
    let v = belt_map(2180.0, 0, 80);
    let objects = v.run(300.0, 300.0, 500.0, 500.0);
    let belt = belt_plants(&objects);
    assert!(belt.len() > 500);
    assert!(
        belt.iter()
            .all(|o| o.id.feature.starts_with("dwarf_pine/thicket"))
    );

    // 60 % closes, 59 % does not
    assert!(thickets(&belt_points(&belt_map(2180.0, 0, 60))) >= 1.0);
    let points = belt_points(&belt_map(2180.0, 0, 59));
    assert!(thickets(&points) <= 0.0);
    assert!(
        (0.5..=0.68).contains(&patched(&points)),
        "{}",
        patched(&points)
    );
}

#[test]
fn a_profile_without_thickets_has_patches_of_the_measured_cover() {
    let mut p = project();
    p.vegetation.tree_line_profile = Some(TreeLineProfile::Boreal);
    let mut v = slope(p, 2080.0, 2080.0);
    measure_belt(&mut v, vec![file(true, |_, _| 80)], None);
    let points = belt_points(&v);
    println!("boreal 80 %: {:.3} of {}", patched(&points), points.len());
    assert!(thickets(&points) <= 0.0);
    assert!(
        (0.7..=0.9).contains(&patched(&points)),
        "{}",
        patched(&points)
    );
}

#[test]
fn the_kampfzone_bushes_ask_the_same_patches() {
    // in the Kampfzone outside the patches only trees stand: with 0 % nothing but trees, with 59 % bushes too
    let trees_only = |value: u8| {
        let v = belt_map(2050.0, 0, value);
        let objects = v.run(300.0, 300.0, 500.0, 500.0);
        let belt = belt_plants(&objects);
        assert!(belt.len() > 10);
        belt.iter().all(|o| v.tag(o).kind == ModelKind::Tree)
    };
    assert!(trees_only(0));
    assert!(!trees_only(59));
    // above the highest trees of Hansen the assumed belt has its patches in the Kampfzone too
    let mut v = slope(project(), 1750.0, 1750.0);
    move_tree_line(&mut v, 1700.0);
    measure_belt(&mut v, vec![file(false, |_, _| 0)], Some(1700.0));
    let objects = v.run(300.0, 300.0, 700.0, 700.0);
    let belt = belt_plants(&objects);
    assert!(belt.iter().any(|o| v.tag(o).kind == ModelKind::Bush));
}

#[test]
fn far_from_any_measurement_the_belt_keeps_its_noise() {
    let mut v = slope(project(), 2180.0, 2180.0);
    let without = v.run(300.0, 300.0, 500.0, 500.0);
    assert!(belt_plants(&without).len() > 10);
    measure_belt(&mut v, vec![file(true, |_, _| 255)], None);
    assert_eq!(digest(&v.run(300.0, 300.0, 500.0, 500.0)), digest(&without));
    // Hansen alone, without a limit
    measure_belt(&mut v, vec![file(false, |_, _| 0)], None);
    assert_eq!(digest(&v.run(300.0, 300.0, 500.0, 500.0)), digest(&without));
}

#[test]
fn the_density_multiplies_the_belts_own_plants_where_it_is_measured() {
    // 80 % is a closed thicket, 40 % are patches
    for (value, preset) in [(80, "dwarf_pine/thicket"), (40, "dwarf_pine/patch")] {
        let plants = |density: f64| {
            let mut p = project();
            p.vegetation.density = density;
            let mut v = slope(p, 2260.0, 2260.0).with_belt_plants("flat.p3d", "full.p3d");
            measure_belt(&mut v, vec![file(true, move |_, _| value)], None);
            v.run(0.0, 0.0, 999.0, 999.0)
                .iter()
                .filter(|o| o.id.feature.starts_with(preset))
                .count() as f64
        };
        let one = plants(1.0);
        assert!(one > 1000.0, "{one} plants of {preset}");
        for density in [0.5, 2.0] {
            let ratio = plants(density) / one;
            assert!(
                (0.9 * density..=1.1 * density).contains(&ratio),
                "{preset} at {density}: {ratio:.3}"
            );
        }
    }
}

#[test]
fn hansen_fills_what_the_eu_misses() {
    let mut v = slope(project(), 2180.0, 2180.0).without_belt_plants();
    measure_belt(
        &mut v,
        vec![file(true, |_, _| 0), file(false, |_, _| 70)],
        None,
    );
    let points = belt_points(&v);
    assert!(!points.is_empty() && thickets(&points) >= 1.0);
}

/// Whether each fill as large as the map has a share above 0 at a place in no tile of its area; the places are 1.9 m
/// apart. Returns the number of the tiles of each fill and of its tiles with a share.
fn tiles_of_the_fills(v: &Veg) -> BTreeMap<String, (usize, usize)> {
    let input = v.input();
    let fills = vegetation_fills(&input);
    [
        "forest",
        "forest_edge",
        "undergrowth",
        "scrub",
        "dwarf_pine",
        "dwarf_pine/patch",
        "dwarf_pine/thicket",
    ]
    .into_iter()
    .map(|key| {
        // (without an area the fill has no tile)
        let tiles = fills
            .areas
            .iter()
            .find(|a| a.id == key)
            .map(|a| a.tiles.clone().unwrap())
            .unwrap_or_default();
        let mut with_share = std::collections::BTreeSet::new();
        for (row, col) in (0..526).flat_map(|r| (0..526).map(move |c| (r, c))) {
            let at = (f64::from(col) * 1.9 + 0.3, f64::from(row) * 1.9 + 0.3);
            if share_at(&input, key, at) > 0.0 {
                let tile = ((at.0 / 256.0) as i32, (at.1 / 256.0) as i32);
                assert!(tiles.contains(&tile), "{key} has a share at {at:?}");
                with_share.insert(tile);
            }
        }
        (key.to_owned(), (tiles.len(), with_share.len()))
    })
    .collect()
}

/// A map with a round hill of `top_m` on ground of `foot_m`, a small wood and a small piece of scrub.
fn hill(foot_m: f32, top_m: f32) -> Veg {
    let mut hm = flat_sized(1000.0);
    for (i, h) in hm.h.iter_mut().enumerate() {
        let from_top = ((i % 256) as f32 - 150.0).hypot((i / 256) as f32 - 140.0);
        *h = foot_m + (top_m - foot_m) * (1.0 - from_top / 100.0).max(0.0);
    }
    let cover = |x: f64, y: f64| {
        if (30.0..250.0).contains(&x) && (30.0..250.0).contains(&y) {
            10
        } else if (800.0..840.0).contains(&x) && (100.0..140.0).contains(&y) {
            20
        } else {
            30
        }
    };
    Veg::new(
        project(),
        Some(&cover),
        OsmData::default(),
        Surroundings::default(),
        hm,
    )
}

#[test]
fn the_fills_are_drawn_in_every_tile_where_they_have_a_share() {
    // the noise decides the belt
    let v = hill(1500.0, 2150.0);
    let noise = tiles_of_the_fills(&v);
    println!("noise {noise:?}");
    // the wood ends 6 m before the next tiles: its hedge reaches them and its trees do not
    assert_eq!(noise["forest"].1, 1);
    assert!(noise["forest"].0 <= 4 && noise["forest_edge"].0 <= 4);
    assert_eq!(noise["scrub"], (1, 1));

    // a measured belt with two small patches, one of them a thicket
    let mut v = hill(1500.0, 2250.0);
    let value = |x: f64, y: f64| {
        if (x - 560.0).hypot(y - 480.0) < 30.0 {
            90
        } else if (x - 660.0).hypot(y - 600.0) < 40.0 {
            45
        } else {
            0
        }
    };
    measure_belt(&mut v, vec![file(true, value)], None);
    let measured = tiles_of_the_fills(&v);
    println!("measured {measured:?}");
    for key in ["dwarf_pine/patch", "dwarf_pine/thicket"] {
        let (drawn, with_share) = measured[key];
        assert!(with_share > 0, "{key}");
        assert!(drawn < measured["dwarf_pine"].0, "{key}: {drawn} tiles");
    }

    // the assumed belt above the highest trees
    let mut v = hill(1500.0, 2250.0);
    move_tree_line(&mut v, 1700.0);
    measure_belt(&mut v, vec![file(false, |_, _| 0)], Some(1700.0));
    let assumed = tiles_of_the_fills(&v);
    println!("assumed {assumed:?}");
    assert!(assumed["dwarf_pine/patch"].1 > 0);

    // a map without a belt, a wood or scrub has none of their tiles
    let bare = tiles_of_the_fills(&plain(project(), Some(&|_, _| 30)));
    assert!(bare.values().all(|t| *t == (0, 0)), "{bare:?}");
}

#[test]
fn the_belt_of_one_tile_equals_that_of_the_map() {
    let check = |files: Vec<File>| {
        let mut v = slope(project(), 1700.0, 2000.0);
        move_tree_line(&mut v, 1700.0);
        measure_belt(&mut v, files, Some(1700.0));
        let all = v.run(0.0, 0.0, 999.0, 999.0);
        let inside = |o: &&GeneratedObject| in_square(o.x, o.y, 256.0, 512.0);
        let of_map: Vec<_> = all.iter().filter(inside).cloned().collect();
        let alone = v.run(300.0, 300.0, 500.0, 500.0);
        let of_tile: Vec<_> = alone.iter().filter(inside).cloned().collect();
        assert!(belt_plants(&of_map).len() > 100);
        assert_eq!(digest(&of_map), digest(&of_tile));
    };
    check(vec![
        file(true, |x, _| if x < 450.0 { (x / 5.0) as u8 } else { 255 }),
        file(false, |_, _| 0),
    ]);
    // without low-growth data every place of the belt is the assumed one, with its noise
    check(vec![file(false, |_, _| 0)]);
}

// ---- the patches' own density ----

/// A flat map of the alpine belt at 2180 m real (above the Kampfzone), without data, with the game's plants.
fn open_belt(seed: u64) -> Veg {
    let mut p = project();
    p.vegetation.seed = seed;
    slope(p, 2180.0, 2180.0).without_belt_plants()
}

/// The distance from the middle of the map metre `(x, y)` to the nearest one that is neither patch nor thicket, in real
/// metres at half scale, at most `reach` map metres away (else infinite).
fn to_bare(bare: &[bool], x: usize, y: usize, reach: usize) -> f64 {
    let mut best = f64::INFINITY;
    for j in y.saturating_sub(reach)..=(y + reach).min(999) {
        for i in x.saturating_sub(reach)..=(x + reach).min(999) {
            if bare[j * 1000 + i] {
                best = best.min(2.0 * (i as f64 - x as f64).hypot(j as f64 - y as f64));
            }
        }
    }
    best
}

/// The shares of the patch fill at every map metre of [`open_belt`], and the ones deep inside a patch (30 m real and
/// more from bare ground), on every `step`th metre.
fn patch_shares(input: &VegetationInput<'_>, step: usize) -> (Vec<f64>, Vec<(usize, usize, f64)>) {
    let share = |preset, i: usize| {
        let at = ((i % 1000) as f64 + 0.5, (i / 1000) as f64 + 0.5);
        share_at(input, preset, at)
    };
    let patch: Vec<f64> = (0..1000 * 1000)
        .map(|i| share("dwarf_pine/patch", i))
        .collect();
    let bare: Vec<bool> = (0..1000 * 1000)
        .map(|i| patch[i] <= 0.0 && share("dwarf_pine/thicket", i) <= 0.0)
        .collect();
    let deep = (20..980)
        .step_by(step)
        .flat_map(|y| (20..980).step_by(step).map(move |x| (x, y)))
        .filter(|&(x, y)| patch[y * 1000 + x] > 0.0 && to_bare(&bare, x, y, 15) >= 30.0)
        .map(|(x, y)| (x, y, patch[y * 1000 + x]))
        .collect();
    (patch, deep)
}

/// The factor 2.4, 3.6 or 4.8 of the share of a place deep inside a patch.
fn factor_class(share: f64) -> Option<usize> {
    [2.4, 3.6, 4.8]
        .iter()
        .position(|f| (share * 4.8 - f).abs() <= 0.15)
}

#[test]
fn a_patch_has_the_plants_of_its_factor() {
    let v = open_belt(0);
    let input = v.input();
    let (patch, deep) = patch_shares(&input, 1);
    // a factor of 2.4 to 4.8 is a share of 0.5 to 1 of the candidates, less towards the edge
    // (a few places far from bare ground are thinned too: their distance to the edge is an estimate)
    let full = deep.iter().map(|p| p.2).filter(|&s| s >= 0.45);
    let (min, max) = full
        .clone()
        .fold((1.0_f64, 0.0_f64), |(a, b), s| (a.min(s), b.max(s)));
    let thinned = deep.len() - full.count();
    println!("{thinned} of {} deep places are thinned", deep.len());
    assert!(thinned * 50 < deep.len(), "{thinned} of {}", deep.len());
    assert!(min < 0.6 && max > 0.9 && max <= 1.0, "{min} to {max}");
    // the patches stay where they were: the belt's share of the ground is not the factor's business
    let ground = patch.iter().filter(|&&s| s > 0.0).count() as f64 / patch.len() as f64;
    println!("patches on {ground:.3} of the ground");
    assert!((0.4..=0.65).contains(&ground), "{ground}");
    // the plants per hectare deep inside a patch follow the factor, 400 per hectare times it
    let mut class_of = vec![None; 1000 * 1000];
    let mut metres = [0_usize; 3];
    for &(x, y, s) in &deep {
        class_of[y * 1000 + x] = factor_class(s);
        if let Some(c) = factor_class(s) {
            metres[c] += 1;
        }
    }
    let mut plants = [0_usize; 3];
    for o in v.run(0.0, 0.0, 999.0, 999.0) {
        if o.id.feature.starts_with("dwarf_pine/patch")
            && let Some(c) = class_of[o.y as usize * 1000 + o.x as usize]
        {
            plants[c] += 1;
        }
    }
    for (c, factor) in [2.4, 3.6, 4.8].into_iter().enumerate() {
        let per_ha = plants[c] as f64 / (metres[c] as f64 / 10_000.0);
        println!(
            "factor {factor}: {per_ha:.0} plants per map hectare on {} m2",
            metres[c]
        );
        let wanted = 400.0 * factor;
        assert!(
            (per_ha - wanted).abs() < 0.15 * wanted,
            "factor {factor}: {per_ha}"
        );
    }
}

#[test]
fn one_patch_has_one_factor_and_nothing_else_asks_for_it() {
    let v = open_belt(0);
    let input = v.input();
    let (_, deep) = patch_shares(&input, 4);
    let deep: BTreeMap<(usize, usize), f64> = deep.into_iter().map(|p| ((p.0, p.1), p.2)).collect();
    // the factor belongs to a cell of 80 m real (40 map m): almost every pair of places 4 m apart agrees, and places
    // far apart do not
    let pairs = |gap: usize| {
        deep.iter()
            .filter_map(|(&(x, y), &a)| deep.get(&(x + gap, y)).map(|&b| (a - b).abs()))
            .collect::<Vec<f64>>()
    };
    let (near, far) = (pairs(4), pairs(200));
    let same = near.iter().filter(|&&d| d < 1.0e-12).count();
    let differ = far.iter().filter(|&&d| d > 0.05).count();
    assert!(same * 10 >= near.len() * 8, "{same} of {}", near.len());
    assert!(differ * 10 >= far.len() * 6, "{differ} of {}", far.len());
    // the Kampfzone's single trees and the thickets do not ask for a factor
    let thicket = (0..400)
        .map(|i| share_at(&input, "dwarf_pine/thicket", (2.5 * f64::from(i), 500.0)))
        .collect::<Vec<_>>();
    assert!(
        thicket
            .iter()
            .all(|&s| s <= 0.0 || (s - 1.0).abs() < 1.0e-12)
    );
    let low = slope(project(), 2050.0, 2050.0);
    let singles: Vec<f64> = (0..400)
        .map(|i| share_at(&low.input(), "dwarf_pine", (2.5 * f64::from(i), 500.0)))
        .filter(|&s| s > 0.0)
        .collect();
    assert_ne!(singles, Vec::<f64>::new());
    assert!(singles.iter().all(|&s| (s - 0.05).abs() < 1.0e-12));
}

#[test]
fn a_patch_thins_towards_its_edge() {
    let v = open_belt(0);
    let input = v.input();
    let share =
        |preset, x: usize, y: usize| share_at(&input, preset, (x as f64 + 0.5, y as f64 + 0.5));
    let patch: Vec<f64> = (0..1000 * 1000)
        .map(|i| share("dwarf_pine/patch", i % 1000, i / 1000))
        .collect();
    let bare: Vec<bool> = (0..1000 * 1000)
        .map(|i| patch[i] <= 0.0 && share("dwarf_pine/thicket", i % 1000, i / 1000) <= 0.0)
        .collect();
    // the shares of the patch places at the edge (within 3 m real) and deep inside (30 m real and more)
    let (mut edge, mut deep) = ((0.0, 0_u32), (0.0, 0_u32));
    for y in (20..980).step_by(7) {
        for x in (20..980).step_by(7) {
            let s = patch[y * 1000 + x];
            if s <= 0.0 {
                continue;
            }
            let d = to_bare(&bare, x, y, 15);
            if d <= 3.0 {
                edge = (edge.0 + s, edge.1 + 1);
            } else if d >= 30.0 {
                deep = (deep.0 + s, deep.1 + 1);
            }
        }
    }
    assert!(edge.1 > 200 && deep.1 > 200, "{} and {}", edge.1, deep.1);
    let (edge, deep) = (edge.0 / f64::from(edge.1), deep.0 / f64::from(deep.1));
    println!("share at the edge {edge:.3}, deep inside {deep:.3}");
    assert!(edge < 0.45 * deep, "{edge} at the edge, {deep} inside");
    assert!(edge > 0.1 * deep, "{edge} at the edge, {deep} inside");
}

// ---- the size line ----

/// The value of a file at a real height.
type ByHeight = Box<dyn Fn(f64) -> u8>;

/// The highest trees of `v` by the data of `files` (their value at a place from its real height).
fn highest_of(v: &mut Veg, files: Vec<(bool, ByHeight)>) -> Option<f64> {
    let hm = v.hm.clone();
    let scale = v.p.scale.height;
    let files = files
        .into_iter()
        .map(|(low_growth, value)| {
            let hm = hm.clone();
            file(low_growth, move |x, y| {
                value(f64::from(hm.sample(x, y).height) / scale)
            })
        })
        .collect();
    let cover = tree_cover(v, files, 0.000_02);
    highest_trees_m(&v.p, &cover, &v.hm, &v.forest).unwrap()
}

fn below(top_m: f64) -> ByHeight {
    Box::new(move |h| if h < top_m { 80 } else { 0 })
}

#[test]
fn the_highest_trees_are_found_also_where_the_eu_covers_the_map() {
    let mut v = slope(project(), 1000.0, 2200.0);
    assert_eq!(
        highest_of(&mut v, vec![(true, below(1800.0))]),
        Some(1800.0)
    );
    // data without low growth wins, place by place: dwarf pine is no tall tree
    assert_eq!(
        highest_of(&mut v, vec![(true, below(1900.0)), (false, below(1700.0))]),
        Some(1700.0)
    );
    // where it has no measurement the EU value counts
    assert_eq!(
        highest_of(
            &mut v,
            vec![(true, below(1900.0)), (false, Box::new(|_| 255))]
        ),
        Some(1900.0)
    );
    // no real line, and own bands: none
    assert_eq!(highest_of(&mut v, vec![(true, below(2300.0))]), None);
    assert_eq!(highest_of(&mut v, vec![(true, below(1500.0))]), None);
    v.p.vegetation.bands = vec![BandSetting {
        below_m: 2000.0,
        broadleaved: 0.0,
        density: 1.0,
        trees: [("picea".to_owned(), 1.0)].into(),
        bushes: BTreeMap::new(),
    }];
    assert_eq!(highest_of(&mut v, vec![(true, below(1800.0))]), None);
}

/// A forest on a slope of about 39 degrees from 1450 to 2250 m real, with a random density and the highest trees of a file of the EU that
/// has trees below `top_m` (`None`: no file).
fn forested_slope(p: Project, top_m: Option<f64>) -> Veg {
    let mut v = slope(p, 1450.0, 2250.0);
    v = Veg::new(
        v.p,
        Some(&|x, y| if in_square(x, y, 20.0, 980.0) { 10 } else { 30 }),
        OsmData::default(),
        Surroundings::default(),
        v.hm,
    );
    let Some(top) = top_m else { return v };
    let hm = v.hm.clone();
    // the forest itself is not measured: only the highest trees come from the data
    let unmeasured = tree_cover(&mut v, vec![file(true, |_, _| 255)], 0.000_02);
    let data = tree_cover(
        &mut v,
        vec![file(true, move |x, y| {
            if f64::from(hm.sample(x, y).height) < top {
                80
            } else {
                0
            }
        })],
        0.000_02,
    );
    let measured = MeasuredCover::new(&v.p, &unmeasured, &v.forest).unwrap();
    v.measured = Some(
        measured
            .with_highest_trees(&v.p, &data, &v.hm, &v.forest)
            .unwrap(),
    );
    v
}

/// The covered share and the plants per map hectare of a flat wood at `real_m` with `percent` measured cover and
/// the highest trees of the data at 1800 m where `highest` (else the size line is the tree line of the bands, 2000 m),
/// over the seeds.
fn cover_below_the_size_line(real_m: f32, percent: u8, highest: bool) -> (f64, f64) {
    let mut high = forested_slope(project(), None);
    let hm = high.hm.clone();
    let data = tree_cover(
        &mut high,
        vec![file(true, move |x, y| {
            if f64::from(hm.sample(x, y).height) < 1800.0 {
                80
            } else {
                0
            }
        })],
        0.000_02,
    );
    let make = || {
        let mut v = wood(300.0, 700.0);
        v.hm.h.iter_mut().for_each(|h| *h = real_m);
        v
    };
    let mut base = make();
    measure(&mut base, move |_, _| percent);
    let mut measured = measured_of(&base).clone();
    if highest {
        measured = measured
            .with_highest_trees(&high.p, &data, &high.hm, &high.forest)
            .unwrap();
        assert_eq!(measured.highest_trees_m(), Some(1800.0));
    }
    let runs = run_seeds(make, Some(&measured), 300.0, 700.0);
    let cover = mean_cover(&runs, (350.0, 350.0), (300.0, 300.0));
    let trees: usize = runs
        .iter()
        .map(|(_, objects)| {
            forest_trees(objects)
                .iter()
                .filter(|o| in_square(o.x, o.y, 350.0, 650.0))
                .count()
        })
        .sum();
    (cover, trees as f64 / runs.len() as f64 / 9.0)
}

/// Smaller trees towards the size line stand closer and keep the cover of `percent`: at four heights, with the size line
/// from the highest trees of the data or from the bands (see [`cover_below_the_size_line`]).
fn the_cover_is_kept(percent: u8, highest: bool) {
    let (far, per_ha) = cover_below_the_size_line(700.0, percent, true);
    println!("{percent} %: far below {far:.3} with {per_ha:.0} plants per ha");
    for h in [1500.0_f32, 1650.0, 1750.0, 1850.0] {
        let (cover, per_ha) = cover_below_the_size_line(h, percent, highest);
        println!(
            "{percent} % at {h} m, highest trees {highest}: {cover:.3} with {per_ha:.0} plants per ha"
        );
        // where only small trees stand they reach the cover less exactly
        let within = if highest && h > 1700.0 { 0.10 } else { 0.05 };
        assert!(
            (cover - far).abs() <= within,
            "{percent} % at {h} m: {cover} instead of {far}"
        );
    }
}

// one test per cover and size line, so that they run side by side: together they took 11 minutes of a coverage run

#[test]
fn smaller_trees_keep_a_cover_of_35_percent_towards_the_highest_trees() {
    the_cover_is_kept(35, true);
}

#[test]
fn smaller_trees_keep_a_cover_of_35_percent_towards_the_line_of_the_bands() {
    the_cover_is_kept(35, false);
}

#[test]
fn smaller_trees_keep_a_cover_of_60_percent_towards_the_highest_trees() {
    the_cover_is_kept(60, true);
}

#[test]
fn smaller_trees_keep_a_cover_of_60_percent_towards_the_line_of_the_bands() {
    the_cover_is_kept(60, false);
}

#[test]
fn smaller_trees_keep_a_cover_of_75_percent_towards_the_highest_trees() {
    the_cover_is_kept(75, true);
}

#[test]
fn smaller_trees_keep_a_cover_of_75_percent_towards_the_line_of_the_bands() {
    the_cover_is_kept(75, false);
}

/// A wood on a slope from 1200 to 1650 m real: more than 300 m below the tree line of 2000 m everywhere.
fn low_wood(percent: Option<u8>) -> Veg {
    let v = slope(project(), 1200.0, 1650.0);
    let mut v = Veg::new(
        v.p,
        Some(&|_, y| if y < 600.0 { 10 } else { 30 }),
        OsmData::default(),
        Surroundings::default(),
        v.hm,
    );
    if let Some(percent) = percent {
        measure(&mut v, move |_, _| percent);
    }
    v
}

#[test]
fn far_below_the_size_line_the_plants_stay_where_they_were() {
    // (the digests of 15657668, before trees near the size line stood closer)
    for (percent, expected) in [
        (None, (16053, 16_459_613_839_981_169_636)),
        (Some(60), (11839, 12_685_920_718_368_946_748)),
    ] {
        let v = low_wood(percent);
        assert_eq!(
            digest(&v.run(0.0, 0.0, 999.0, 999.0)),
            expected,
            "{percent:?}"
        );
    }
}

/// The forest trees that stand at an effective height in `range`.
fn trees_at<'a>(
    v: &Veg,
    objects: &'a [GeneratedObject],
    range: std::ops::Range<f64>,
) -> Vec<&'a GeneratedObject> {
    forest_trees(objects)
        .into_iter()
        .filter(|o| {
            range.contains(&effective_height_m(
                &v.hm,
                &v.p.scale,
                (o.x, o.y),
                Wander::of(&v.p),
            ))
        })
        .collect()
}

#[test]
fn trees_are_small_near_the_highest_trees_of_the_data() {
    let v = forested_slope(project(), Some(1800.0));
    assert_eq!(measured_of(&v).highest_trees_m(), Some(1800.0));
    let objects = v.run(0.0, 0.0, 999.0, 999.0);
    let high = trees_at(&v, &objects, 1800.0..1900.0);
    assert!(high.len() > 100, "{}", high.len());
    assert!(high.iter().all(|o| v.tag(o).size == 1));
    // and as small in scale as at a tree line: 0.8 of 0.9 to 1.1
    assert!(high.iter().all(|o| o.scale <= 0.8 * 1.1 + 1.0e-9));
    // without the data the line is the bands': big trees stand there
    let without = forested_slope(project(), None);
    let objects = without.run(0.0, 0.0, 999.0, 999.0);
    assert!(
        trees_at(&without, &objects, 1750.0..1790.0)
            .iter()
            .any(|o| without.tag(o).size > 1)
    );
    // highest trees above the line of the bands leave that line
    let above = forested_slope(project(), Some(2100.0));
    assert_eq!(measured_of(&above).highest_trees_m(), Some(2100.0));
    assert_eq!(
        digest(&above.run(0.0, 0.0, 999.0, 999.0)),
        digest(&without.run(0.0, 0.0, 999.0, 999.0))
    );
}

/// The shares of the sizes 1, 2 and 3 of the forest trees of a flat wood at `real_m` (the tree line is at 2000 m),
/// over the seeds; only the trees at an effective height in `range`.
fn size_shares(real_m: f32, range: std::ops::Range<f64>) -> [f64; 3] {
    let mut count = [0_usize; 3];
    for seed in SEEDS {
        let mut v = wood(300.0, 700.0);
        v.p.vegetation.seed = seed;
        v.hm.h.iter_mut().for_each(|h| *h = real_m);
        let objects = v.run(300.0, 300.0, 700.0, 700.0);
        for o in trees_at(&v, &objects, range.clone()) {
            count[usize::from(v.tag(o).size - 1)] += 1;
        }
    }
    let all: usize = count.iter().sum();
    assert!(all > 500, "{all}");
    count.map(|n| n as f64 / all as f64)
}

#[test]
fn big_trees_get_rarer_towards_the_size_line_and_become_middle_ones() {
    // 1300 m below the line, 525 m below it, 225 m, 100 to 190 m, and above 2000 m less the noise of 60 m
    let any = 0.0..3000.0;
    let far = size_shares(700.0, any.clone());
    let half = size_shares(1475.0, any.clone());
    let near = size_shares(1775.0, 1755.0..1795.0);
    let small = size_shares(1850.0, 1810.0..1900.0);
    let line = size_shares(1980.0, any);
    println!(
        "sizes 1, 2, 3: far {far:.3?}, half {half:.3?}, near {near:.3?}, at the line {line:.3?}"
    );
    assert!(far[2] > 0.3, "{far:?}");
    // the chance of 0.5: half of the big trees are middle ones, the small ones stay as many
    assert!((half[2] - far[2] / 2.0).abs() < 0.07, "{half:?} of {far:?}");
    assert!((half[0] - far[0]).abs() < 0.07, "{half:?} of {far:?}");
    assert!(
        (half[1] - far[1] - far[2] / 2.0).abs() < 0.07,
        "{half:?} of {far:?}"
    );
    // the last 250 m: no big tree, and the small ones are not more than far down
    assert!(near[2] <= 0.0, "{near:?}");
    assert!((near[0] - far[0]).abs() < 0.07, "{near:?} of {far:?}");
    // the last 200 m and above: only small ones
    assert!((small[0] - 1.0).abs() < 1.0e-12, "{small:?}");
    assert!((line[0] - 1.0).abs() < 1.0e-12, "{line:?}");
}

/// The share of pines among the needleleaved forest trees of a flat wood at `real_m` of the map that `change`
/// changed, over the seeds.
fn pine_share(real_m: f32, change: impl Fn(Project) -> Veg) -> f64 {
    let (mut pines, mut needles) = (0_usize, 0_usize);
    for seed in SEEDS {
        let mut p = project();
        p.vegetation.seed = seed;
        let mut v = change(p);
        v.hm.h.iter_mut().for_each(|h| *h = real_m);
        let objects = v.run(300.0, 300.0, 700.0, 700.0);
        for o in forest_trees(&objects) {
            let t = v.tag(o);
            if t.leaf == Leaf::Needleleaved {
                needles += 1;
                pines += usize::from(t.species.starts_with("pinus"));
            }
        }
    }
    assert!(needles > 200, "{needles}");
    pines as f64 / needles as f64
}

fn wood_of(p: Project) -> Veg {
    plain(
        p,
        Some(&|x, y| {
            if in_square(x, y, 300.0, 700.0) {
                10
            } else {
                30
            }
        }),
    )
}

#[test]
fn needle_trees_become_pines_towards_the_size_line() {
    // 600 m below the line of 2000 m, 250 m and at it (the noise of the tree line is 60 m either way)
    let [far, half, line] = [1400.0, 1750.0, 1990.0].map(|h| pine_share(h, wood_of));
    println!(
        "pines among the needle trees: {far:.3} at 600 m, {half:.3} at 250 m, {line:.3} at the line"
    );
    assert!(far <= 0.0, "{far}");
    assert!((half - 0.4).abs() < 0.08, "{half}");
    assert!((line - 0.8).abs() < 0.08, "{line}");
    // the bands of a project win
    let own = |mut p: Project| {
        p.vegetation.bands = vec![BandSetting {
            below_m: 2000.0,
            broadleaved: 0.0,
            density: 1.0,
            trees: [("picea".to_owned(), 1.0)].into(),
            bushes: BTreeMap::new(),
        }];
        wood_of(p)
    };
    assert!(pine_share(1990.0, own) <= 0.0);
    // a species that OpenStreetMap names wins
    let named = |p: Project| {
        let mut v = calibration_forest("Picea abies");
        v.p.vegetation.seed = p.vegetation.seed;
        v
    };
    assert!(pine_share(1900.0, named) <= 0.0);
    // the boreal profile keeps its trees
    let boreal = |mut p: Project| {
        p.vegetation.tree_line_profile = Some(TreeLineProfile::Boreal);
        wood_of(p)
    };
    assert!(pine_share(1990.0, boreal) <= 0.0);
}

/// The share of pines among the needleleaved trees that the fill `id` (a mapped tree or row with its tags) plants on
/// a flat meadow at 1990 m, at the tree line.
fn mapped_pine_share(id: &str) -> f64 {
    let mut v = wood_of(project());
    v.hm.h.iter_mut().for_each(|h| *h = 1990.0);
    let input = v.input();
    let mut preset = project_presets(&v.p)[id.split('/').next().unwrap()].clone();
    id.clone_into(&mut preset.id);
    let (mut pines, mut needles) = (0_usize, 0_usize);
    for i in 0..2000_u32 {
        let at = (f64::from(i % 50) * 19.0, f64::from(i / 50) * 23.0);
        let r = f64::from(i) * 0.618_033_988_749_894_9 % 1.0;
        if let Some(model) = choose_model(&input, &preset, at, r) {
            let t = &v.tags[&model];
            if t.leaf == Leaf::Needleleaved {
                needles += 1;
                pines += usize::from(t.species.starts_with("pinus"));
            }
        }
    }
    assert!(needles > 300, "{id}: {needles}");
    pines as f64 / needles as f64
}

#[test]
fn a_species_without_a_model_counts_as_untagged_for_the_pines() {
    let area = |species: &'static str| {
        move |p: Project| {
            let mut v = calibration_forest(species);
            v.p.vegetation.seed = p.vegetation.seed;
            v
        }
    };
    let untagged = pine_share(1990.0, wood_of);
    let unknown = pine_share(1990.0, area("Abies alba"));
    assert!((unknown - untagged).abs() < 0.08, "{unknown} of {untagged}");
    assert!(pine_share(1990.0, area("Picea abies")) <= 0.0);
    for kind in ["single_tree", "tree_row"] {
        let untagged = mapped_pine_share(&format!("{kind}/needleleaved"));
        let unknown = mapped_pine_share(&format!("{kind}/abiesalba,needleleaved"));
        println!("{kind}: {unknown:.3} of {untagged:.3}");
        assert!(untagged > 0.7, "{untagged}");
        assert!((unknown - untagged).abs() < 0.08, "{unknown} of {untagged}");
        let named = mapped_pine_share(&format!("{kind}/piceaabies,needleleaved"));
        assert!(named <= 0.0, "{named}");
    }
}

/// The larches and spruces of the belt's fill `preset` on a flat belt at 2050 m, with the default bands or the same
/// ones written into the project (which keeps every species).
fn larches_and_spruces(preset: &str, own: bool) -> usize {
    let mut p = project();
    if own {
        p.vegetation.bands = default_bands_for(Climate::Temperate, TreeLineProfile::Alpine)
            .into_iter()
            .map(|b| BandSetting {
                below_m: b.below_m,
                broadleaved: b.broadleaved,
                density: b.density,
                trees: b.trees.into_iter().collect(),
                bushes: b.bushes.into_iter().collect(),
            })
            .collect();
    }
    let v = slope(p, 2050.0, 2050.0).without_belt_plants();
    v.run(0.0, 0.0, 999.0, 999.0)
        .iter()
        .filter(|o| o.id.feature.starts_with(preset))
        .map(|o| v.tag(o))
        .filter(|t| {
            t.kind == ModelKind::Tree
                && t.leaf == Leaf::Needleleaved
                && !t.species.starts_with("pinus")
        })
        .count()
}

#[test]
fn the_kampfzone_trees_of_patches_and_thickets_become_pines_too() {
    // above the size line 8 of 10 needle trees are pines
    for preset in ["dwarf_pine/patch", "dwarf_pine/thicket"] {
        let kept = larches_and_spruces(preset, false);
        let all = larches_and_spruces(preset, true);
        println!("{preset}: {kept} of {all} larches and spruces stay");
        assert!(all > 300, "{preset}: {all}");
        let share = kept as f64 / all as f64;
        assert!((0.15..=0.25).contains(&share), "{preset}: {share}");
    }
}

#[test]
fn the_boreal_profile_ignores_the_highest_trees() {
    let mut p = project();
    p.vegetation.tree_line_profile = Some(TreeLineProfile::Boreal);
    let with = forested_slope(p.clone(), Some(1800.0));
    let without = forested_slope(p, None);
    assert_eq!(
        digest(&with.run(0.0, 0.0, 999.0, 999.0)),
        digest(&without.run(0.0, 0.0, 999.0, 999.0))
    );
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
