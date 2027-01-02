// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The seeded random stream and the fills of the vegetation.

#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_arguments,
    reason = "test helper code; grids and counts are small"
)]

use naves_core::fill::{hash_of, rng_for};
use rand_core::Rng;

#[test]
fn rng_for_is_stable() {
    // Pinned: a change of these values changes every forest of every map built with the same seed.
    let mut rng = rng_for(7, &["forest"], (3, -2));
    let first: Vec<u64> = (0..4).map(|_| rng.next_u64()).collect();
    assert_eq!(
        first,
        [
            8_741_107_916_571_374_383,
            11_964_063_293_390_594_223,
            1_069_598_714_709_646_979,
            1_094_349_559_829_761_036
        ]
    );
}

#[test]
fn rng_for_differs_by_tile_and_part() {
    let draw = |seed, parts: &[&str], tile| rng_for(seed, parts, tile).next_u64();
    let base = draw(7, &["forest"], (3, -2));
    assert_eq!(base, draw(7, &["forest"], (3, -2)));
    assert_ne!(base, draw(7, &["forest"], (3, -1)));
    assert_ne!(base, draw(7, &["forest"], (-2, 3)));
    assert_ne!(base, draw(7, &["scrub"], (3, -2)));
    assert_ne!(base, draw(8, &["forest"], (3, -2)));
    // Parts are separated: ["ab", "c"] is not ["a", "bc"].
    assert_ne!(draw(7, &["ab", "c"], (0, 0)), draw(7, &["a", "bc"], (0, 0)));
}

#[test]
fn hash_of_depends_on_every_input() {
    let h = hash_of(1, &["x"], (0, 0), 0);
    assert_eq!(h, hash_of(1, &["x"], (0, 0), 0));
    assert_ne!(h, hash_of(1, &["x"], (0, 0), 1));
    assert_ne!(h, hash_of(2, &["x"], (0, 0), 0));
    assert_ne!(h, hash_of(1, &["y"], (0, 0), 0));
    assert_ne!(h, hash_of(1, &["x"], (1, 0), 0));
}

// ---- the fill ----

use std::collections::BTreeMap;
use std::str::FromStr;

use naves_core::fill::{
    CrownSpacing, FillArea, FillContext, FillLine, FillMode, FillPoint, FillPreset, Form,
    StandSpacing, TILE_M, fill, weighted,
};
use naves_core::heightmap::Heightmap;
use naves_core::objects::{GeneratedObject, ObjectId};
use naves_core::stop::Stop;

fn flat(size_m: f64) -> Heightmap {
    ramp_map(size_m, 0.0)
}

/// A ground rising towards the east with the given slope in degrees.
fn ramp_map(size_m: f64, slope_deg: f64) -> Heightmap {
    let cell = 16.0_f32;
    let n = (size_m / f64::from(cell)).ceil() as u32 + 1;
    let rise = slope_deg.to_radians().tan() as f32;
    let h = (0..n * n).map(|i| (i % n) as f32 * cell * rise).collect();
    Heightmap {
        size: n,
        cell_m: cell,
        h,
    }
}

fn preset(spacing: f64, density: f64) -> FillPreset {
    FillPreset {
        id: "forest".into(),
        form: Form::Tree,
        models: vec![("a.p3d".into(), 1.0), ("b.p3d".into(), 1.0)],
        spacing_m: spacing,
        density_per_ha: density,
        max_slope_deg: 45.0,
        half_density_from_deg: 35.0,
        at_max_slope: None,
        scale: (0.9, 1.1),
        tilt_deg: 0.0,
        crowns: false,
    }
}

fn presets(p: FillPreset) -> BTreeMap<String, FillPreset> {
    BTreeMap::from([("forest".to_string(), p)])
}

fn square(id: &str, x0: f64, y0: f64, x1: f64, y1: f64, factor: f64, mode: FillMode) -> FillArea {
    FillArea {
        id: id.into(),
        rings: vec![vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]],
        preset: "forest".into(),
        density_factor: factor,
        mode,
        tiles: None,
    }
}

struct Setup {
    hm: Heightmap,
    presets: BTreeMap<String, FillPreset>,
    density: f64,
}

impl Setup {
    fn new(map: f64, p: FillPreset) -> Self {
        Setup {
            hm: flat(map),
            presets: presets(p),
            density: 1.0,
        }
    }

    fn run(
        &self,
        map: f64,
        blocked: &(dyn Fn((f64, f64), Form) -> bool + Sync),
        share: &(dyn Fn(&str, (f64, f64)) -> f64 + Sync),
        areas: &[FillArea],
        lines: &[FillLine],
        points: &[FillPoint],
        tiles: Option<&[(i32, i32)]>,
    ) -> Vec<GeneratedObject> {
        let choose = |p: &FillPreset, _at, r| weighted(&p.models, r);
        let ctx = FillContext {
            seed: 11,
            density: self.density,
            map_size_m: map,
            heightmap: &self.hm,
            presets: &self.presets,
            blocked,
            share,
            choose: &choose,
            crowns: None,
            stop: Stop::NEVER,
        };
        fill(&ctx, areas, lines, points, tiles)
    }

    fn areas(&self, map: f64, areas: &[FillArea]) -> Vec<GeneratedObject> {
        self.run(map, &|_, _| false, &|_, _| 1.0, areas, &[], &[], None)
    }
}

fn dist(a: &GeneratedObject, b: &GeneratedObject) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn in_box(o: &GeneratedObject, b: (f64, f64, f64, f64)) -> bool {
    o.x >= b.0 && o.x < b.2 && o.y >= b.1 && o.y < b.3
}

#[test]
fn poisson_spacing_holds() {
    let s = Setup::new(1024.0, preset(5.0, 10_000.0));
    let objects = s.areas(
        1024.0,
        &[square("f", 0.0, 0.0, 1024.0, 1024.0, 1.0, FillMode::Add)],
    );
    assert!(objects.len() > 3000, "{}", objects.len());
    let mut sorted: Vec<&GeneratedObject> = objects.iter().collect();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
    for (i, a) in sorted.iter().enumerate() {
        for b in sorted[i + 1..].iter().take_while(|b| b.x - a.x < 5.0) {
            assert!(dist(a, b) >= 5.0, "{a:?} {b:?} are {} apart", dist(a, b));
        }
    }
}

#[test]
fn density_is_met_within_5_percent() {
    let map = 2048.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let objects = s.areas(map, &[square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add)]);
    let want = 150.0 * map * map / 10_000.0;
    let got = objects.len() as f64;
    assert!(
        (got - want).abs() < want * 0.05,
        "{got} objects, wanted {want}"
    );
}

