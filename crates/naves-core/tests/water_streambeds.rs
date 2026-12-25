// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Small streams lie in the ground as on Chernarus: a narrow V cut into the ground and never built
//! up, streambed pieces in the plane of their ground, water on steep slopes too, and no corner of a sheet to be seen.

mod waterfix;

use std::collections::BTreeMap;

use naves_core::catalog::{BedGround, PieceCatalog};
use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::validate::Rule;
use naves_core::water::beds::carve;
use naves_core::water::network::FlowNetwork;
use naves_core::water::pieces::{
    Beside, CORNER_OVER_M, Carriageway, Surfaces, lake_planes, shown_corners,
    surface_objects_beside,
};
use naves_core::water::wet::WaterSheet;
use waterfix::{bent_line, boxed, catalog_with, grid, levels_of, one_reach};

/// The sheets of the streams and rivers and the straight streambeds of the three grounds, at their real sizes.
fn catalog() -> PieceCatalog {
    let mut models = vec![
        ("streams\\river_24_24".to_owned(), boxed(24.0, 24.0)),
        ("streams\\river_24_12".to_owned(), boxed(24.0, 12.0)),
        ("streams\\river_24_6".to_owned(), boxed(24.0, 6.0)),
        ("streams\\stream_14_24".to_owned(), boxed(14.0, 24.0)),
        ("streams\\stream_14_12".to_owned(), boxed(14.0, 12.0)),
        ("streams\\stream_14_6".to_owned(), boxed(14.0, 6.0)),
    ];
    for ground in ["sand", "moss", "leaf"] {
        models.push((
            format!("streambed\\streambed_{ground}_long_straight"),
            boxed(14.0, 24.0),
        ));
        models.push((
            format!("streambed\\streambed_{ground}_short_straight"),
            boxed(14.0, 12.0),
        ));
    }
    let models: Vec<_> = models
        .iter()
        .map(|(name, model)| (name.as_str(), model.clone()))
        .collect();
    catalog_with(&models)
}

/// The water of `net` over `base` beside `beside`, and the ground it is dug into.
fn lay(net: &FlowNetwork, base: &Heightmap, beside: &Beside<'_>) -> (Surfaces, Heightmap) {
    let levels = levels_of(net, base);
    let catalog = catalog();
    let planes = lake_planes(base, net, &levels, &catalog);
    let (carved, _) = carve(base, net, &levels, &BTreeMap::new(), 3.0, &planes);
    let ground = carved.heightmap;
    let surfaces = surface_objects_beside(
        &ground,
        net,
        &levels,
        &planes,
        &catalog,
        7,
        &BTreeMap::new(),
        beside,
    );
    (surfaces, ground)
}

/// A water of `class` with a bed of `bed_m`, 300 m north from (202, 100) on the grid of a real map (4 m), over ground of
/// `height(metres to the east of the line, metres along)`.
fn water(
    class: WaterClass,
    bed_m: f64,
    height: impl Fn(f64, f64) -> f64,
) -> (FlowNetwork, Heightmap) {
    let base = grid(4.0, 500.0, |x, y| height(x - 202.0, y - 100.0));
    let net = one_reach(
        "1#0",
        class,
        bed_m,
        bent_line((202.0, 100.0), &[0.0], 300.0),
    );
    (net, base)
}

fn water_at(sheets: &[WaterSheet], p: Pt) -> Option<f64> {
    sheets
        .iter()
        .filter_map(|sheet| sheet.surface_at(p))
        .max_by(f64::total_cmp)
}

fn on_the_line(along: f64) -> Pt {
    (202.0, 100.0 + along)
}

/// How wide the water that is seen is at `along`.
fn width(surfaces: &Surfaces, ground: &Heightmap, along: f64) -> f64 {
    let p = on_the_line(along);
    let seen = |x: f64| {
        water_at(&surfaces.sheets, (x, p.1)).is_some_and(|w| w > ground.sample_game(x, p.1))
    };
    let side = |sign: f64| {
        (0..80)
            .map(|k| f64::from(k) * 0.25)
            .take_while(|out| seen(p.0 + sign * out))
            .last()
            .unwrap_or(0.0)
    };
    side(1.0) + side(-1.0)
}

fn is_bed(model: &str) -> bool {
    model.contains("streambed_")
}

