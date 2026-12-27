// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rivers and streams make room beside the roads and tracks as they are built (`naves_core::water::aside`).

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

mod waterfix;

use naves_core::corridor::{Pt, WaterClass};
use naves_core::features::WaterStep;
use naves_core::heightmap::Heightmap;
use naves_core::railclear::distance_to;
use naves_core::roadnet::lines_cross_at;
use naves_core::water::aside::{ASIDE_MAX_M, Built, BuiltKind, caps_as_before, step_aside};
use naves_core::water::levels::{water_levels, water_levels_under};
use naves_core::water::network::{FlowNetwork, Reach};
use waterfix::{grid, lake_of, one_reach};

const CELL_M: f64 = 4.0;
/// Half the width of the roads of the tests.
const HALF_M: f64 = 3.0;

fn level() -> Heightmap {
    grid(CELL_M, 400.0, |_, _| 100.0)
}

/// Water along y = 200 from x = 20 to x = 380.
fn water(class: WaterClass, bed_m: f64) -> FlowNetwork {
    one_reach("w", class, bed_m, vec![(20.0, 200.0), (380.0, 200.0)])
}

fn built(kind: BuiltKind, line: &[Pt]) -> Built {
    Built {
        line: line.to_vec(),
        half_m: HALF_M,
        kind,
    }
}

/// A line along y = 200 + `off` between x = 120 and x = 280.
fn beside(kind: BuiltKind, off: f64) -> Built {
    built(kind, &[(120.0, 200.0 + off), (280.0, 200.0 + off)])
}

/// The place of the water at `x`.
fn y_at(net: &FlowNetwork, x: f64) -> f64 {
    let line = &net.reaches[0].points;
    let pair = line
        .windows(2)
        .find(|pair| pair[0].0 <= x && pair[1].0 >= x)
        .unwrap();
    let share = (x - pair[0].0) / (pair[1].0 - pair[0].0);
    pair[0].1 + (pair[1].1 - pair[0].1) * share
}

#[test]
fn water_beside_a_road_moves_away_from_it_until_a_bed_has_room() {
    let base = level();
    for (class, bed, off) in [
        (WaterClass::Stream, 3.0, 5.0),
        (WaterClass::River, 8.0, 7.0),
    ] {
        let net = water(class, bed);
        let (moved, report) = step_aside(&net, &net, &[beside(BuiltKind::Ground, off)], &base);
        assert_eq!(report.reaches, 1, "{class:?}");
        assert!(report.short_m[0] > 100.0, "{class:?}: {report:?}");
        assert!(report.short_m[1] < 20.0, "{class:?}: {report:?}");
        assert!(report.furthest_m <= ASIDE_MAX_M, "{class:?}: {report:?}");
        // away from the road, and the ends stay where they were
        assert!(y_at(&moved, 200.0) < 198.0, "{class:?}");
        let line = &moved.reaches[0].points;
        assert_eq!(line.first(), net.reaches[0].points.first());
        assert_eq!(line.last(), net.reaches[0].points.last());
        // no line turns more sharply than the search allows
        assert!(
            line.windows(2)
                .all(|p| (p[1].1 - p[0].1).abs() <= 0.55 * (p[1].0 - p[0].0) + 1e-9),
            "{class:?}"
        );
    }
}

#[test]
fn water_with_room_and_a_creek_stay() {
    let base = level();
    let far = beside(BuiltKind::Ground, 30.0);
    let near = beside(BuiltKind::Ground, 5.0);
    for (net, road) in [
        (water(WaterClass::Stream, 3.0), &far),
        (water(WaterClass::River, 8.0), &far),
        (water(WaterClass::Creek, 1.0), &near),
    ] {
        let (moved, report) = step_aside(&net, &net, std::slice::from_ref(road), &base);
        assert_eq!(moved, net);
        assert_eq!(report.reaches, 0);
    }
}

#[test]
fn a_river_takes_the_room_of_an_abandoned_railway_and_a_stream_does_not() {
    let base = level();
    let old = [beside(BuiltKind::Trackbed, 5.0)];
    let river = water(WaterClass::River, 8.0);
    assert_eq!(step_aside(&river, &river, &old, &base).0, river);
    let stream = water(WaterClass::Stream, 3.0);
    let (moved, _) = step_aside(&stream, &stream, &old, &base);
    assert!(y_at(&moved, 200.0) < 199.0);
}

