// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a player sees of the streams and rivers: no ladder of pieces down a steep bed, no sheet on a
//! road, stones that lie on their ground, a river that comes down to its falls, a stream that runs out where it ends, and the
//! steps that are left told.

mod waterfix;

use std::collections::BTreeMap;

use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::profile::RoadStrip;
use naves_core::validate::Rule;
use naves_core::water::BANK_FREEBOARD_M;
use naves_core::water::beds::carve;
use naves_core::water::levels::{Levels, RIVER_MAX_PITCH_DEG, STREAM_MAX_PITCH_DEG};
use naves_core::water::network::{FlowNetwork, NodeRef};
use naves_core::water::pieces::{
    BOULDERS_MAX_SLOPE, Beside, Carriageway, SLAB_MAX_SLOPE, STEP_JOINT_M, STONES_OFF_ROAD_M,
    Surfaces, carriageways, is_stone, lake_planes, lowered_surface, surface_objects_beside,
};
use naves_core::water::wet::WaterSheet;
use waterfix::{bent_line, boxed, catalog_with, grid, lake_of, levels_of, one_reach, rectangle};

/// The water models and three of the stone models of the game, at their real sizes.
fn catalog() -> naves_core::catalog::PieceCatalog {
    catalog_with(&[
        ("streams\\river_24_24", boxed(24.0, 24.0)),
        ("streams\\river_24_12", boxed(24.0, 12.0)),
        ("streams\\river_24_6", boxed(24.0, 6.0)),
        ("streams\\stream_14_24", boxed(14.0, 24.0)),
        ("streams\\stream_14_12", boxed(14.0, 12.0)),
        ("streams\\stream_14_6", boxed(14.0, 6.0)),
        ("streambed\\misc\\stones_sand_bar", boxed(10.61, 5.87)),
        ("streambed\\misc\\stones_sand_group_1", boxed(3.87, 4.37)),
        ("streambed\\misc\\stones_sand_group_3", boxed(4.05, 4.81)),
        ("ponds\\lake_50x50", boxed(52.0, 52.0)),
    ])
}

/// The surfaces of `net` over `base` with the levels solved and the beds dug, beside `beside`, and the ground they lie on.
fn lay(net: &FlowNetwork, base: &Heightmap, beside: &Beside<'_>) -> (Surfaces, Heightmap) {
    let levels = levels_of(net, base);
    let catalog = catalog();
    let planes = lake_planes(base, net, &levels, &catalog);
    let (carved, _) = carve(base, net, &levels, &BTreeMap::new(), 3.0, &planes);
    let surfaces = lay_on(net, &carved.heightmap, &levels, beside);
    (surfaces, carved.heightmap)
}

/// The surfaces of `net` on `ground` as it is, at `levels`.
fn lay_on(net: &FlowNetwork, ground: &Heightmap, levels: &Levels, beside: &Beside<'_>) -> Surfaces {
    let catalog = catalog();
    let planes = lake_planes(ground, net, levels, &catalog);
    surface_objects_beside(
        ground,
        net,
        levels,
        &planes,
        &catalog,
        7,
        &BTreeMap::new(),
        beside,
    )
}

/// The highest water at `p`.
fn water_at(sheets: &[WaterSheet], p: Pt) -> Option<f64> {
    sheets
        .iter()
        .filter_map(|sheet| sheet.surface_at(p))
        .max_by(f64::total_cmp)
}

/// A stream north from (200, 100), 300 m long, on `ground(metres along)`.
fn stream(ground: impl Fn(f64) -> f64) -> (FlowNetwork, Heightmap) {
    let base = grid(1.0, 500.0, |_, y| ground(y - 100.0));
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((200.0, 100.0), &[0.0], 300.0),
    );
    (net, base)
}

/// Gentle, then a wall 60 % steeper than the steepest a piece is tilted over 40 m, then gentle again.
fn steep_middle(along: f64) -> f64 {
    let wall = STREAM_MAX_PITCH_DEG.to_radians().tan() * 1.6;
    500.0 - 0.03 * along - wall * (along - 100.0).clamp(0.0, 40.0)
}

