// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! No edge and no end of the water hangs in the air: the sheets of a river reach into both of its banks
//! and round its bends, water that stops ends in the ground, and a stream does not cut the shore of the lake it flows into.

mod waterfix;

use std::collections::BTreeMap;

use naves_core::catalog::PieceCatalog;
use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::water::beds::carve;
use naves_core::water::beside::hanging_edges;
use naves_core::water::crossings::{ReachSpan, SpanKind, Spans};
use naves_core::water::levels::Levels;
use naves_core::water::network::{FlowNetwork, NodeRef};
use naves_core::water::pieces::{
    Beside, Carriageway, RIVER_ORIGIN_BELOW_SURFACE_M, Surfaces, lake_planes,
    surface_objects_beside,
};
use naves_core::water::wet::WaterSheet;
use waterfix::{bent_line, boxed, catalog_with, circle, grid, lake_of, levels_of, one_reach};

/// The sheets of the rivers and streams, the planes of the lakes and the streambeds, at their real sizes.
fn catalog() -> PieceCatalog {
    catalog_with(&[
        ("streams\\river_24_24", boxed(24.0, 24.0)),
        ("streams\\river_24_12", boxed(24.0, 12.0)),
        ("streams\\river_24_6", boxed(24.0, 6.0)),
        ("streams\\stream_14_24", boxed(14.0, 24.0)),
        ("streams\\stream_14_12", boxed(14.0, 12.0)),
        ("streams\\stream_14_6", boxed(14.0, 6.0)),
        ("streambed\\streambed_sand_long_straight", boxed(14.0, 24.0)),
        (
            "streambed\\streambed_sand_short_straight",
            boxed(14.0, 12.0),
        ),
        ("streambed\\streambed_sand_short_arrow", boxed(6.0, 12.0)),
        ("ponds\\lake_50x50", boxed(52.0, 52.0)),
    ])
}

fn lay_on(net: &FlowNetwork, base: &Heightmap, ground: &Heightmap, spans: &Spans) -> Surfaces {
    let levels = levels_of(net, base);
    let planes = lake_planes(base, net, &levels, &catalog());
    surface_objects_beside(
        ground,
        net,
        &levels,
        &planes,
        &catalog(),
        7,
        spans,
        &Beside::NOTHING,
    )
}

/// The water of `net` over `base`, and the ground it is dug into.
fn lay(net: &FlowNetwork, base: &Heightmap) -> (Surfaces, Heightmap, Levels) {
    let levels = levels_of(net, base);
    let planes = lake_planes(base, net, &levels, &catalog());
    let (carved, _) = carve(base, net, &levels, &BTreeMap::new(), 3.0, &planes);
    let surfaces = lay_on(net, base, &carved.heightmap, &BTreeMap::new());
    (surfaces, carved.heightmap, levels)
}

/// How far the edges of the sheets hang over the ground and over the next water under them, at the worst, and where. The
/// places within `ends` metres of the two ends of the line `points` are left out.
fn hangs(sheets: &[WaterSheet], ground: &Heightmap, points: &[Pt], ends: f64) -> (f64, Pt) {
    let mut worst = (0.0, (0.0, 0.0));
    for (own, sheet) in sheets.iter().enumerate() {
        for k in 0..=20 {
            let share = f64::from(k) / 10.0 - 1.0;
            for (along, left) in [(share, 1.0), (share, -1.0), (1.0, share), (-1.0, share)] {
                let (a, l) = (along * sheet.half_length_m, left * sheet.half_width_m);
                let p = (
                    sheet.centre.0 + a * sheet.along.0 - l * sheet.along.1,
                    sheet.centre.1 + a * sheet.along.1 + l * sheet.along.0,
                );
                let far = |end: Option<&Pt>| {
                    end.is_some_and(|end| (end.0 - p.0).hypot(end.1 - p.1) > ends)
                };
                if !(far(points.first()) && far(points.last())) {
                    continue;
                }
                let edge = sheet.surface_m + a * sheet.slope - l * sheet.bank;
                let under = sheets
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != own)
                    .filter_map(|(_, other)| other.surface_at(p))
                    .fold(ground.sample_game(p.0, p.1), f64::max);
                if edge - under > worst.0 {
                    worst = (edge - under, p);
                }
            }
        }
    }
    worst
}