#[test]
fn water_does_not_go_through_a_road_to_the_other_side_of_it() {
    let base = level();
    // a road on the water's line over the middle: the ground is free on both sides, past it only
    let net = water(WaterClass::Stream, 3.0);
    let roads = [
        beside(BuiltKind::Ground, 3.0),
        beside(BuiltKind::Ground, -9.0),
    ];
    let (moved, _) = step_aside(&net, &net, &roads, &base);
    for road in &roads {
        assert_eq!(
            lines_cross_at(&road.line, &moved.reaches[0].points),
            [] as [Pt; 0]
        );
    }
}

#[test]
fn water_stays_under_a_bridge_and_crosses_a_road_as_often_as_it_did() {
    let base = level();
    let net = water(WaterClass::River, 8.0);
    let bridge = built(BuiltKind::Bridge, &[(200.0, 150.0), (200.0, 250.0)]);
    let road = beside(BuiltKind::Ground, 7.0);
    let (moved, _) = step_aside(&net, &net, &[bridge.clone(), road], &base);
    assert!((y_at(&moved, 200.0) - 200.0).abs() < 1e-6);
    assert!(y_at(&moved, 150.0) < 199.0);
    assert_eq!(
        lines_cross_at(&bridge.line, &moved.reaches[0].points).len(),
        1
    );
}

#[test]
fn water_goes_no_further_from_the_line_it_had_before_the_corridor_step() {
    let base = level();
    let from = water(WaterClass::River, 8.0);
    // the corridor step has moved it 8 m to the south already
    let settled = one_reach(
        "w",
        WaterClass::River,
        8.0,
        vec![(20.0, 192.0), (380.0, 192.0)],
    );
    let road = built(BuiltKind::Ground, &[(120.0, 197.0), (280.0, 197.0)]);
    let (moved, _) = step_aside(&settled, &from, &[road], &base);
    let line = &from.reaches[0].points;
    let furthest = moved.reaches[0]
        .points
        .iter()
        .map(|&p| distance_to(p, line).unwrap_or(f64::MAX))
        .fold(0.0, f64::max);
    assert!(furthest <= ASIDE_MAX_M + 1e-6, "{furthest}");
}

#[test]
fn water_that_moved_to_higher_ground_is_cut_into_it() {
    // the ground rises to the south by one in five, away from the road
    let base = grid(CELL_M, 400.0, |_, y| 100.0 + (200.0 - y).max(0.0) * 0.2);
    let net = water(WaterClass::River, 8.0);
    let (moved, report) = step_aside(&net, &net, &[beside(BuiltKind::Ground, 7.0)], &base);
    assert_eq!(report.reaches, 1);
    let caps = caps_as_before(&net, &moved, &base);
    let (before, _) = water_levels(&net, &base);
    let (after, _) = water_levels_under(&moved, &base, &caps);
    let highest = |levels: &naves_core::water::levels::Levels| {
        levels.reach_bank_top["w"]
            .iter()
            .map(|&(_, z)| z)
            .fold(f64::MIN, f64::max)
    };
    assert!(highest(&after) <= highest(&before) + 1e-6);
    // water that did not move has no cap
    assert!(caps_as_before(&net, &net, &base).is_empty());
}

#[test]
fn a_river_drawn_as_an_area_stays_and_is_told() {
    let base = level();
    let mut net = water(WaterClass::River, 8.0);
    net.reaches[0].in_area = true;
    let road = beside(BuiltKind::Ground, 7.0);
    let (moved, report) = step_aside(&net, &net, &[road], &base);
    assert_eq!(moved, net);
    assert_eq!(report.reaches, 0);
    assert_eq!(report.stayed.len(), 1, "{report:?}");
    let stayed = &report.stayed[0];
    assert_eq!(stayed.reach, "w");
    assert!((150.0..180.0).contains(&stayed.metres), "{stayed:?}");
    assert!((stayed.at.0 - 200.0).abs() < 3.0, "{stayed:?}");
    // one with room is not told
    let far = [beside(BuiltKind::Ground, 30.0)];
    assert_eq!(step_aside(&net, &net, &far, &base).1.stayed, []);
}

#[test]
fn water_stays_at_a_weir_and_at_a_fall() {
    let base = level();
    let road = [beside(BuiltKind::Ground, 5.0)];
    for step in [WaterStep::Weir, WaterStep::Waterfall] {
        let mut net = water(WaterClass::Stream, 3.0);
        net.reaches[0].steps = vec![(0.5, step, None)];
        let (moved, _) = step_aside(&net, &net, &road, &base);
        for x in [193.0, 200.0, 207.0] {
            assert!((y_at(&moved, x) - 200.0).abs() < 1e-6, "{step:?} at {x}");
        }
        assert!(y_at(&moved, 150.0) < 199.0, "{step:?}");
    }
}