#[test]
fn a_bed_too_steep_for_a_sheet_is_dry_with_boulders_and_the_water_ends_in_the_ground() {
    let (net, base) = stream(steep_middle);
    let (surfaces, ground) = lay(&net, &base, &Beside::NOTHING);
    let limit = STREAM_MAX_PITCH_DEG.to_radians().tan() + 0.25;
    for sheet in &surfaces.sheets {
        assert!(
            sheet.slope.abs() <= limit + 1e-9,
            "a piece falls {:.2} at {:?}",
            sheet.slope,
            sheet.centre
        );
    }
    // no water in the middle of the wall, water above and below it
    for along in [110.0, 120.0, 130.0] {
        assert_eq!(
            water_at(&surfaces.sheets, (200.0, 100.0 + along)),
            None,
            "water on the wall at {along}"
        );
    }
    for along in [50.0, 90.0, 155.0, 250.0] {
        let p = (200.0, 100.0 + along);
        let water = water_at(&surfaces.sheets, p).unwrap_or(f64::NEG_INFINITY);
        assert!(
            water > ground.sample_game(p.0, p.1),
            "no water to see at {along}"
        );
    }
    // the ends at the wall lie in the bed
    for (sheet, side) in [
        (
            surfaces
                .sheets
                .iter()
                .filter(|s| s.centre.1 < 220.0)
                .max_by(|a, b| a.centre.1.total_cmp(&b.centre.1)),
            1.0,
        ),
        (
            surfaces
                .sheets
                .iter()
                .filter(|s| s.centre.1 > 220.0)
                .min_by(|a, b| a.centre.1.total_cmp(&b.centre.1)),
            -1.0,
        ),
    ] {
        let sheet = sheet.unwrap();
        let out = side * sheet.half_length_m;
        let end = (sheet.centre.0, sheet.centre.1 + out);
        let over = sheet.surface_m + out * sheet.slope - ground.sample_game(end.0, end.1);
        assert!(
            over < 0.05,
            "the end at {end:?} stands {over:.2} m over the bed"
        );
    }
    // boulders down the wall, never a slab
    let boulders: Vec<_> = surfaces
        .objects
        .iter()
        .filter(|o| is_stone(&o.id) && (205.0..235.0).contains(&o.y))
        .collect();
    assert!(boulders.len() >= 5, "{} groups", boulders.len());
    assert!(boulders.iter().all(|o| !o.model.contains("_bar")));
    assert_eq!(surfaces.counts.steps, 0, "{:?}", surfaces.findings);
}

/// The steps of the highest water over a line, less the fall of the bed: where two pieces meet.
fn steps(surfaces: &Surfaces) -> f64 {
    let mut worst = 0.0_f64;
    for (a, b) in surfaces.sheets.iter().zip(surfaces.sheets.iter().skip(1)) {
        for (one, side, other) in [(a, 1.0, b), (b, -1.0, a)] {
            let out = side * one.half_length_m;
            let end = (
                one.centre.0 + one.along.0 * out,
                one.centre.1 + one.along.1 * out,
            );
            let along =
                (end.0 - other.centre.0) * other.along.0 + (end.1 - other.centre.1) * other.along.1;
            if along.abs() <= other.half_length_m {
                let over =
                    one.surface_m + out * one.slope - (other.surface_m + along * other.slope);
                worst = worst.max(over);
            }
        }
    }
    worst
}

#[test]
fn a_stream_down_a_bumpy_slope_has_no_step_to_see() {
    // 5 to 60 % in turns of 8 m, all under the steepest pitch of a stream
    const GRADES: [f64; 8] = [0.05, 0.3, 0.6, 0.12, 0.45, 0.08, 0.55, 0.2];
    let (net, base) = stream(|along| {
        let mut height = 500.0;
        let mut left = along.max(0.0);
        for grade in GRADES.iter().cycle() {
            let here = left.min(8.0);
            height -= grade * here;
            left -= here;
            if left <= 0.0 {
                break;
            }
        }
        height
    });
    let (surfaces, _) = lay(&net, &base, &Beside::NOTHING);
    assert!(surfaces.sheets.len() > 10);
    let worst = steps(&surfaces);
    assert!(worst <= 0.2, "a step of {worst:.2} m");
}