#[test]
fn output_is_identical_across_runs_and_thread_counts() {
    let map = 1024.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let areas = [
        square("f", 100.0, 100.0, 900.0, 900.0, 1.0, FillMode::Add),
        square("g", 300.0, 300.0, 700.0, 1000.0, 0.7, FillMode::Add),
    ];
    let with = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| s.areas(map, &areas))
    };
    let one = with(1);
    assert_ne!(one.len(), 0);
    assert_eq!(one, with(1));
    assert_eq!(one, with(4));
    // Sorted by tile.
    let tiles: Vec<(i32, i32)> = one
        .iter()
        .map(|o| ((o.x / TILE_M) as i32, (o.y / TILE_M) as i32))
        .collect();
    assert!(tiles.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn a_change_moves_only_the_tile_and_its_neighbours() {
    let map = 1536.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let base = square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add);
    let before = s.areas(map, std::slice::from_ref(&base));
    // A hole in tile (2, 3) only.
    let hole = square("h", 540.0, 800.0, 560.0, 820.0, 1.0, FillMode::Clear);
    let after = s.areas(map, &[base, hole]);
    let removed: Vec<&GeneratedObject> = before.iter().filter(|o| !after.contains(o)).collect();
    assert_ne!(removed.len(), 0);
    assert_eq!(
        removed.len(),
        before.len() - after.len(),
        "nothing may be added"
    );
    for o in removed {
        let t = ((o.x / TILE_M) as i32, (o.y / TILE_M) as i32);
        assert!(
            (t.0 - 2).abs() <= 1 && (t.1 - 3).abs() <= 1,
            "{o:?} in tile {t:?}"
        );
    }
}

#[test]
fn nothing_where_blocked() {
    let map = 512.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let area = square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add);
    let blocked = |at: (f64, f64), _: Form| at.0 > 200.0 && at.0 < 300.0;
    let objects = s.run(map, &blocked, &|_, _| 1.0, &[area], &[], &[], None);
    assert!(objects.len() > 500);
    assert!(objects.iter().all(|o| !(o.x > 200.0 && o.x < 300.0)));
}

#[test]
fn clear_wins_over_add() {
    let map = 512.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let objects = s.areas(
        map,
        &[
            square("clear", 100.0, 100.0, 300.0, 300.0, 1.0, FillMode::Clear),
            square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add),
        ],
    );
    assert!(objects.len() > 500);
    assert!(
        objects
            .iter()
            .all(|o| !in_box(o, (100.0, 100.0, 300.0, 300.0)))
    );
}

#[test]
fn overlapping_add_factors_multiply() {
    let map = 2048.0;
    let s = Setup::new(map, preset(5.0, 200.0));
    // a: x 0..1536, b: x 512..2048, both 0.5; one hectare is 10 000 m².
    let objects = s.areas(
        map,
        &[
            square("a", 0.0, 0.0, 1536.0, map, 0.5, FillMode::Add),
            square("b", 512.0, 0.0, map, map, 0.5, FillMode::Add),
        ],
    );
    let density = |x0: f64, x1: f64| {
        let n = objects.iter().filter(|o| o.x >= x0 && o.x < x1).count() as f64;
        n / ((x1 - x0) * map / 10_000.0)
    };
    let (only_a, both, only_b) = (
        density(0.0, 512.0),
        density(512.0, 1536.0),
        density(1536.0, map),
    );
    assert!((only_a - 100.0).abs() < 8.0, "{only_a}");
    assert!((only_b - 100.0).abs() < 8.0, "{only_b}");
    assert!((both - 50.0).abs() < 5.0, "{both}");
}

#[test]
fn share_thins_towards_zero() {
    let map = 1024.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let area = [square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add)];
    let share = |_: &str, at: (f64, f64)| (1.0 - at.0 / map).clamp(0.0, 1.0);
    let objects = s.run(map, &|_, _| false, &share, &area, &[], &[], None);
    let count = |x0: f64, x1: f64| objects.iter().filter(|o| o.x >= x0 && o.x < x1).count();
    let (west, middle, east) = (count(0.0, 256.0), count(384.0, 640.0), count(768.0, 1024.0));
    assert!(west > middle && middle > east, "{west} {middle} {east}");
    assert!(objects.iter().all(|o| o.x < map - 1.0));
    assert!((west as f64) > 2.5 * east as f64);
    let none = s.run(map, &|_, _| false, &|_, _| 0.0, &area, &[], &[], None);
    assert_eq!(none.len(), 0);
}

#[test]
fn slope_rules_drop_and_halve() {
    let map = 1024.0;
    let area = [square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add)];
    let count_at = |slope: f64| {
        let mut s = Setup::new(map, preset(5.0, 150.0));
        s.hm = ramp_map(map, slope);
        s.areas(map, &area).len() as f64
    };
    let (flat_n, gentle, steep_ok, too_steep) = (
        count_at(0.0),
        count_at(20.0),
        count_at(40.0),
        count_at(46.0),
    );
    assert!((gentle / flat_n - 1.0).abs() < 0.03, "{gentle} vs {flat_n}");
    assert!(
        (steep_ok / flat_n - 0.5).abs() < 0.04,
        "{steep_ok} vs {flat_n}"
    );
    assert!(too_steep < 1.0);
}

/// The preset `p` with the whole density to 40 degrees, falling to a quarter at 60.
fn to_60_degrees(p: FillPreset) -> FillPreset {
    FillPreset {
        max_slope_deg: 60.0,
        half_density_from_deg: 40.0,
        at_max_slope: Some(0.25),
        ..p
    }
}

#[test]
fn the_density_falls_evenly_to_its_least_on_the_steepest_slope() {
    let map = 1024.0;
    let area = [square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add)];
    let count_at = |slope: f64| {
        let mut s = Setup::new(map, to_60_degrees(preset(5.0, 150.0)));
        s.hm = ramp_map(map, slope);
        s.areas(map, &area).len() as f64
    };
    let flat = count_at(0.0);
    for (slope, share) in [(39.0, 1.0), (45.0, 0.8125), (50.0, 0.625), (59.9, 0.25)] {
        let found = count_at(slope) / flat;
        assert!((found - share).abs() < 0.04, "{found} at {slope} degrees");
    }
    assert!(count_at(60.5) < 1.0);
}

#[test]
fn lines_place_at_intervals_with_jitter() {
    let map = 1024.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let line = FillLine {
        id: "hedge".into(),
        points: vec![(100.0, 100.0), (400.0, 100.0), (400.0, 400.0)],
        preset: "forest".into(),
        interval_m: 8.0,
        side_jitter_m: 1.0,
    };
    let objects = s.run(
        map,
        &|_, _| false,
        &|_, _| 1.0,
        &[],
        std::slice::from_ref(&line),
        &[],
        None,
    );
    // 600 m of line, one object at the start and one every 8 m: 0..=75.
    assert_eq!(objects.len(), 76);
    // Along the first leg the objects alternate between y = 101 and y = 99 (to the left, then the right).
    let first: Vec<&GeneratedObject> = objects
        .iter()
        .filter(|o| o.x < 400.5 && o.y < 150.0)
        .collect();
    for (k, o) in first.iter().enumerate().take(6) {
        let n = o.id.slot as usize;
        assert!((o.x - (100.0 + 8.0 * n as f64)).abs() < 1e-9);
        assert!(
            (o.y - if n.is_multiple_of(2) { 101.0 } else { 99.0 }).abs() < 1e-9,
            "{k} {o:?}"
        );
    }
    // Blocked ones are left out; the numbering of the others stays.
    let blocked = |at: (f64, f64), _: Form| at.0 > 150.0 && at.0 < 250.0 && at.1 < 200.0;
    let fewer = s.run(map, &blocked, &|_, _| 1.0, &[], &[line], &[], None);
    assert!(fewer.len() < objects.len() && fewer.len() > 50);
    assert!(fewer.iter().all(|o| objects.contains(o)));
    // A point is one object, unless blocked.
    let point = FillPoint {
        id: "p".into(),
        at: (500.5, 20.5),
        preset: "forest".into(),
    };
    let one = s.run(
        map,
        &|_, _| false,
        &|_, _| 1.0,
        &[],
        &[],
        std::slice::from_ref(&point),
        None,
    );
    assert_eq!((one.len(), one[0].x, one[0].y), (1, 500.5, 20.5));
    let none = s.run(map, &|_, _| true, &|_, _| 1.0, &[], &[], &[point], None);
    assert_eq!(none.len(), 0);
}