#[test]
fn a_stream_on_a_hillside_is_a_narrow_v_in_the_ground() {
    // the ground falls 15 % across and 5 % along
    let height = |x: f64, y: f64| 500.0 + 0.15 * x - 0.05 * y;
    let (net, base) = water(WaterClass::Stream, 3.0, height);
    let (surfaces, ground) = lay(&net, &base, &Beside::NOTHING);
    // nothing is built up
    for (dug, own) in ground.h.iter().zip(&base.h) {
        assert!(dug <= own, "ground raised from {own} to {dug}");
    }
    for along in [40.0, 100.0, 151.0, 203.0, 260.0] {
        let p = on_the_line(along);
        let water = water_at(&surfaces.sheets, p).expect("water");
        let lower_side = base.sample_game(p.0 - 6.0, p.1);
        assert!(
            water < lower_side,
            "at {along} the water stands at {water:.2}, over the ground beside it at {lower_side:.2}"
        );
        let wide = width(&surfaces, &ground, along);
        assert!((1.5..=7.5).contains(&wide), "{wide} m of water at {along}");
    }
    assert_ne!(surfaces.objects.len(), 0);
    assert!(surfaces.objects.iter().all(|o| is_bed(&o.model)));
    assert_eq!(shown_corners(&surfaces.sheets, &ground), Vec::new());
}

#[test]
fn no_streambed_ends_in_the_air_where_the_ground_falls_away() {
    // for 40 m the ground falls away right beside the line, as the cutting of a road leaves it: every slab there would stand
    // over the foot of that wall with a corner
    let (net, base) = water(WaterClass::Stream, 3.0, |_, y| 500.0 - 0.05 * y);
    let levels = levels_of(&net, &base);
    let catalog = catalog();
    let planes = lake_planes(&base, &net, &levels, &catalog);
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    let spans = BTreeMap::new();
    let nothing = Beside::NOTHING;
    for deep in [2.5, 4.0, 6.0, 9.0] {
        let mut ground = carved.heightmap.clone();
        let size = usize::try_from(ground.size).unwrap();
        for (index, height) in ground.h.iter_mut().enumerate() {
            if index % size < 50 && (60..=70).contains(&(index / size)) {
                *height -= deep;
            }
        }
        let surfaces = surface_objects_beside(
            &ground, &net, &levels, &planes, &catalog, 7, &spans, &nothing,
        );
        for sheet in &surfaces.sheets {
            for (end, side) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let out = end * sheet.half_length_m;
                let right = side * sheet.half_width_m;
                let x = sheet.centre.0 + sheet.along.0 * out + sheet.along.1 * right;
                let y = sheet.centre.1 + sheet.along.1 * out - sheet.along.0 * right;
                let water = sheet.surface_m + sheet.slope * out + sheet.bank * right;
                let over = water - ground.sample_game(x, y);
                assert!(
                    over < 2.1,
                    "{over:.1} m in the air, {deep} m deep: {sheet:?}"
                );
            }
        }
        assert!(water_at(&surfaces.sheets, on_the_line(100.0)).is_some());
    }
}

#[test]
fn a_steep_stream_carries_its_water_down_in_the_plane_of_its_ground() {
    // 45 degrees along and 20 % across, between gentle ground
    let height = |x: f64, y: f64| 700.0 + 0.2 * x - 0.05 * y - 0.95 * (y - 100.0).clamp(0.0, 100.0);
    let (net, base) = water(WaterClass::Stream, 3.0, height);
    let (surfaces, ground) = lay(&net, &base, &Beside::NOTHING);
    for along in (10..290).step_by(2).map(f64::from) {
        let p = on_the_line(along);
        let water = water_at(&surfaces.sheets, p);
        assert!(
            water.is_some_and(|w| w > ground.sample_game(p.0, p.1)),
            "no water to see at {along}: {water:?}"
        );
    }
    let steep: Vec<&WaterSheet> = surfaces
        .sheets
        .iter()
        .filter(|s| (220.0..280.0).contains(&s.centre.1))
        .collect();
    assert!(steep.len() >= 4, "{} pieces", steep.len());
    for sheet in steep {
        let fall = -sheet.slope * sheet.along.1.signum();
        assert!((0.8..=1.2).contains(&fall), "falls {fall:.2}");
        assert!(
            sheet.bank.abs() > 0.05,
            "level across on ground that falls sideways: {sheet:?}"
        );
    }
    // the world file gets the same tilt
    let tilted = surfaces.levels.values().filter(|l| l.bank.abs() > 0.05);
    assert!(tilted.count() >= 4);
}