#[test]
fn a_river_comes_down_ahead_of_a_weir() {
    // 1.2 m over 2 m: the surface is taken down before it, no steeper than the pieces are tilted, with water left
    let base = grid(1.0, 500.0, |_, y| {
        500.0 - 0.002 * y - 1.2 * ((y - 250.0) / 2.0).clamp(0.0, 1.0)
    });
    let net = one_reach(
        "1#0",
        WaterClass::River,
        12.0,
        bent_line((200.0, 100.0), &[0.0], 300.0),
    );
    let levels = levels_of(&net, &base);
    let planes = lake_planes(&base, &net, &levels, &catalog());
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    let knots = &levels.reach_surface["1#0"];
    let low = lowered_surface(
        &carved.heightmap,
        &net.reaches[0],
        knots,
        &[],
        knots[knots.len() - 1].1,
    );
    let tan = RIVER_MAX_PITCH_DEG.to_radians().tan();
    for pair in low.windows(2) {
        let run = pair[1].0 - pair[0].0;
        let fall = pair[0].1 - pair[1].1;
        assert!(fall >= -1e-9, "the river rises at {:.0}", pair[0].0);
        assert!(
            fall <= tan * run + 1e-6,
            "{fall:.2} m over {run:.1} m at {:.0}",
            pair[0].0
        );
        // the bed runs out to the top of its banks at both ends
        if !(24.0..=276.0).contains(&pair[0].0) {
            continue;
        }
        let bed = carved.heightmap.sample_game(200.0, 100.0 + pair[0].0);
        assert!(pair[0].1 - bed > 0.4, "{:.2} m of water", pair[0].1 - bed);
    }
    let surfaces = lay_on(&net, &carved.heightmap, &levels, &Beside::NOTHING);
    let worst = steps(&surfaces);
    assert!(worst <= 0.2, "a step of {worst:.2} m");
    assert_eq!(surfaces.counts.steps, 0);
}

#[test]
fn a_river_runs_on_down_a_rapid() {
    // 9 m over 24 m, about 20 degrees: too high to come down ahead of it, and no place for a river to run dry
    let base = grid(1.0, 500.0, |_, y| {
        500.0 - 0.002 * y - 9.0 * ((y - 250.0) / 24.0).clamp(0.0, 1.0)
    });
    let net = one_reach(
        "1#0",
        WaterClass::River,
        12.0,
        bent_line((200.0, 100.0), &[0.0], 300.0),
    );
    let (surfaces, ground) = lay(&net, &base, &Beside::NOTHING);
    // but for the ends, where the bed runs out to the top of its banks
    for y in (125..375).map(f64::from) {
        let water = water_at(&surfaces.sheets, (200.0, y)).unwrap_or(f64::NEG_INFINITY);
        assert!(water > ground.sample_game(200.0, y), "dry at {y}");
    }
    let worst = steps(&surfaces);
    assert!(worst <= 0.2, "a step of {worst:.2} m");
}

/// A road 6 m wide across the stream at `y`, as places of its ground.
fn road_across(y: f64, ford: bool) -> Vec<Carriageway> {
    (150..=250)
        .map(|x| Carriageway {
            at: (f64::from(x), y),
            half_m: 3.0,
            height_m: 495.0,
            ford,
        })
        .collect()
}

#[test]
fn no_sheet_shows_on_a_road_that_is_no_ford() {
    let (net, base) = stream(|along| 500.0 - 0.01 * along);
    for ford in [false, true] {
        let roads = road_across(250.0, ford);
        let beside = Beside {
            roads: &roads,
            bare: &|_| false,
            ..Beside::NOTHING
        };
        let (surfaces, ground) = lay(&net, &base, &beside);
        let wet = |y: f64| {
            let p = (200.0, y);
            water_at(&surfaces.sheets, p).is_some_and(|h| h > ground.sample_game(p.0, p.1) + 0.03)
        };
        for y in [248.0, 250.0, 252.0] {
            assert_eq!(wet(y), ford, "ford {ford}: water at y = {y}");
        }
        assert!(
            wet(235.0) && wet(265.0),
            "the water stops far from the road"
        );
    }
}