#[test]
fn a_self_intersecting_area_fills_by_even_odd_and_does_not_panic() {
    let map = 512.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    // A bow tie: the two triangles are inside, the crossing at (256, 256).
    let bow = FillArea {
        id: "bow".into(),
        rings: vec![vec![(0.0, 0.0), (512.0, 512.0), (512.0, 0.0), (0.0, 512.0)]],
        preset: "forest".into(),
        density_factor: 1.0,
        mode: FillMode::Add,
        tiles: None,
    };
    let objects = s.areas(map, &[bow]);
    assert_ne!(objects.len(), 0);
    // The triangles left and right of the crossing are inside, the ones above and below are not.
    assert!(
        objects
            .iter()
            .all(|o| (o.x - 256.0).abs() >= (o.y - 256.0).abs() - 1e-9)
    );
    assert!(objects.iter().any(|o| o.x < 100.0));
    assert!(objects.iter().any(|o| o.x > 400.0));
    // Degenerate rings and non-finite points do not panic.
    let weird = FillArea {
        id: "w".into(),
        rings: vec![
            vec![],
            vec![(1.0, 1.0)],
            vec![(f64::NAN, 0.0), (f64::INFINITY, 5.0), (3.0, f64::NAN)],
        ],
        preset: "forest".into(),
        density_factor: f64::NAN,
        mode: FillMode::Add,
        tiles: None,
    };
    let _ = s.areas(map, &[weird]);
}

#[test]
fn fill_streams_per_tile() {
    let map = 4096.0;
    let s = Setup::new(map, preset(4.0, 250.0));
    let area = [square("forest", 0.0, 0.0, map, map, 1.0, FillMode::Add)];
    let nine_tiles = (9.0 * 250.0 * TILE_M * TILE_M / 10_000.0) as usize;
    let mut all = Vec::new();
    for tx in 0..16 {
        for ty in 0..16 {
            let one = s.run(
                map,
                &|_, _| false,
                &|_, _| 1.0,
                &area,
                &[],
                &[],
                Some(&[(tx, ty)]),
            );
            assert!(
                one.len() <= nine_tiles,
                "{} objects for tile ({tx}, {ty})",
                one.len()
            );
            assert!(
                one.iter()
                    .all(|o| (o.x / TILE_M) as i32 == tx && (o.y / TILE_M) as i32 == ty)
            );
            all.extend(one);
        }
    }
    // About 250 per hectare of 1678 ha.
    assert!(
        (all.len() as f64 - 250.0 * map * map / 10_000.0).abs()
            < 0.05 * 250.0 * map * map / 10_000.0
    );
    // The tiles one at a time are the tiles of one call.
    assert_eq!(all, s.areas(map, &area));
}

#[test]
fn an_area_with_a_set_of_tiles_is_drawn_in_those_tiles_only() {
    let map = 1024.0;
    let s = Setup::new(map, preset(4.0, 250.0));
    let whole = square("forest", 0.0, 0.0, map, map, 1.0, FillMode::Add);
    let mut some = whole.clone();
    some.tiles = Some(std::collections::BTreeSet::from([(1, 1), (2, 1), (3, 3)]));
    let all = s.areas(map, std::slice::from_ref(&whole));
    let limited = s.areas(map, std::slice::from_ref(&some));
    let want: Vec<_> = all
        .iter()
        .filter(|o| {
            [(1, 1), (2, 1), (3, 3)].contains(&((o.x / TILE_M) as i32, (o.y / TILE_M) as i32))
        })
        .cloned()
        .collect();
    assert!(
        want.len() > 500,
        "{} objects in the three tiles",
        want.len()
    );
    // the same objects (ids, places, models, scales) as the whole area has there, and none elsewhere
    assert_eq!(limited, want);
    // asking for tiles outside the set gives nothing
    let outside = s.run(
        map,
        &|_, _| false,
        &|_, _| 1.0,
        std::slice::from_ref(&some),
        &[],
        &[],
        Some(&[(0, 0), (3, 2)]),
    );
    assert_eq!(outside, []);
}

#[test]
fn only_the_asked_tiles_are_filled() {
    let map = 1024.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let area = [square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add)];
    let some = s.run(
        map,
        &|_, _| false,
        &|_, _| 1.0,
        &area,
        &[],
        &[],
        Some(&[(2, 1), (0, 0), (2, 1), (9, 9), (-1, 0)]),
    );
    assert_ne!(some.len(), 0);
    assert!(some.iter().all(|o| matches!(
        ((o.x / TILE_M) as i32, (o.y / TILE_M) as i32),
        (2, 1) | (0, 0)
    )));
    let everything = s.areas(map, &area);
    assert!(some.iter().all(|o| everything.contains(o)));
}

#[test]
fn fill_ids_round_trip_through_object_id() {
    let map = 512.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let objects = s.areas(
        map,
        &[square("wald/ost", 0.0, 0.0, map, map, 1.0, FillMode::Add)],
    );
    assert_ne!(objects.len(), 0);
    for o in &objects {
        assert_eq!(o.id.preset, "veg");
        assert!(o.id.feature.starts_with("wald/ost:"));
        let text = o.id.to_string();
        assert_eq!(ObjectId::from_str(&text).unwrap(), o.id);
    }
    let mut ids: Vec<&ObjectId> = objects.iter().map(|o| &o.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), objects.len());
}

#[test]
fn weighted_picks_in_proportion() {
    let models = vec![
        ("a".to_string(), 1.0),
        ("b".to_string(), 3.0),
        ("c".to_string(), 0.0),
    ];
    assert_eq!(weighted(&models, 0.0).as_deref(), Some("a"));
    assert_eq!(weighted(&models, 0.24).as_deref(), Some("a"));
    assert_eq!(weighted(&models, 0.26).as_deref(), Some("b"));
    assert_eq!(weighted(&models, 1.0).as_deref(), Some("b"));
    assert_eq!(weighted(&[], 0.5), None);
    assert_eq!(weighted(&[("x".into(), 0.0)], 0.5), None);
}