#[test]
fn only_a_wall_is_left_out_and_the_water_goes_on_at_its_foot() {
    // 75 degrees over 40 m
    let height = |_: f64, y: f64| 900.0 - 0.05 * y - 3.7 * (y - 120.0).clamp(0.0, 40.0);
    let (net, base) = water(WaterClass::Stream, 3.0, height);
    let (surfaces, _) = lay(&net, &base, &Beside::NOTHING);
    assert_eq!(water_at(&surfaces.sheets, on_the_line(140.0)), None);
    for along in [60.0, 100.0, 185.0, 240.0] {
        assert!(
            water_at(&surfaces.sheets, on_the_line(along)).is_some(),
            "no water at {along}"
        );
    }
}

#[test]
fn a_rough_slope_of_about_sixty_degrees_carries_its_water_all_the_way() {
    // 60 degrees on the whole over 80 m, and steeper and flatter by turns
    let height =
        |_: f64, y: f64| 900.0 - 1.75 * (y - 120.0).clamp(0.0, 80.0) + 0.5 * (y * 0.3).sin();
    let (net, base) = water(WaterClass::Stream, 3.0, height);
    let (surfaces, _) = lay(&net, &base, &Beside::NOTHING);
    // but for the lip itself, over which the first piece is tilted into the ground
    let dry: Vec<i32> = (124..210)
        .filter(|&along| water_at(&surfaces.sheets, on_the_line(f64::from(along))).is_none())
        .collect();
    assert!(dry.is_empty(), "no water at {dry:?} m");
}

#[test]
fn a_streambed_leans_until_its_corners_lie_in_a_rough_slope() {
    let mut corners = Vec::new();
    for seed in 0..8 {
        let turn = f64::from(seed);
        let (net, base) = water(WaterClass::Stream, 3.0, |x, y| {
            500.0 - 0.5 * y
                + 1.5 * (0.31 * x + turn).sin() * (0.23 * y + 2.0 * turn).cos()
                + 0.8 * (0.17 * x - 0.41 * y + turn).sin()
        });
        let (surfaces, ground) = lay(&net, &base, &Beside::NOTHING);
        corners.extend(
            shown_corners(&surfaces.sheets, &ground)
                .into_iter()
                .map(|corner| corner.over_m),
        );
    }
    corners.sort_by(f64::total_cmp);
    // 16 of them, up to 0.36 m, where every bed keeps the lean of its middle
    let worst = corners.last().copied().unwrap_or_default();
    assert!(
        corners.len() <= 5 && worst <= 0.2,
        "corners show: {corners:.2?}"
    );
}

#[test]
fn a_wide_stream_keeps_the_plain_sheets() {
    let (net, base) = water(WaterClass::Stream, 10.0, |_, y| 500.0 - 0.02 * y);
    let (surfaces, _) = lay(&net, &base, &Beside::NOTHING);
    assert_ne!(surfaces.objects.len(), 0);
    assert!(surfaces.objects.iter().all(|o| !is_bed(&o.model)));
}

#[test]
fn a_streambed_is_of_the_ground_it_lies_in() {
    let (net, base) = water(WaterClass::Stream, 3.0, |_, y| 500.0 - 0.05 * y);
    let bed = |p: Pt| {
        if p.1 < 250.0 {
            BedGround::Moss
        } else {
            BedGround::Leaf
        }
    };
    let beside = Beside {
        bed: &bed,
        ..Beside::NOTHING
    };
    let (surfaces, _) = lay(&net, &base, &beside);
    let near = |at: f64| {
        surfaces
            .objects
            .iter()
            .min_by(|a, b| (a.y - at).abs().total_cmp(&(b.y - at).abs()))
            .map(|o| o.model.clone())
            .unwrap_or_default()
    };
    assert!(near(120.0).contains("streambed_moss_"), "{}", near(120.0));
    assert!(near(360.0).contains("streambed_leaf_"), "{}", near(360.0));
}