#[test]
fn water_crosses_other_water_and_drawn_roads_as_often_as_it_did() {
    let base = level();
    let net = water(WaterClass::Stream, 3.0);
    let road = beside(BuiltKind::Ground, 5.0);
    // the drawn line of a road crosses the water once and comes near it again from below right beside that
    let drawn = [
        (212.0, 260.0),
        (212.0, 190.0),
        (204.0, 190.0),
        (200.0, 199.0),
        (196.0, 190.0),
        (196.0, 150.0),
    ];
    let mut other = net.clone();
    other.reaches.push(Reach {
        id: "other".to_owned(),
        points: drawn.to_vec(),
        nodes: [3, 4],
        class: WaterClass::Creek,
        ..net.reaches[0].clone()
    });
    for (net, lines) in [
        (net, vec![road.clone(), built(BuiltKind::Drawn, &drawn)]),
        (other, vec![road]),
    ] {
        let (moved, report) = step_aside(&net, &net, &lines, &base);
        assert_eq!(report.reaches, 1);
        assert!(y_at(&moved, 130.0) < 199.0);
        assert_eq!(
            lines_cross_at(&drawn, &moved.reaches[0].points).len(),
            1,
            "with {} waterways",
            net.reaches.len()
        );
    }
}

#[test]
fn water_does_not_move_into_a_lake() {
    let base = level();
    let road = [beside(BuiltKind::Ground, 5.0)];
    let mut net = water(WaterClass::Stream, 3.0);
    let (free, _) = step_aside(&net, &net, &road, &base);
    assert!(y_at(&free, 200.0) < 198.0);
    let shore = vec![
        (160.0, 198.5),
        (240.0, 198.5),
        (240.0, 150.0),
        (160.0, 150.0),
    ];
    net.lakes = vec![
        lake_of("far", vec![(10.0, 10.0), (30.0, 10.0), (30.0, 30.0)]),
        lake_of("near", shore),
    ];
    let (moved, _) = step_aside(&net, &net, &road, &base);
    for x in [165.0, 180.0, 200.0, 220.0, 235.0] {
        assert!(y_at(&moved, x) >= 198.5, "{:.1} at {x}", y_at(&moved, x));
    }
    assert!(y_at(&moved, 135.0) < 198.0);
}

#[test]
fn water_in_a_culvert_stays() {
    let base = level();
    let mut net = water(WaterClass::Stream, 3.0);
    net.reaches[0].culverts = vec![(0.9, 1.0)];
    let (moved, _) = step_aside(&net, &net, &[beside(BuiltKind::Ground, 5.0)], &base);
    assert_eq!(moved, net);
}

#[test]
fn the_ends_of_water_that_goes_on_stay() {
    let base = level();
    // the road runs past both ends
    let road = [built(BuiltKind::Ground, &[(0.0, 205.0), (400.0, 205.0)])];
    for held in [0, 1] {
        let mut net = water(WaterClass::Stream, 3.0);
        // an end cut at the edge of the map
        net.reaches[0].nodes[held] = -1;
        let (moved, _) = step_aside(&net, &net, &road, &base);
        let ends = |net: &FlowNetwork| {
            let line = &net.reaches[0].points;
            [line[0], line[line.len() - 1]]
        };
        assert_eq!(ends(&moved)[held], ends(&net)[held]);
        // the other one is free
        assert!(ends(&moved)[1 - held].1 < 199.0, "{held}");
    }
}

#[test]
fn water_does_not_close_in_on_other_water() {
    let base = level();
    let road = [beside(BuiltKind::Ground, 7.0)];
    let net = water(WaterClass::River, 8.0);
    let (alone, _) = step_aside(&net, &net, &road, &base);
    let mut two = net.clone();
    two.reaches.push(Reach {
        id: "other".to_owned(),
        points: vec![(120.0, 192.0), (280.0, 192.0)],
        nodes: [3, 4],
        class: WaterClass::Creek,
        ..net.reaches[0].clone()
    });
    let (beside_it, _) = step_aside(&two, &two, &road, &base);
    let apart = |net: &FlowNetwork| y_at(net, 200.0) - 192.0;
    assert!(
        apart(&beside_it) >= apart(&alone) + 1.0,
        "{:.1} m from it and {:.1} m without it",
        apart(&beside_it),
        apart(&alone)
    );
}

#[test]
fn lines_that_are_no_lines_do_no_harm() {
    let base = level();
    let net = water(WaterClass::Stream, 3.0);
    for line in [
        vec![],
        vec![(100.0, 200.0)],
        vec![(f64::NAN, 200.0), (120.0, f64::INFINITY)],
        vec![(100.0, 200.0), (100.0, 200.0)],
    ] {
        let _ = step_aside(&net, &net, &[built(BuiltKind::Ground, &line)], &base);
    }
}