#[test]
fn non_finite_input_places_nothing() {
    let map = 512.0;
    let mut s = Setup::new(map, preset(5.0, 150.0));
    let full = square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add);
    assert_ne!(s.areas(map, std::slice::from_ref(&full)).len(), 0);
    // A NaN factor or density is no density at all, not full density.
    let nan_factor = square("f", 0.0, 0.0, map, map, f64::NAN, FillMode::Add);
    assert_eq!(s.areas(map, &[nan_factor]).len(), 0);
    s.density = f64::NAN;
    assert_eq!(s.areas(map, std::slice::from_ref(&full)).len(), 0);
    s.density = 1.0;
    // A ground of NaN heights has no slope to judge: nothing grows on it.
    let mut nan_ground = Setup::new(map, preset(5.0, 150.0));
    nan_ground.hm.h.fill(f32::NAN);
    assert_eq!(nan_ground.areas(map, &[full]).len(), 0);
    // NaN and infinite positions of points and lines never reach the output.
    let points = [
        FillPoint {
            id: "p1".into(),
            at: (f64::NAN, 5.0),
            preset: "forest".into(),
        },
        FillPoint {
            id: "p2".into(),
            at: (5.0, f64::INFINITY),
            preset: "forest".into(),
        },
    ];
    let line = FillLine {
        id: "l".into(),
        points: vec![(10.0, 10.0), (200.0, 10.0)],
        preset: "forest".into(),
        interval_m: 8.0,
        side_jitter_m: f64::NAN,
    };
    let objects = s.run(map, &|_, _| false, &|_, _| 1.0, &[], &[line], &points, None);
    assert!(
        objects.iter().all(|o| o.x.is_finite() && o.y.is_finite()),
        "{objects:?}"
    );
    let asked = s.run(
        map,
        &|_, _| false,
        &|_, _| 1.0,
        &[],
        &[],
        &points,
        Some(&[(0, 0)]),
    );
    assert_eq!(asked.len(), 0);
}

#[test]
fn lines_and_points_respect_clear_areas() {
    let map = 1024.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let cut = square("cut", 200.0, 0.0, 300.0, 200.0, 1.0, FillMode::Clear);
    let line = FillLine {
        id: "hedge".into(),
        points: vec![(100.0, 100.0), (400.0, 100.0)],
        preset: "forest".into(),
        interval_m: 8.0,
        side_jitter_m: 1.0,
    };
    let points = [
        FillPoint {
            id: "in".into(),
            at: (250.0, 50.0),
            preset: "forest".into(),
        },
        FillPoint {
            id: "out".into(),
            at: (350.0, 50.0),
            preset: "forest".into(),
        },
    ];
    let objects = s.run(
        map,
        &|_, _| false,
        &|_, _| 1.0,
        &[cut],
        &[line],
        &points,
        None,
    );
    assert!(
        objects
            .iter()
            .all(|o| !in_box(o, (200.0, 0.0, 300.0, 200.0)))
    );
    assert!(objects.iter().any(|o| o.id.feature.starts_with("out:")));
    assert!(
        objects
            .iter()
            .any(|o| o.x > 300.0 && o.y < 150.0 && o.id.feature.starts_with("hedge:"))
    );
    assert!(
        objects
            .iter()
            .any(|o| o.x < 200.0 && o.id.feature.starts_with("hedge:"))
    );
}

#[test]
fn a_single_tile_call_looks_only_at_its_tile() {
    use std::sync::Mutex;
    let map = 2048.0;
    let s = Setup::new(map, preset(5.0, 150.0));
    let area = square("f", 0.0, 0.0, map, map, 1.0, FillMode::Add);
    let line = FillLine {
        id: "hedge".into(),
        points: vec![(0.0, 10.0), (map - 1.0, 10.0), (map - 1.0, map - 1.0)],
        preset: "forest".into(),
        interval_m: 2.0,
        side_jitter_m: 1.0,
    };
    let points: Vec<FillPoint> = (0..8)
        .map(|i| FillPoint {
            id: format!("p{i}"),
            at: (100.0 + 250.0 * f64::from(i), 700.0),
            preset: "forest".into(),
        })
        .collect();
    let seen = Mutex::new(Vec::new());
    let blocked = |at: (f64, f64), _: Form| {
        seen.lock().unwrap().push(at);
        false
    };
    let tile = (3, 0);
    let objects = s.run(
        map,
        &blocked,
        &|_, _| 1.0,
        std::slice::from_ref(&area),
        std::slice::from_ref(&line),
        &points,
        Some(&[tile]),
    );
    assert_ne!(objects.len(), 0);
    let seen = seen.into_inner().unwrap();
    assert_ne!(seen.len(), 0);
    for at in seen {
        assert!(
            (at.0 / TILE_M) as i32 == tile.0 && (at.1 / TILE_M) as i32 == tile.1,
            "blocked was asked about {at:?}, outside tile {tile:?}"
        );
    }
}

#[test]
fn small_areas_of_one_preset_share_one_stream_and_keep_the_spacing_across_their_borders() {
    // two gardens side by side: with a stream of their own each, the objects on either side of the border could be
    // closer than the spacing
    let s = Setup::new(512.0, preset(6.0, 10_000.0));
    let objects = s.areas(
        512.0,
        &[
            square("garden/a", 10.0, 10.0, 60.0, 500.0, 1.0, FillMode::Add),
            square("garden/b", 60.0, 10.0, 110.0, 500.0, 1.0, FillMode::Add),
        ],
    );
    let mine = |name: &str| -> Vec<&GeneratedObject> {
        objects
            .iter()
            .filter(|o| o.id.feature.starts_with(name))
            .collect()
    };
    let (a, b) = (mine("garden/a"), mine("garden/b"));
    assert!(
        a.len() > 200 && b.len() > 200,
        "{} and {}",
        a.len(),
        b.len()
    );
    for p in &a {
        for q in &b {
            assert!(
                dist(p, q) >= 6.0,
                "{p:?} and {q:?} are {} apart",
                dist(p, q)
            );
        }
    }
}

// ---- crown spacing ----

/// The crown radius of the test models: `s<r>.p3d` has the radius `r`.
fn test_radius(model: &str) -> f64 {
    model
        .strip_prefix('s')
        .and_then(|m| m.strip_suffix(".p3d"))
        .and_then(|m| m.parse().ok())
        .unwrap_or(1.0)
}

fn crowned_preset(spacing: f64, radii: &[u32]) -> FillPreset {
    FillPreset {
        models: radii.iter().map(|r| (format!("s{r}.p3d"), 1.0)).collect(),
        crowns: true,
        ..preset(spacing, 0.0)
    }
}

/// A run of a crowned preset in `forest` areas.
struct Crowned {
    map: f64,
    preset: FillPreset,
    closeness: f64,
    density: f64,
    /// Stands are squares of this side in metres.
    stand_m: f64,
    seed: u64,
    /// The slope of the ground in degrees.
    slope_deg: f64,
    /// From this x the stands have this closeness instead.
    closeness_east: Option<(f64, f64)>,
    /// The radius of every model, when it is not the one in the name.
    radius: Option<f64>,
}

impl Crowned {
    fn new(map: f64, preset: FillPreset, closeness: f64) -> Self {
        Crowned {
            map,
            preset,
            closeness,
            density: 1.0,
            stand_m: 1.0e9,
            seed: 11,
            slope_deg: 0.0,
            closeness_east: None,
            radius: None,
        }
    }

    /// The closeness of the stand at `x`.
    fn closeness_at(&self, x: f64) -> f64 {
        match self.closeness_east {
            Some((from, k)) if x >= from => k,
            _ => self.closeness,
        }
    }