#[test]
fn the_water_goes_on_under_a_road_that_is_carried_over_its_bed() {
    // the last piece of a road before a bridge reaches over the bed, metres above it
    let (net, base) = stream(|along| 500.0 - 0.01 * along);
    let mut roads = road_across(250.0, false);
    for road in &mut roads {
        road.height_m = 502.0;
    }
    let beside = Beside {
        roads: &roads,
        bare: &|_| false,
        ..Beside::NOTHING
    };
    let (surfaces, ground) = lay(&net, &base, &beside);
    for y in (240..=260).map(f64::from) {
        let water = water_at(&surfaces.sheets, (200.0, y)).unwrap_or(f64::NEG_INFINITY);
        assert!(water > ground.sample_game(200.0, y), "dry at {y}");
    }
}

#[test]
fn a_road_along_a_stream_makes_the_water_narrower() {
    // the road's edge lies a little under the water, 2.5 m beside the line: the sheet stays off it and is not interrupted
    let (net, base) = stream(|along| 500.0 - 0.01 * along);
    let road: Vec<Carriageway> = (100..=400)
        .map(|y| Carriageway {
            at: (206.0, f64::from(y)),
            half_m: 3.0,
            height_m: 495.0,
            ford: false,
        })
        .collect();
    let levels = levels_of(&net, &base);
    let planes = lake_planes(&base, &net, &levels, &catalog());
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    let mut ground = carved.heightmap;
    let size = usize::try_from(ground.size).unwrap();
    for (n, h) in ground.h.iter_mut().enumerate() {
        if n % size >= 203 {
            *h = h.min(base.h[n] - 0.6);
        }
    }
    let beside = Beside {
        roads: &road,
        bare: &|_| false,
        ..Beside::NOTHING
    };
    let surfaces = lay_on(&net, &ground, &levels, &beside);
    for y in (110..390).map(f64::from) {
        for x in [203.5, 205.0, 206.0] {
            let over =
                water_at(&surfaces.sheets, (x, y)).map_or(0.0, |h| h - ground.sample_game(x, y));
            assert!(over < 0.1, "{over:.2} m of water on the road at ({x}, {y})");
        }
        assert!(
            water_at(&surfaces.sheets, (200.0, y)).is_some(),
            "the stream is interrupted at {y}"
        );
    }
}

#[test]
fn a_road_strip_gives_places_but_its_bridge_does_not() {
    let base = grid(2.0, 200.0, |_, _| 10.0);
    let strip = RoadStrip {
        joints: vec![(20.0, 50.0, 10.0), (60.0, 50.0, 10.0), (100.0, 50.0, 10.0)],
        half_width: 4.0,
        bridge: vec![false, true],
        slots: vec![0, 1],
        junction: Vec::new(),
        side_slope: Vec::new(),
        rank: 1,
    };
    let places = carriageways(&[strip], &[], &base, &|p| p.0 < 30.0);
    assert!(places.len() >= 40);
    assert!(places.iter().all(|c| c.at.0 <= 60.0 + 1e-9));
    assert!(places.iter().all(|c| (c.half_m - 4.0).abs() < 1e-12));
    assert!(places.iter().all(|c| c.ford == (c.at.0 < 30.0)));
}

#[test]
fn stones_stay_off_the_roads() {
    let (net, base) = stream(|along| 500.0 - 0.01 * along);
    // a group is laid every 15 m, one of them at y = 242.5
    let roads = road_across(242.5, true);
    let near = |surfaces: &Surfaces| {
        surfaces
            .objects
            .iter()
            .filter(|o| is_stone(&o.id))
            .filter(|o| (o.y - 242.5).abs() < 3.0 + STONES_OFF_ROAD_M + 2.0)
            .count()
    };
    let (without, _) = lay(&net, &base, &Beside::NOTHING);
    let (with, _) = lay(
        &net,
        &base,
        &Beside {
            roads: &roads,
            bare: &|_| false,
            ..Beside::NOTHING
        },
    );
    assert!(near(&without) > 0, "the fixture has no stone at the road");
    assert_eq!(near(&with), 0);
}