fn river(points: Vec<Pt>) -> FlowNetwork {
    one_reach("1#0", WaterClass::River, 15.0, points)
}

#[test]
fn both_edges_of_a_river_lie_in_its_banks() {
    // the ground falls sideways, so that the two banks stand differently far from the line
    let base = grid(4.0, 500.0, |x, y| {
        500.0 + 0.06 * (x - 202.0) - 0.01 * y + 0.4 * (y * 0.13).sin() * (x * 0.17).cos()
    });
    let points = bent_line((202.0, 100.0), &[3.0], 300.0);
    let net = river(points.clone());
    let (surfaces, ground, _) = lay(&net, &base);
    let (over, at) = hangs(&surfaces.sheets, &ground, &points, 20.0);
    assert!(over <= 0.15, "an edge {over:.2} m in the air at {at:?}");
}

/// A river of four bends of `turn` degrees over ground that falls by `fall` to the north, with its line.
fn falling_bends(fall: f64, turn: f64) -> (FlowNetwork, Heightmap, Vec<Pt>) {
    let base = grid(4.0, 600.0, |_, y| 500.0 - fall * y);
    let points = bent_line((150.0, 100.0), &[0.0, turn, 0.0, turn], 60.0);
    (river(points.clone()), base, points)
}

#[test]
fn no_sheet_of_a_falling_river_shows_its_edge_at_a_bend() {
    for fall in [0.01, 0.04, 0.1, 0.2] {
        for turn in [15.0, 25.0, 40.0] {
            let (net, base, points) = falling_bends(fall, turn);
            let (surfaces, ground, _) = lay(&net, &base);
            let (over, at) = hangs(&surfaces.sheets, &ground, &points, 20.0);
            assert!(
                over <= 0.15,
                "fall {fall}, turn {turn}: {over:.2} m in the air at {at:?}"
            );
        }
    }
}

#[test]
fn a_river_fitted_at_its_bends_stays_wet() {
    for fall in [0.04, 0.1, 0.2] {
        let (net, base, points) = falling_bends(fall, 40.0);
        let (surfaces, ground, _) = lay(&net, &base);
        for pair in points.windows(2) {
            for k in 0..30 {
                let share = f64::from(k) / 30.0;
                let p = (
                    pair[0].0 + (pair[1].0 - pair[0].0) * share,
                    pair[0].1 + (pair[1].1 - pair[0].1) * share,
                );
                // the water starts and ends in the ground
                if [points[0], points[points.len() - 1]]
                    .iter()
                    .any(|end| (end.0 - p.0).hypot(end.1 - p.1) < 20.0)
                {
                    continue;
                }
                let water = surfaces
                    .sheets
                    .iter()
                    .filter_map(|sheet| sheet.surface_at(p))
                    .fold(f64::NEG_INFINITY, f64::max);
                let deep = water - ground.sample_game(p.0, p.1);
                assert!(deep > 0.05, "fall {fall}: {deep:.2} m of water at {p:?}");
            }
        }
    }
}

#[test]
fn every_piece_of_a_river_lies_in_the_sheet_it_shows() {
    let mut leaning = 0;
    // the wide one has rows side by side
    for (fall, bed) in [(0.04, 15.0), (0.1, 15.0), (0.04, 30.0), (0.1, 30.0)] {
        let (_, base, points) = falling_bends(fall, 40.0);
        let net = one_reach("1#0", WaterClass::River, bed, points);
        let (surfaces, _, _) = lay(&net, &base);
        for object in &surfaces.objects {
            if !object.model.contains("river_24_") {
                continue;
            }
            let level = &surfaces.levels[&object.id];
            leaning += usize::from(level.bank.abs() > 0.01);
            let p = (object.x, object.y);
            let height = level.height + RIVER_ORIGIN_BELOW_SURFACE_M;
            let off = surfaces
                .sheets
                .iter()
                .filter(|sheet| (sheet.bank - level.bank).abs() < 1e-6)
                .filter_map(|sheet| sheet.surface_at(p))
                .map(|surface| (surface - height).abs())
                .fold(f64::INFINITY, f64::min);
            assert!(off < 0.05, "a piece {off:.2} m off its sheet at {p:?}");
        }
    }
    assert!(leaning > 0, "no piece leans");
}