    fn run(
        &self,
        choose: &ChooseTest,
        share: &(dyn Fn(&str, (f64, f64)) -> f64 + Sync),
        points: &[FillPoint],
        tiles: Option<&[(i32, i32)]>,
    ) -> Vec<GeneratedObject> {
        let area = square("f", 0.0, 0.0, self.map, self.map, 1.0, FillMode::Add);
        self.run_areas(choose, share, &[area], &[], points, tiles)
    }

    fn run_areas(
        &self,
        choose: &ChooseTest,
        share: &(dyn Fn(&str, (f64, f64)) -> f64 + Sync),
        areas: &[FillArea],
        others: &[(&str, FillPreset)],
        points: &[FillPoint],
        tiles: Option<&[(i32, i32)]>,
    ) -> Vec<GeneratedObject> {
        let hm = ramp_map(self.map, self.slope_deg);
        let mut presets = presets(self.preset.clone());
        for (key, p) in others {
            presets.insert((*key).to_string(), p.clone());
        }
        let stand = |_: &str, at: (f64, f64)| StandSpacing {
            key: (at.0 / self.stand_m).floor() as u64 * 1000 + (at.1 / self.stand_m).floor() as u64,
            closeness: self.closeness_at(at.0),
            measured: false,
            shrink: 1.0,
            least_m: None,
        };
        let radius = |m: &str| self.radius.unwrap_or_else(|| test_radius(m));
        let ctx = FillContext {
            seed: self.seed,
            density: self.density,
            map_size_m: self.map,
            heightmap: &hm,
            presets: &presets,
            blocked: &|_, _| false,
            share,
            choose,
            crowns: Some(CrownSpacing {
                stand: &stand,
                radius_m: &radius,
            }),
            stop: Stop::NEVER,
        };
        fill(&ctx, areas, &[], points, tiles)
    }
}

type ChooseTest = dyn Fn(&FillPreset, (f64, f64), f64) -> Option<String> + Sync;

fn by_weight(p: &FillPreset, _: (f64, f64), u: f64) -> Option<String> {
    weighted(&p.models, u)
}

fn crown_of(o: &GeneratedObject) -> f64 {
    test_radius(&o.model) * o.scale
}

/// Every pair of trees is at least `k (r1 + r2)` apart.
fn assert_crowns_apart(objects: &[GeneratedObject], k: f64) {
    assert_crowns_apart_by(objects, &|_| k);
}

/// Every pair of trees is at least `(k1 + k2) / 2 (r1 + r2)` apart, `k` of each from `k_of`.
fn assert_crowns_apart_by(objects: &[GeneratedObject], k_of: &dyn Fn(&GeneratedObject) -> f64) {
    let mut sorted: Vec<&GeneratedObject> = objects.iter().collect();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
    let widest = sorted.iter().map(|o| crown_of(o)).fold(0.0, f64::max);
    let k_max = sorted.iter().map(|o| k_of(o)).fold(0.0, f64::max);
    for (i, a) in sorted.iter().enumerate() {
        for b in sorted
            .get(i + 1..)
            .unwrap_or_default()
            .iter()
            .take_while(|b| b.x - a.x < 2.0 * k_max * widest)
        {
            let need = f64::midpoint(k_of(a), k_of(b)) * (crown_of(a) + crown_of(b));
            assert!(
                dist(a, b) >= need - 1e-9,
                "{a:?} {b:?} are {} apart, {need} needed",
                dist(a, b)
            );
        }
    }
}

#[test]
fn crowned_trees_keep_the_distance_of_their_crowns() {
    let c = Crowned::new(768.0, crowned_preset(3.0, &[4, 10]), 0.7);
    let objects = c.run(&by_weight, &|_, _| 1.0, &[], None);
    assert!(objects.len() > 300, "{} trees", objects.len());
    assert!(objects.iter().any(|o| test_radius(&o.model) > 9.0));
    assert!(objects.iter().any(|o| test_radius(&o.model) < 5.0));
    assert_crowns_apart(&objects, 0.7);
    // the border at x = 256 is crossed by pairs, which the check above covers
    let near_border = objects
        .iter()
        .filter(|o| (o.x - 256.0).abs() < 12.0)
        .count();
    assert!(near_border > 0);
}

#[test]
#[expect(
    clippy::print_stderr,
    reason = "the table of the measured proportions, shown with --nocapture"
)]
fn a_mix_keeps_its_proportions() {
    for small in [2_u32, 4] {
        for k in [0.65, 0.85] {
            let c = Crowned::new(1024.0, crowned_preset(3.0, &[10, small]), k);
            let (large, little) = ("s10.p3d".to_string(), format!("s{small}.p3d"));
            for (name, share_large) in [("large", 0.95), ("small", 0.05)] {
                let (a, b) = (large.clone(), little.clone());
                let choose = move |_: &FillPreset, _: (f64, f64), u: f64| {
                    Some(if u < share_large {
                        a.clone()
                    } else {
                        b.clone()
                    })
                };
                let objects = c.run(&choose, &|_, _| 1.0, &[], None);
                let n_large = objects
                    .iter()
                    .filter(|o| test_radius(&o.model) > 5.0)
                    .count();
                let big = n_large as f64 / objects.len() as f64;
                let kept = if name == "large" { big } else { 1.0 - big };
                eprintln!(
                    "10 and {small} at k {k}, {name} 95 %: {kept:.3} of {} trees",
                    objects.len()
                );
                assert!(kept >= 0.90, "10 and {small}, k {k}, {name} 95 %: {kept}");
            }
        }
    }
}

#[test]
fn crowned_tiles_are_the_same_alone_and_together() {
    let mut c = Crowned::new(1024.0, crowned_preset(3.0, &[13]), 0.7);
    c.stand_m = 100.0;
    let all = c.run(&by_weight, &|_, _| 1.0, &[], None);
    assert!(all.len() > 200, "{} trees", all.len());
    let tile_of =
        |o: &GeneratedObject| ((o.x / TILE_M).floor() as i32, (o.y / TILE_M).floor() as i32);
    for tx in 0..4 {
        for ty in 0..4 {
            let alone = c.run(&by_weight, &|_, _| 1.0, &[], Some(&[(tx, ty)]));
            let together: Vec<&GeneratedObject> =
                all.iter().filter(|o| tile_of(o) == (tx, ty)).collect();
            assert!(!alone.is_empty(), "tile {tx},{ty} is empty");
            assert_eq!(alone.len(), together.len(), "tile {tx},{ty}");
            for (a, b) in alone.iter().zip(together) {
                assert_eq!(a, b, "tile {tx},{ty}");
            }
        }
    }
}