#[test]
fn the_stones_of_a_streambed_stay_off_a_road() {
    let height = |_: f64, y: f64| 500.0 - 0.05 * y;
    let (net, base) = water(WaterClass::Stream, 3.0, height);
    let road = |y: f64| Carriageway {
        at: (202.0, y),
        half_m: 3.0,
        height_m: height(0.0, y - 100.0) - 1.5,
        ford: false,
    };
    let roads: Vec<Carriageway> = [248.0, 250.0, 252.0].into_iter().map(road).collect();
    let beside = Beside {
        roads: &roads,
        ..Beside::NOTHING
    };
    let (surfaces, _) = lay(&net, &base, &beside);
    for y in [248.0, 250.0, 252.0] {
        assert_eq!(water_at(&surfaces.sheets, (202.0, y)), None, "at {y}");
    }
}

fn sheet(centre: Pt, surface_m: f64) -> WaterSheet {
    WaterSheet {
        water: "1#0".to_owned(),
        centre,
        along: (0.0, 1.0),
        half_length_m: 12.0,
        half_width_m: 7.0,
        surface_m,
        slope: 0.0,
        bank: 0.0,
    }
}

#[test]
fn a_corner_shows_where_neither_ground_nor_water_covers_it() {
    let ground = grid(4.0, 200.0, |_, _| 10.0);
    // in the ground, and only just over it
    assert_eq!(
        shown_corners(&[sheet((100.0, 100.0), 9.9)], &ground),
        Vec::new()
    );
    let just = 10.0 + CORNER_OVER_M - 0.01;
    assert_eq!(
        shown_corners(&[sheet((100.0, 100.0), just)], &ground),
        Vec::new()
    );
    // in the air
    let one = shown_corners(&[sheet((100.0, 100.0), 10.5)], &ground);
    assert_eq!(one.len(), 4);
    assert!(one.iter().all(|c| (c.over_m - 0.5).abs() < 1e-6));
    // the next piece as high covers the two corners of the joint, for both of them
    let row = [sheet((100.0, 100.0), 10.5), sheet((100.0, 120.0), 10.5)];
    assert_eq!(shown_corners(&row, &ground).len(), 4);
    // water 0.3 m lower does not cover them, and they stand 0.3 m over it
    let stairs = [sheet((100.0, 100.0), 10.5), sheet((100.0, 120.0), 10.2)];
    let shown = shown_corners(&stairs, &ground);
    let over_water = shown.iter().filter(|c| c.sheet == 0 && c.at.1 > 100.0);
    assert!(over_water.clone().count() == 2 && over_water.clone().all(|c| c.over_m < 0.31));
    // a bank lifts one side
    let mut banked = sheet((100.0, 100.0), 10.0);
    banked.bank = 0.1;
    let shown = shown_corners(&[banked], &ground);
    assert_eq!(shown.len(), 2);
    assert!(shown.iter().all(|c| c.at.0 > 100.0));
}

#[test]
fn a_river_with_open_corners_is_told() {
    // a river laid on level ground with no channel dug for it: nothing covers its corners
    let (net, ground) = water(WaterClass::River, 15.0, |_, y| 500.0 - 0.01 * y);
    let levels = levels_of(&net, &ground);
    let planes = lake_planes(&ground, &net, &levels, &catalog());
    let mut levels = levels;
    for knot in levels.reach_surface.get_mut("1#0").unwrap() {
        knot.1 += 3.0;
    }
    let surfaces = surface_objects_beside(
        &ground,
        &net,
        &levels,
        &planes,
        &catalog(),
        7,
        &BTreeMap::new(),
        &Beside::NOTHING,
    );
    let shown = shown_corners(&surfaces.sheets, &ground);
    let told: Vec<_> = surfaces
        .findings
        .iter()
        .filter(|v| v.rule == Rule::WaterCorner)
        .collect();
    assert_eq!(told.len(), usize::from(!shown.is_empty()));
    assert_ne!(shown, Vec::new());
    assert!(told[0].message.contains("1#0"), "{}", told[0].message);
}

#[test]
fn a_river_on_a_hillside_stands_no_higher_than_its_lower_side() {
    let height = |x: f64, y: f64| 500.0 + 0.04 * x - 0.01 * y;
    let (net, base) = water(WaterClass::River, 15.0, height);
    let (surfaces, _) = lay(&net, &base, &Beside::NOTHING);
    for along in [60.0, 150.0, 240.0] {
        let p = on_the_line(along);
        let water = water_at(&surfaces.sheets, p).expect("water");
        let lower = base.sample_game(p.0 - 10.0, p.1);
        assert!(
            water <= lower + 0.05,
            "at {along}: {water:.2} over {lower:.2}"
        );
    }
}