#[test]
fn a_river_is_not_fitted_onto_a_road() {
    let (net, base, points) = falling_bends(0.1, 40.0);
    let levels = levels_of(&net, &base);
    let planes = lake_planes(&base, &net, &levels, &catalog());
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    // a road past the bends on either side, on the ground as it is dug
    for aside in [-16.0, -13.0, 13.0, 16.0] {
        for bend in &points[1..4] {
            let roads: Vec<Carriageway> = (-25..=25)
                .map(|k| {
                    let at = (bend.0 + aside, bend.1 + f64::from(k));
                    Carriageway {
                        at,
                        half_m: 2.0,
                        height_m: carved.heightmap.sample_game(at.0, at.1),
                        ford: false,
                    }
                })
                .collect();
            let beside = Beside {
                roads: &roads,
                ..Beside::NOTHING
            };
            let surfaces = surface_objects_beside(
                &carved.heightmap,
                &net,
                &levels,
                &planes,
                &catalog(),
                7,
                &BTreeMap::new(),
                &beside,
            );
            for road in &roads {
                let over = surfaces
                    .sheets
                    .iter()
                    .filter_map(|sheet| sheet.surface_at(road.at))
                    .fold(f64::NEG_INFINITY, f64::max)
                    - road.height_m;
                assert!(
                    over <= 0.03,
                    "{over:.2} m of water on the road at {:?}, {aside} m aside",
                    road.at
                );
            }
        }
    }
}

#[test]
fn the_shore_of_a_river_aslant_to_the_grid_is_no_saw() {
    let base = grid(4.0, 600.0, |_, y| 500.0 - 0.002 * y);
    // a wide river and one two cells wide: its bed, and where the shore lies at least and how far it wanders at most
    for (bed_m, least, wander) in [
        (15.0, 6.0, 4.0),
        (8.0, 3.2, 3.6),
        (7.9, 3.2, 3.6),
        (6.8, 2.8, 3.6),
    ] {
        for turn in [20.0, 35.0, 45.0_f64] {
            let points = bent_line((150.0, 100.0), &[turn], 350.0);
            let net = one_reach("1#0", WaterClass::River, bed_m, points);
            let (surfaces, ground, _) = lay(&net, &base);
            let (sin, cos) = turn.to_radians().sin_cos();
            // how far from the line the water reaches, metre by metre
            let shore: Vec<f64> = (60..290)
                .map(|along| {
                    let along = f64::from(along);
                    (0..100)
                        .map(|k| f64::from(k) * 0.2)
                        .take_while(|out| {
                            let p = (
                                150.0 + along * sin + out * cos,
                                100.0 + along * cos - out * sin,
                            );
                            let ground = ground.sample_game(p.0, p.1);
                            surfaces.sheets.iter().any(|sheet| {
                                sheet.surface_at(p).is_some_and(|water| water > ground)
                            })
                        })
                        .last()
                        .unwrap_or(0.0)
                })
                .collect();
            let narrow = shore.iter().copied().fold(f64::INFINITY, f64::min);
            let wide = shore.iter().copied().fold(0.0, f64::max);
            assert!(
                narrow > least && wide - narrow <= wander,
                "bed {bed_m}, turn {turn}: the shore lies {narrow:.1} to {wide:.1} m from the line"
            );
        }
    }
}