#[test]
fn no_seam_at_tile_borders() {
    let map = 1024.0;
    let c = Crowned::new(map, crowned_preset(3.0, &[4]), 0.7);
    let objects = c.run(&by_weight, &|_, _| 1.0, &[], None);
    let on_border = |v: f64| {
        let m = v.rem_euclid(TILE_M);
        v > 5.0 && v < map - 5.0 && (m < 5.0 || m > TILE_M - 5.0)
    };
    let inner = |v: f64| v > 20.0 && v < map - 20.0;
    let strip =
        |o: &GeneratedObject| inner(o.x) && inner(o.y) && (on_border(o.x) || on_border(o.y));
    let rest = |o: &GeneratedObject| {
        inner(o.x)
            && inner(o.y)
            && !(o.x.rem_euclid(TILE_M) < 5.0
                || o.x.rem_euclid(TILE_M) > TILE_M - 5.0
                || o.y.rem_euclid(TILE_M) < 5.0
                || o.y.rem_euclid(TILE_M) > TILE_M - 5.0)
    };
    // areas of the inner square [20, map - 20) in m2: strips of 10 m on the 3 inner borders of each axis
    let inner_side = map - 40.0;
    let strip_area = 2.0 * 3.0 * 10.0 * inner_side - 9.0 * 100.0;
    let rest_area = inner_side * inner_side - strip_area;
    let d_strip = objects.iter().filter(|o| strip(o)).count() as f64 / strip_area;
    let d_rest = objects.iter().filter(|o| rest(o)).count() as f64 / rest_area;
    assert!(
        (d_strip - d_rest).abs() <= 0.15 * d_rest,
        "strips {d_strip} per m2, rest {d_rest}"
    );
}

/// The share of a square of `side` m (from `from_x`, `from_y`) that the crowns cover (1 m grid, overlaps once).
fn covered(objects: &[GeneratedObject], from_x: f64, from_y: f64, side: f64) -> f64 {
    let n = side as usize;
    let mut hit = vec![false; n * n];
    for o in objects {
        let r = crown_of(o);
        let (x0, x1) = (
            (o.x - r - from_x).floor().max(0.0),
            (o.x + r - from_x).ceil(),
        );
        let (y0, y1) = (
            (o.y - r - from_y).floor().max(0.0),
            (o.y + r - from_y).ceil(),
        );
        for gy in y0 as usize..(y1 as usize).min(n) {
            for gx in x0 as usize..(x1 as usize).min(n) {
                let (cx, cy) = (from_x + gx as f64 + 0.5, from_y + gy as f64 + 0.5);
                if (cx - o.x).hypot(cy - o.y) <= r
                    && let Some(cell) = hit.get_mut(gy * n + gx)
                {
                    *cell = true;
                }
            }
        }
    }
    hit.iter().filter(|h| **h).count() as f64 / (n * n) as f64
}

/// A mix of models by the share of the first, then the second.
fn mix_of(
    first: &'static str,
    second: &'static str,
    share_of_first: f64,
) -> impl Fn(&FillPreset, (f64, f64), f64) -> Option<String> + Sync {
    move |_, _, u| Some(if u < share_of_first { first } else { second }.to_string())
}

/// The cover of the four middle tiles of a map of 4 x 4 tiles, for 4 seeds: (mean, worst tile, ms per tile).
fn cover_of(preset: &FillPreset, choose: &ChooseTest) -> (f64, f64, f64) {
    let mut shares = Vec::new();
    let mut spent = Vec::new();
    for seed in [3, 11, 29, 47] {
        let mut c = Crowned::new(1024.0, preset.clone(), 0.85);
        c.seed = seed;
        let start = std::time::Instant::now();
        let objects = c.run(choose, &|_, _| 1.0, &[], None);
        spent.push(start.elapsed().as_secs_f64() / 16.0);
        for (tx, ty) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
            shares.push(covered(
                &objects,
                f64::from(tx) * TILE_M,
                f64::from(ty) * TILE_M,
                256.0,
            ));
        }
    }
    let mean = shares.iter().sum::<f64>() / shares.len() as f64;
    let ms = spent.iter().sum::<f64>() / spent.len() as f64 * 1000.0;
    (mean, shares.iter().copied().fold(1.0, f64::min), ms)
}

#[test]
#[expect(
    clippy::print_stderr,
    reason = "the table of the measured cover, shown with --nocapture"
)]
fn crowns_cover_half_the_ground() {
    let mut cases: Vec<(String, FillPreset, Box<ChooseTest>)> = Vec::new();
    for radius in [2_u32, 4, 7, 10] {
        let p = FillPreset {
            scale: (0.9, 1.1),
            ..crowned_preset(3.0, &[radius])
        };
        cases.push((format!("radius {radius}"), p, Box::new(by_weight)));
    }
    let young = FillPreset {
        models: vec![("s2.p3d".into(), 1.0), ("s3.6.p3d".into(), 1.0)],
        scale: (0.9, 1.1),
        ..crowned_preset(3.0, &[])
    };
    cases.push((
        "young 2 and 3.6 at 80:20".into(),
        young,
        Box::new(mix_of("s2.p3d", "s3.6.p3d", 0.8)),
    ));
    let mixes: [(&str, &[u32], &'static str, &'static str, f64); 6] = [
        ("2 and 10 at 50:50", &[2, 10], "s2.p3d", "s10.p3d", 0.5),
        ("2 and 10 at 95:5", &[2, 10], "s2.p3d", "s10.p3d", 0.95),
        ("2 and 10 at 99:1", &[2, 10], "s2.p3d", "s10.p3d", 0.99),
        ("4 and 10 at 95:5", &[4, 10], "s4.p3d", "s10.p3d", 0.95),
        ("2 and 13 at 90:10", &[2, 13], "s2.p3d", "s13.p3d", 0.9),
        ("10 and 2 at 95:5", &[2, 10], "s10.p3d", "s2.p3d", 0.95),
    ];
    for (name, radii, first, second, share) in mixes {
        let p = FillPreset {
            scale: (0.9, 1.1),
            ..crowned_preset(3.0, radii)
        };
        cases.push((name.into(), p, Box::new(mix_of(first, second, share))));
    }
    for (name, preset, choose) in &cases {
        let (mean, worst, ms) = cover_of(preset, choose.as_ref());
        eprintln!("{name}: mean {mean:.3}, worst tile {worst:.3}, {ms:.1} ms per tile");
        assert!(mean >= 0.5, "{name}: mean {mean}");
        assert!(worst >= 0.45, "{name}: worst tile {worst}");
    }
}

#[test]
fn density_zero_plants_nothing_with_crowns() {
    let mut c = Crowned::new(512.0, crowned_preset(3.0, &[4]), 0.7);
    assert_ne!(c.run(&by_weight, &|_, _| 1.0, &[], None).len(), 0);
    c.density = 0.0;
    assert_eq!(c.run(&by_weight, &|_, _| 1.0, &[], None).len(), 0);
    c.density = f64::NAN;
    assert_eq!(c.run(&by_weight, &|_, _| 1.0, &[], None).len(), 0);
}

#[test]
fn a_thinned_share_keeps_the_places() {
    let c = Crowned::new(512.0, crowned_preset(3.0, &[4, 10]), 0.7);
    let all = c.run(&by_weight, &|_, _| 1.0, &[], None);
    let half = c.run(&by_weight, &|_, _| 0.5, &[], None);
    assert!(half.len() < all.len() * 3 / 4 && half.len() > all.len() / 4);
    for o in &half {
        assert!(all.contains(o), "{o:?} is not among the trees of share 1");
    }
    assert_eq!(c.run(&by_weight, &|_, _| 0.0, &[], None).len(), 0);
    assert_eq!(c.run(&by_weight, &|_, _| f64::NAN, &[], None).len(), 0);
}