#[test]
fn stones_lie_on_their_slope_and_no_slab_on_rock_or_a_slope() {
    // The game tilts the boulder groups to the slope itself (`slopelandcontact`), so they are written level; a slab it
    // leaves alone, so that one is written tilted.
    for (slope, slab) in [(0.4_f64, false), (0.1, true)] {
        let (net, base) = stream(|along| 700.0 - slope * along);
        let (surfaces, ground) = lay(&net, &base, &Beside::NOTHING);
        let (mut seen, mut tilted) = (0, 0);
        for stone in surfaces.objects.iter().filter(|o| is_stone(&o.id)) {
            if !(120.0..380.0).contains(&stone.y) {
                continue;
            }
            let level = surfaces.levels[&stone.id];
            let off = level.height - ground.sample_game(stone.x, stone.y);
            assert!((-0.8..0.05).contains(&off), "{off:.2} m off the ground");
            if !stone.model.contains("_bar") {
                assert!(
                    level.pitch.abs() < 1e-12,
                    "boulders tilted by {:.2}",
                    level.pitch
                );
                seen += usize::from(!slab);
                continue;
            }
            assert!(slab, "a slab on a slope of {slope}");
            seen += 1;
            // its length lies in the slope: its ends are as high as the ground 2 m off
            let (sin, cos) = stone.yaw.sin_cos();
            let at = |d: f64| ground.sample_game(stone.x + d * sin, stone.y + d * cos);
            let fall = (at(2.0) - at(-2.0)) / 4.0;
            assert!(
                (level.pitch.tan() - fall).abs() < 0.08,
                "pitch {:.2} on ground of {fall:.2}",
                level.pitch.tan()
            );
            tilted += usize::from(level.pitch.abs() > 0.05);
        }
        assert!(!slab || tilted >= 1, "no tilted slab");
        assert!(seen >= if slab { 1 } else { 10 }, "{seen} stones");
    }
    // on gentle ground there are slabs, but none on rock
    let (net, base) = stream(|along| 500.0 - 0.01 * along);
    let slabs = |rocky: bool| {
        let (surfaces, _) = lay(
            &net,
            &base,
            &Beside {
                roads: &[],
                bare: &|_| rocky,
                ..Beside::NOTHING
            },
        );
        surfaces
            .objects
            .iter()
            .filter(|o| o.model.contains("_bar"))
            .count()
    };
    assert!(slabs(false) > 0);
    assert_eq!(slabs(true), 0);
    const { assert!(SLAB_MAX_SLOPE < BOULDERS_MAX_SLOPE) };
}

#[test]
fn a_stream_that_ends_in_nothing_runs_out() {
    let (net, base) = stream(|along| 500.0 - 0.01 * along);
    let (surfaces, ground) = lay(&net, &base, &Beside::NOTHING);
    let depth = net.reaches[0].channel.depth_m;
    let cut = |along: f64| {
        base.sample_game(200.0, 100.0 + along) - ground.sample_game(200.0, 100.0 + along)
    };
    assert!(cut(150.0) > depth * 0.8, "{:.2} m deep", cut(150.0));
    // no deeper than a small stream lies in the ground
    assert!(cut(299.0) < 0.5, "{:.2} m deep at the end", cut(299.0));
    // it rises evenly, no wall
    let mut before = cut(280.0);
    for along in (281..=299).map(f64::from) {
        let here = cut(along);
        assert!(before - here < 0.25, "a wall in the bed at {along}");
        before = here;
    }
    // the last sheet ends in the ground
    let last = surfaces
        .sheets
        .iter()
        .max_by(|a, b| a.centre.1.total_cmp(&b.centre.1))
        .unwrap();
    let end = last.centre.1 + last.half_length_m;
    let over = last.surface_m + last.half_length_m * last.slope - ground.sample_game(200.0, end);
    assert!(over < 0.02, "the water ends {over:.2} m over the ground");
}