#[test]
fn a_river_lies_low_in_its_trough_but_not_at_a_ford() {
    let base = grid(4.0, 500.0, |_, y| 500.0 - 0.01 * y);
    let net = river(bent_line((202.0, 100.0), &[0.0], 300.0));
    let (surfaces, ground, levels) = lay(&net, &base);
    let water = |surfaces: &Surfaces, along: f64| {
        surfaces
            .sheets
            .iter()
            .filter_map(|sheet| sheet.surface_at((202.0, 100.0 + along)))
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let planned = |along: f64| {
        let knots = &levels.reach_surface["1#0"];
        let after = knots.partition_point(|knot| knot.0 <= along);
        let (a, b) = (knots[after - 1], knots[after]);
        a.1 + (b.1 - a.1) * (along - a.0) / (b.0 - a.0)
    };
    for along in [50.0, 90.0, 150.0] {
        let low = planned(along) - water(&surfaces, along);
        assert!((0.5..=1.0).contains(&low), "{low:.2} m lower at {along}");
        let deep = water(&surfaces, along) - ground.sample_game(202.0, 100.0 + along);
        assert!(deep > 0.5, "{deep:.2} m of water at {along}");
    }
    let ford = ReachSpan {
        kind: SpanKind::Ford,
        ..ReachSpan::left_out(140.0, 160.0)
    };
    let spans = BTreeMap::from([("1#0".to_owned(), vec![ford])]);
    let forded = lay_on(&net, &base, &ground, &spans);
    let low = planned(150.0) - water(&forded, 150.0);
    assert!(low.abs() < 0.1, "{low:.2} m lower at the ford");
}

#[test]
fn a_stream_ends_in_the_ground_before_a_wall() {
    // a wall of 14 m over 4 m, and gentle ground above and below
    for slope in [0.05, 0.3, 0.6] {
        let base = grid(4.0, 600.0, |_, y| {
            700.0 - slope * y - 14.0 * ((y - 240.0) / 4.0).clamp(0.0, 1.0)
        });
        let points = bent_line((202.0, 100.0), &[0.0], 300.0);
        let net = one_reach("1#0", WaterClass::Stream, 3.0, points);
        let (surfaces, ground, _) = lay(&net, &base);
        for sheet in &surfaces.sheets {
            for end in [-1.0, 1.0] {
                let out = end * (sheet.half_length_m + 0.25);
                let p = (
                    sheet.centre.0 + out * sheet.along.0,
                    sheet.centre.1 + out * sheet.along.1,
                );
                let water = sheet.surface_m + end * sheet.half_length_m * sheet.slope;
                let over = water - ground.sample_game(p.0, p.1);
                let goes_on = surfaces
                    .sheets
                    .iter()
                    .any(|other| other.surface_at(p).is_some());
                assert!(
                    goes_on || over <= 0.3,
                    "slope {slope}: an end {over:.2} m in the air at {p:?}"
                );
            }
        }
        let far = |y: f64| {
            surfaces
                .sheets
                .iter()
                .any(|sheet| sheet.surface_at((202.0, y)).is_some())
        };
        assert!(far(200.0) && far(300.0), "the water above or below is gone");
    }
}

#[test]
fn a_stream_does_not_cut_the_shore_of_its_lake() {
    let centre = (300.0, 300.0);
    let base = grid(4.0, 600.0, |_, _| 500.0);
    let mut hanging = Vec::new();
    for class in [WaterClass::Stream, WaterClass::Creek] {
        // the line meets the round lake of 60 m radius beside its middle: straight on, aslant and along the shore
        for (heading, offset) in [0.0, 20.0_f64]
            .into_iter()
            .flat_map(|h| [0.0, 25.0, 45.0, 55.0_f64].map(|o| (h, o)))
        {
            for outflow in [false, true] {
                let (sin, cos) = heading.to_radians().sin_cos();
                let half_chord = (60.0_f64 * 60.0 - offset * offset).sqrt();
                // half a metre inside the shore at the lake, 200 m from the middle at the other end
                let from = if outflow { half_chord - 0.5 } else { -200.0 };
                let length = 200.0 - half_chord + 0.5;
                let start = (
                    centre.0 + offset * cos + from * sin,
                    centre.1 - offset * sin + from * cos,
                );
                let mut net = one_reach("1#0", class, 3.0, bent_line(start, &[heading], length));
                net.lakes = vec![lake_of("osm/way/9", circle(centre, 60.0, 60))];
                if !outflow {
                    net.reaches[0].downstream = Some(NodeRef::Lake("osm/way/9".to_owned()));
                }
                let (surfaces, ground, _) = lay(&net, &base);
                let case = format!("{class:?} {heading} deg, {offset} m, outflow {outflow}");
                let lake = surfaces.sheets.iter().any(|s| s.water == "osm/way/9");
                assert!(lake, "the lake is gone: {case}");
                let edges = hanging_edges(&surfaces.sheets, &|water| water == "osm/way/9", &|p| {
                    ground.sample_game(p.0, p.1)
                });
                if !edges.is_empty() {
                    hanging.push(case);
                }
            }
        }
    }
    assert_eq!(hanging, Vec::<String>::new());
}

#[test]
fn a_stream_is_seen_to_run_into_its_lake() {
    let centre = (300.0, 300.0);
    for fall in [0.0, 0.01, 0.05] {
        for heading in [0.0, 20.0_f64] {
            let (sin, cos) = heading.to_radians().sin_cos();
            // the land falls towards the lake and is flat around it
            let base = grid(4.0, 600.0, |x, y| {
                let along = (x - centre.0) * sin + (y - centre.1) * cos;
                500.0 + fall * (-60.0 - along).max(0.0)
            });
            let start = (centre.0 - 200.0 * sin, centre.1 - 200.0 * cos);
            let mut net = one_reach(
                "1#0",
                WaterClass::Stream,
                3.0,
                bent_line(start, &[heading], 140.5),
            );
            net.lakes = vec![lake_of("osm/way/9", circle(centre, 60.0, 60))];
            net.reaches[0].downstream = Some(NodeRef::Lake("osm/way/9".to_owned()));
            let (surfaces, ground, _) = lay(&net, &base);
            let dry: Vec<i32> = (110..=145)
                .filter(|&along| {
                    let along = f64::from(along);
                    let p = (start.0 + along * sin, start.1 + along * cos);
                    let water = surfaces
                        .sheets
                        .iter()
                        .filter_map(|sheet| sheet.surface_at(p))
                        .fold(f64::NEG_INFINITY, f64::max);
                    water < ground.sample_game(p.0, p.1) + 0.03
                })
                .collect();
            // its last piece ends in the ground of the shore
            assert!(dry.len() <= 3, "fall {fall}, heading {heading}: {dry:?}");
        }
    }
}

/// The metres of the outline of the streambeds of `water` that lie on seen water of the lake: no more than 2 cm under its
/// surface. A bed goes on 2 m past its flat part at either end and comes down by 0.6 m there, at scale 1. And the square metres of
/// their flat parts over the bed of the lake, which show under its clear water too.
fn over_the_lake(surfaces: &Surfaces, ground: &Heightmap, water: &str, lake: &str) -> (f64, f64) {
    let level = |p: Pt| {
        let of_lake = surfaces.sheets.iter().filter(|sheet| sheet.water == lake);
        of_lake
            .filter_map(|sheet| sheet.surface_at(p))
            .find(|level| *level > ground.sample_game(p.0, p.1) + 0.02)
    };
    let (mut metres, mut square) = (0.0, 0.0);
    for sheet in surfaces.sheets.iter().filter(|sheet| sheet.water == water) {
        let (long, wide) = (sheet.half_length_m, sheet.half_width_m);
        // the piece of the bends is 6 m wide and 8 m long without its ends, the others are 14 m wide
        let bend = (long / wide - 4.0 / 3.0).abs() < 0.04;
        let scale = if bend { wide / 3.0 } else { wide / 7.0 };
        let end = long + 2.0 * scale;
        for k in -20..=20 {
            let share = f64::from(k) / 20.0;
            for (along, across, drop, step) in [
                (end, share * wide, 0.6 * scale, wide / 20.0),
                (-end, share * wide, 0.6 * scale, wide / 20.0),
                (share * long, wide, 0.0, long / 20.0),
                (share * long, -wide, 0.0, long / 20.0),
            ] {
                let p = (
                    sheet.centre.0 + sheet.along.0 * along - sheet.along.1 * across,
                    sheet.centre.1 + sheet.along.1 * along + sheet.along.0 * across,
                );
                let own = sheet.surface_m + along * sheet.slope - across * sheet.bank - drop;
                if level(p).is_some_and(|level| own > level - 0.02) {
                    metres += step;
                }
            }
            for step in -20..=20 {
                let (along, across) = (f64::from(step) / 20.0 * long, share * wide);
                let p = (
                    sheet.centre.0 + sheet.along.0 * along - sheet.along.1 * across,
                    sheet.centre.1 + sheet.along.1 * along + sheet.along.0 * across,
                );
                let own = sheet.surface_m + along * sheet.slope - across * sheet.bank;
                if level(p).is_some() && own > ground.sample_game(p.0, p.1) + 0.02 {
                    square += long * wide / 400.0;
                }
            }
        }
    }
    (metres, square)
}

#[test]
fn no_edge_of_a_stream_lies_on_the_lake_it_meets() {
    let centre = (300.0, 300.0);
    let mut on_the_lake = Vec::new();
    for fall in [0.0, 0.01, 0.05, 0.2] {
        for heading in [0.0, 20.0, 45.0_f64] {
            for offset in [0.0, 25.0, 45.0_f64] {
                let (sin, cos) = heading.to_radians().sin_cos();
                let base = grid(4.0, 600.0, |x, y| {
                    let along = (x - centre.0) * sin + (y - centre.1) * cos;
                    500.0 + fall * (-60.0 - along).max(0.0)
                });
                let half_chord = (60.0_f64 * 60.0 - offset * offset).sqrt();
                let start = (
                    centre.0 + offset * cos - 200.0 * sin,
                    centre.1 - offset * sin - 200.0 * cos,
                );
                let line = bent_line(start, &[heading], 200.5 - half_chord);
                let mut net = one_reach("1#0", WaterClass::Stream, 3.0, line);
                net.lakes = vec![lake_of("osm/way/9", circle(centre, 60.0, 60))];
                net.reaches[0].downstream = Some(NodeRef::Lake("osm/way/9".to_owned()));
                let (surfaces, ground, _) = lay(&net, &base);
                let (metres, square) = over_the_lake(&surfaces, &ground, "1#0", "osm/way/9");
                if metres > 0.5 || square > 7.0 {
                    on_the_lake.push(format!(
                        "{fall} {heading} {offset}: {metres:.1} m, {square:.1} m2"
                    ));
                }
            }
        }
    }
    assert_eq!(on_the_lake, Vec::<String>::new());
}

#[test]
fn a_stream_that_leaves_its_lake_down_a_slope_keeps_its_water() {
    // flat to 80 m from the middle of the lake, then 30 % down
    let centre = (300.0, 200.0);
    let base = grid(4.0, 600.0, |x, y| {
        let out = (x - centre.0).hypot(y - centre.1);
        500.0 - 0.3 * (out - 80.0).max(0.0)
    });
    let start = (centre.0, centre.1 + 59.5);
    let mut net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line(start, &[0.0], 200.0),
    );
    net.lakes = vec![lake_of("osm/way/9", circle(centre, 60.0, 60))];
    let (surfaces, ground, _) = lay(&net, &base);
    let dry = (0..190)
        .filter(|&along| {
            let p = (start.0, start.1 + f64::from(along));
            !surfaces.sheets.iter().any(|sheet| {
                sheet
                    .surface_at(p)
                    .is_some_and(|water| water > ground.sample_game(p.0, p.1))
            })
        })
        .count();
    assert!(dry <= 5, "{dry} m of the stream are dry");
}