#[test]
fn a_centre_point_keeps_its_crown_free() {
    let c = Crowned::new(512.0, crowned_preset(3.0, &[10]), 0.7);
    let centre = FillPoint {
        id: "centre".into(),
        at: (300.0, 200.0),
        preset: "forest".into(),
    };
    let objects = c.run(&by_weight, &|_, _| 1.0, std::slice::from_ref(&centre), None);
    let mine: Vec<&GeneratedObject> = objects
        .iter()
        .filter(|o| o.id.feature.starts_with("centre:"))
        .collect();
    assert_eq!(mine.len(), 1);
    assert!(
        objects.iter().filter(|o| dist(o, mine[0]) < 40.0).count() > 3,
        "the wood reaches the point"
    );
    assert_crowns_apart(&objects, 0.7);
}

#[test]
fn without_crown_spacing_a_crowned_preset_is_empty() {
    let hm = flat(512.0);
    let presets = presets(crowned_preset(3.0, &[4]));
    let choose = |p: &FillPreset, _at, r| weighted(&p.models, r);
    let ctx = FillContext {
        seed: 11,
        density: 1.0,
        map_size_m: 512.0,
        heightmap: &hm,
        presets: &presets,
        blocked: &|_, _| false,
        share: &|_, _| 1.0,
        choose: &choose,
        crowns: None,
        stop: Stop::NEVER,
    };
    let area = square("f", 0.0, 0.0, 512.0, 512.0, 1.0, FillMode::Add);
    assert_eq!(fill(&ctx, &[area], &[], &[], None).len(), 0);
}

#[test]
fn stands_of_different_closeness_keep_the_mean() {
    let mut c = Crowned::new(768.0, crowned_preset(3.0, &[4, 10]), 0.5);
    c.closeness_east = Some((384.0, 0.9));
    c.stand_m = 384.0;
    let objects = c.run(&by_weight, &|_, _| 1.0, &[], None);
    let k_of = |o: &GeneratedObject| c.closeness_at(o.x);
    assert_crowns_apart_by(&objects, &k_of);
    let west = objects.iter().filter(|o| o.x < 384.0).count();
    let east = objects.len() - west;
    assert!(
        west > east && east > 50,
        "{west} trees in the close stand, {east} in the wide one"
    );
    // a pair across the border is further apart than a pair of the close stand needs
    let across = |a: &&GeneratedObject, b: &&GeneratedObject| (a.x < 384.0) != (b.x < 384.0);
    let near: Vec<&GeneratedObject> = objects
        .iter()
        .filter(|o| (o.x - 384.0).abs() < 25.0)
        .collect();
    let mut pairs = 0;
    for (i, a) in near.iter().enumerate() {
        for b in near.iter().skip(i + 1).filter(|b| across(a, b)) {
            pairs += 1;
            assert!(dist(a, b) >= 0.7 * (crown_of(a) + crown_of(b)) - 1e-9);
        }
    }
    assert!(pairs > 0);
}

#[test]
fn a_point_across_a_tile_border_keeps_the_trees_of_the_asked_tile_away() {
    let c = Crowned::new(512.0, crowned_preset(3.0, &[10]), 0.7);
    let point = FillPoint {
        id: "centre".into(),
        at: (260.0, 100.0),
        preset: "forest".into(),
    };
    let own = c.run(
        &by_weight,
        &|_, _| 1.0,
        std::slice::from_ref(&point),
        Some(&[(1, 0)]),
    );
    let me = own
        .iter()
        .find(|o| o.id.feature.starts_with("centre:"))
        .unwrap();
    let west = c.run(
        &by_weight,
        &|_, _| 1.0,
        std::slice::from_ref(&point),
        Some(&[(0, 0)]),
    );
    assert!(west.iter().all(|o| o.x < TILE_M));
    let close = west.iter().filter(|o| dist(o, me) < 60.0).count();
    assert!(close > 2, "{close} trees near the point");
    for o in &west {
        let need = 0.7 * (crown_of(o) + crown_of(me));
        assert!(
            dist(o, me) >= need - 1e-9,
            "{o:?} is {} from the point, {need} needed",
            dist(o, me)
        );
    }
    // and without the point those places are taken
    let without = c.run(&by_weight, &|_, _| 1.0, &[], Some(&[(0, 0)]));
    assert!(
        without
            .iter()
            .any(|o| dist(o, me) < 0.7 * (crown_of(o) + crown_of(me)) - 1e-9),
        "the point changes nothing"
    );
}

#[test]
fn overlapping_crowned_areas_and_a_clear_area() {
    let c = Crowned::new(768.0, crowned_preset(3.0, &[4]), 0.7);
    let areas = [
        square("a", 0.0, 0.0, 300.0, 300.0, 1.0, FillMode::Add),
        square("b", 200.0, 0.0, 500.0, 300.0, 4.0, FillMode::Add),
        square("hole", 100.0, 100.0, 160.0, 160.0, 1.0, FillMode::Clear),
    ];
    let objects = c.run_areas(&by_weight, &|_, _| 1.0, &areas, &[], &[], None);
    assert!(objects.len() > 300, "{} trees", objects.len());
    for o in &objects {
        assert!(
            !(o.x >= 100.0 && o.x < 160.0 && o.y >= 100.0 && o.y < 160.0),
            "{o:?} in the hole"
        );
        assert!(o.y < 300.0 && o.x < 500.0, "{o:?} outside the areas");
        let owner = o.id.feature.split(':').next().unwrap();
        // the first area of the list owns the overlap
        assert_eq!(owner, if o.x < 300.0 { "a" } else { "b" }, "{o:?}");
    }
    // k is 0.7 in a alone and 0.7 / sqrt(4) where b holds the place (alone or in the overlap)
    let k_of = |o: &GeneratedObject| if o.x < 200.0 { 0.7 } else { 0.35 };
    assert_crowns_apart_by(&objects, &k_of);
    let in_overlap = objects
        .iter()
        .filter(|o| o.x >= 210.0 && o.x < 290.0)
        .count() as f64
        / (80.0 * 300.0);
    let single = objects
        .iter()
        .filter(|o| o.x >= 320.0 && o.x < 490.0)
        .count() as f64
        / (170.0 * 300.0);
    // the overlap holds the product of the factors (4), like the area b alone, not the factor of its owner a
    assert!(
        (in_overlap - single).abs() < 0.15 * single,
        "overlap {in_overlap}, b alone {single}"
    );
    let dense = objects.iter().filter(|o| o.x >= 320.0).count() as f64 / (180.0 * 300.0);
    let loose = objects
        .iter()
        .filter(|o| o.x < 180.0 && !(o.y > 80.0 && o.y < 180.0 && o.x > 80.0))
        .count() as f64
        / (180.0 * 300.0 - 100.0 * 100.0);
    assert!(dense > 1.5 * loose, "dense {dense}, loose {loose}");
}