#[test]
fn a_river_that_flows_into_lower_water_is_a_step_that_is_told() {
    // the river ends at the shore of a lake two and a half metres lower, more than its last sheet can come down; the ground beside both stands over the water, so that the lake
    // has a shore and the river no edge that shows
    let base = grid(1.0, 600.0, |x, y| {
        let river = (x - 300.0).abs() < 6.0 && y <= 200.0;
        let lake = (x - 300.0).abs() < 40.0 && (199.5..=240.5).contains(&y);
        if lake {
            497.0
        } else if river {
            // the bed runs out where the river starts
            499.0 + 2.3 * ((115.0 - y) / 15.0).clamp(0.0, 1.0)
        } else {
            502.0
        }
    });
    let mut net = one_reach(
        "1#0",
        WaterClass::River,
        12.0,
        bent_line((300.0, 100.0), &[0.0], 100.0),
    );
    net.reaches[0].downstream = Some(NodeRef::Lake("lake".to_string()));
    net.lakes
        .push(lake_of("lake", rectangle((300.0, 220.0), 80.0, 41.0, 0.0)));
    let mut levels = levels_of(&net, &base);
    levels.lake_level.insert("lake".to_string(), 498.5);
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 501.0), (100.0, 501.0)]);
    levels.reach_bank_top.insert(
        "1#0".to_string(),
        vec![
            (0.0, 501.0 + BANK_FREEBOARD_M),
            (100.0, 501.0 + BANK_FREEBOARD_M),
        ],
    );
    let surfaces = lay_on(&net, &base, &levels, &Beside::NOTHING);
    let told: Vec<_> = surfaces
        .findings
        .iter()
        .filter(|v| v.rule == Rule::WaterStep)
        .collect();
    assert_eq!(told.len(), 1, "{:?}", surfaces.findings);
    assert!(
        told[0].message.contains("steps down"),
        "{}",
        told[0].message
    );
    assert!((told[0].at.1 - 200.0).abs() < 1.0);
    assert_eq!(surfaces.counts.steps, 1);
    const { assert!(STEP_JOINT_M < 0.5) };
}

/// `rivers` rivers `apart` metres from each other, `length` metres long, that wind side by side and fall by 6 %.
fn side_by_side(rivers: u32, apart: f64, length: f64) -> (FlowNetwork, Heightmap) {
    let base = grid(2.0, length + 200.0, |_, y| 500.0 - 0.06 * y);
    let bends = [0.0, 35.0, -20.0, 40.0, -35.0, 10.0, -45.0];
    let turns: Vec<f64> = (45..)
        .step_by(45)
        .take_while(|&at| f64::from(at) <= length)
        .zip(bends.into_iter().cycle())
        .map(|(_, turn)| turn)
        .collect();
    let mut reaches = Vec::new();
    for river in 0..rivers {
        let line = bent_line(
            (length / 2.0 + f64::from(river) * apart, 100.0),
            &turns,
            45.0,
        );
        let id = format!("{}#0", river + 1);
        let mut reach = one_reach(&id, WaterClass::River, 14.0, line).reaches;
        let nodes = [i64::from(river) * 2 + 1, i64::from(river) * 2 + 2];
        for reach in &mut reach {
            reach.nodes = nodes;
        }
        reaches.append(&mut reach);
    }
    let net = FlowNetwork {
        reaches,
        lakes: Vec::new(),
        confluences: Vec::new(),
    };
    (net, base)
}

/// Every sheet of these rivers has many others near it, which is what the fit has its limit of work for. No place may be dry
/// for it.
#[test]
fn rivers_that_run_on_top_of_each_other_have_water_all_along() {
    let (net, base) = side_by_side(5, 2.0, 300.0);
    let (surfaces, _) = lay(&net, &base, &Beside::NOTHING);
    for reach in &net.reaches {
        let dry = reach
            .points
            .iter()
            .filter(|&&p| water_at(&surfaces.sheets, p).is_none())
            .count();
        assert_eq!(dry, 0, "{} is dry at {dry} of its points", reach.id);
    }
}
