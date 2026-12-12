// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The room a railway keeps beside a road (ruling R39).

use naves_core::railclear::{Neighbour, RAIL_ROAD_CLEARANCE_M, push_from_roads, shortfalls};

fn road_at(x: f64, half_width: f64) -> Neighbour {
    Neighbour {
        line: vec![(x, -200.0), (x, 600.0)],
        half_width,
    }
}

fn rail(x: f64) -> Vec<(f64, f64)> {
    vec![(x, 0.0), (x, 400.0)]
}

#[test]
fn a_rail_closer_to_a_road_than_the_clearance_is_a_shortfall_with_its_metres() {
    // the road's edge is at x = 3.5 and the track at 8: 4.5 m, 1.5 m short of 6
    let short = shortfalls(&rail(8.0), &[road_at(0.0, 3.5)], RAIL_ROAD_CLEARANCE_M);
    assert_ne!(short.len(), 0);
    assert!(
        short.iter().all(|s| (s.shortfall_m - 1.5).abs() < 1e-6),
        "{short:?}"
    );
    assert_eq!(
        shortfalls(&rail(10.0), &[road_at(0.0, 3.5)], RAIL_ROAD_CLEARANCE_M).len(),
        0
    );
}

#[test]
fn a_road_that_crosses_the_rail_is_no_neighbour_at_the_crossing() {
    let across = Neighbour {
        line: vec![(-100.0, 200.0), (100.0, 200.0)],
        half_width: 3.5,
    };
    let short = shortfalls(&rail(0.0), &[across], RAIL_ROAD_CLEARANCE_M);
    assert!(
        short.iter().all(|s| (s.at.1 - 200.0).abs() > 40.0),
        "{short:?}"
    );
}

#[test]
fn the_push_moves_the_line_away_from_the_road_to_the_clearance_and_holds_its_ends() {
    let road = road_at(0.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (8.0, f64::from(k) * 4.0)).collect();
    // the ends are held where the line is 4.5 m from the road: they stay short, the middle gets its room
    let (pushed, moved) =
        push_from_roads(&line, std::slice::from_ref(&road), RAIL_ROAD_CLEARANCE_M).unwrap();
    assert!(moved > 1.0 && moved < 2.0, "{moved}");
    let middle = pushed.iter().find(|p| (p.1 - 200.0).abs() < 2.0).unwrap();
    assert!(middle.0 - 3.5 >= RAIL_ROAD_CLEARANCE_M - 0.05, "{middle:?}");
    assert!((pushed[0].0 - 8.0).abs() < 1e-9 && (pushed[pushed.len() - 1].0 - 8.0).abs() < 1e-9);
    // a line with room is left alone
    assert!(push_from_roads(&rail(12.0), &[road], RAIL_ROAD_CLEARANCE_M).is_none());
}

#[test]
fn a_platform_needs_room_beside_roads_and_other_tracks() {
    use naves_core::railclear::platform_shortfall;
    let road = road_at(0.0, 3.5);
    // a platform centre 5 m from the road's edge has the 2.385 m it needs
    assert!(platform_shortfall((8.5, 100.0), std::slice::from_ref(&road), &[]).is_none());
    // 1 m from the edge: 1.385 m short
    let short = platform_shortfall((4.5, 100.0), &[road], &[]).unwrap();
    assert!((short - 1.385).abs() < 1e-9, "{short}");
    // another track 4 m from the centre (its bed reaches 2.25 m): the platform's half width and clear space need 4.635 m
    let other = [(4.0, -50.0), (4.0, 250.0)];
    let short = platform_shortfall((0.0, 100.0), &[], &[other.as_slice()]).unwrap();
    assert!((short - 0.635).abs() < 1e-9, "{short}");
}

#[test]
fn the_pushed_line_bends_no_tighter_than_a_railway_curve() {
    // a road that curves towards the line: the move must leave a line the track can follow (radius of 115 m and more: 2 degrees in
    // a 4 m step)
    let road = Neighbour {
        line: (0..=100)
            .map(|k| {
                let x = f64::from(k) * 8.0;
                (x, -4.0 + 7.0 * (-((x - 400.0) / 60.0).powi(2)).exp())
            })
            .collect(),
        half_width: 3.5,
    };
    let line: Vec<(f64, f64)> = (0..=200).map(|k| (f64::from(k) * 4.0, 6.0)).collect();
    let (pushed, moved) = push_from_roads(&line, &[road], RAIL_ROAD_CLEARANCE_M).unwrap();
    assert!(moved > 3.0, "{moved}");
    let heading = |a: (f64, f64), b: (f64, f64)| (b.1 - a.1).atan2(b.0 - a.0);
    let worst = pushed
        .windows(3)
        .map(|w| {
            (heading(w[1], w[2]) - heading(w[0], w[1]))
                .abs()
                .to_degrees()
        })
        .fold(0.0, f64::max);
    assert!(worst < 2.0, "{worst} degrees in a step");
}

#[test]
fn a_line_is_moved_by_at_most_the_cap_and_the_rest_stays_short() {
    use naves_core::railclear::MAX_PUSH_M;
    // the road's edge is 1 m from the line: 5 m short, the move gives 4 m
    let road = road_at(0.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (4.5, f64::from(k) * 4.0)).collect();
    let (pushed, moved) =
        push_from_roads(&line, std::slice::from_ref(&road), RAIL_ROAD_CLEARANCE_M).unwrap();
    assert!(moved <= MAX_PUSH_M + 0.05, "{moved}");
    let left = shortfalls(&pushed, &[road], RAIL_ROAD_CLEARANCE_M);
    assert!(
        left.iter()
            .any(|s| s.shortfall_m > 0.9 && s.shortfall_m < 1.2),
        "{left:?}"
    );
}