#[test]
fn steep_ground_halves_the_trees_that_stay() {
    let mut c = Crowned::new(512.0, crowned_preset(3.0, &[4]), 0.7);
    c.slope_deg = 40.0;
    let halved = c.run(&by_weight, &|_, _| 1.0, &[], None);
    c.preset.half_density_from_deg = 50.0;
    let full = c.run(&by_weight, &|_, _| 1.0, &[], None);
    assert!(full.len() > 300, "{} trees", full.len());
    let ratio = halved.len() as f64 / full.len() as f64;
    assert!(
        (0.42..0.58).contains(&ratio),
        "{} of {}",
        halved.len(),
        full.len()
    );
    for o in &halved {
        assert!(full.contains(o), "{o:?} is not among the unhalved trees");
    }
    // above max_slope_deg nothing grows
    c.slope_deg = 50.0;
    assert_eq!(c.run(&by_weight, &|_, _| 1.0, &[], None).len(), 0);
}

#[test]
fn the_crowned_trees_fall_evenly_to_their_least_too() {
    let mut c = Crowned::new(512.0, to_60_degrees(crowned_preset(3.0, &[4])), 0.7);
    let mut count_at = |slope: f64| {
        c.slope_deg = slope;
        c.run(&by_weight, &|_, _| 1.0, &[], None).len() as f64
    };
    let flat = count_at(0.0);
    for (slope, share) in [(39.0, 1.0), (50.0, 0.625), (59.9, 0.25)] {
        let found = count_at(slope) / flat;
        assert!((found - share).abs() < 0.08, "{found} at {slope} degrees");
    }
    assert!(count_at(60.5) < 1.0);
}

#[test]
fn crowned_trees_do_not_stand_on_an_earlier_fills_objects() {
    let c = Crowned::new(512.0, crowned_preset(3.0, &[4]), 0.7);
    let park = FillPreset {
        id: "park".into(),
        ..preset(4.0, 300.0)
    };
    let mut early = square("park", 0.0, 0.0, 512.0, 512.0, 1.0, FillMode::Add);
    early.preset = "park".into();
    let late = square("f", 0.0, 0.0, 512.0, 512.0, 1.0, FillMode::Add);
    let objects = c.run_areas(
        &by_weight,
        &|_, _| 1.0,
        &[early, late],
        &[("park", park)],
        &[],
        None,
    );
    let (parks, trees): (Vec<&GeneratedObject>, Vec<&GeneratedObject>) = objects
        .iter()
        .partition(|o| o.id.feature.starts_with("park:"));
    assert!(
        parks.len() > 500 && trees.len() > 100,
        "{} and {}",
        parks.len(),
        trees.len()
    );
    for t in &trees {
        // the check is made inside a tile, like for every fill
        let tile_of =
            |o: &GeneratedObject| ((o.x / TILE_M).floor() as i32, (o.y / TILE_M).floor() as i32);
        for p in parks
            .iter()
            .filter(|p| tile_of(p) == tile_of(t) && (p.x - t.x).abs() < 1.5)
        {
            assert!(dist(t, p) >= 1.5, "{t:?} stands on {p:?}");
        }
    }
}

#[test]
fn a_crown_beyond_a_tile_keeps_the_tile_size_and_an_infinite_one_still_spaces() {
    for (radius, closeness) in [(400.0, 0.7), (1.0e200, 0.7), (1.0e200, 1.0e200)] {
        let mut c = Crowned::new(768.0, crowned_preset(3.0, &[4]), closeness);
        c.radius = Some(radius);
        let objects = c.run(&by_weight, &|_, _| 1.0, &[], None);
        assert!(
            objects.len() > 4 && objects.len() < 40,
            "radius {radius}, k {closeness}: {} trees",
            objects.len()
        );
        for (i, a) in objects.iter().enumerate() {
            for b in objects.iter().skip(i + 1) {
                assert!(
                    dist(a, b) >= TILE_M - 1e-9,
                    "radius {radius}: {a:?} {b:?} are {} apart",
                    dist(a, b)
                );
            }
        }
    }
}

#[test]
fn a_point_with_an_invalid_closeness_counts_with_half_the_closeness_of_the_tree() {
    // the stand of the point has no usable closeness, the stand east of x = 300 has 0.7
    let mut c = Crowned::new(512.0, crowned_preset(3.0, &[10]), f64::NAN);
    c.closeness_east = Some((300.0, 0.7));
    let point = FillPoint {
        id: "centre".into(),
        at: (299.0, 100.0),
        preset: "forest".into(),
    };
    let objects = c.run(&by_weight, &|_, _| 1.0, std::slice::from_ref(&point), None);
    let me = objects
        .iter()
        .find(|o| o.id.feature.starts_with("centre:"))
        .unwrap();
    let near: Vec<&GeneratedObject> = objects
        .iter()
        .filter(|o| o.x >= 300.0 && dist(o, me) < 40.0)
        .collect();
    assert_ne!(near.len(), 0);
    let mut closest = f64::INFINITY;
    for o in near {
        // k of the point counts as 0, so the pair keeps (0 + 0.7) / 2 of the crowns
        let need = 0.35 * (crown_of(o) + crown_of(me));
        assert!(
            dist(o, me) >= need - 1e-9,
            "{o:?} is {} from the point, {need} needed",
            dist(o, me)
        );
        closest = closest.min(dist(o, me) / (crown_of(o) + crown_of(me)));
    }
    // and not the 0.7 of a valid stand: some tree stands nearer than that
    assert!(
        closest < 0.7 - 1e-6,
        "the nearest tree keeps {closest} of the crowns"
    );
}

/// Trees per m2 in the box.
fn density_in(objects: &[GeneratedObject], area: (f64, f64, f64, f64)) -> f64 {
    let n = objects.iter().filter(|o| in_box(o, area)).count() as f64;
    n / ((area.2 - area.0) * (area.3 - area.1))
}

#[test]
#[expect(
    clippy::print_stderr,
    reason = "the measured ratio, shown with --nocapture"
)]
fn a_share_of_zero_kills_the_place() {
    let hole = |at: (f64, f64)| at.0 >= 100.0 && at.0 < 200.0 && at.1 >= 100.0 && at.1 < 200.0;
    let share = move |_: &str, at: (f64, f64)| if hole(at) { 0.0 } else { 1.0 };
    let (mut around, mut elsewhere, mut inside) = (0.0, 0.0, 0.0);
    for seed in [3, 11, 29, 47] {
        let mut c = Crowned::new(512.0, crowned_preset(3.0, &[4]), 0.85);
        c.seed = seed;
        let objects = c.run(&by_weight, &share, &[], None);
        inside += objects.iter().filter(|o| hole((o.x, o.y))).count() as f64;
        // the ring of 6 m around the hole
        around += density_in(&objects, (94.0, 94.0, 206.0, 100.0))
            + density_in(&objects, (94.0, 200.0, 206.0, 206.0))
            + density_in(&objects, (94.0, 100.0, 100.0, 200.0))
            + density_in(&objects, (200.0, 100.0, 206.0, 200.0));
        elsewhere += 4.0 * density_in(&objects, (300.0, 300.0, 450.0, 450.0));
    }
    eprintln!("hole: ring {around}, elsewhere {elsewhere}, inside {inside}");
    assert!(inside < 1.0, "{inside} trees in the hole");
    assert!(
        around >= 1.1 * elsewhere,
        "ring {around}, elsewhere {elsewhere}"
    );
}
