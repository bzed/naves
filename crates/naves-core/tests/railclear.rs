// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The room a railway keeps beside a road (ruling R39).

use naves_core::railclear::{
    LEAD_M, Neighbour, RAIL_ROAD_CLEARANCE_M, Surroundings, push_from_roads, shortfalls,
};

/// The surroundings of the rail lines `rails` with the roads `roads`.
fn around(roads: Vec<Neighbour>, rails: &[Vec<(f64, f64)>]) -> Surroundings {
    Surroundings::new(roads, rails, RAIL_ROAD_CLEARANCE_M)
}

fn accept(_: &[(f64, f64)]) -> bool {
    true
}

fn road_at(x: f64, half_width: f64) -> Neighbour {
    Neighbour {
        line: vec![(x, -200.0), (x, 600.0)],
        half_width,
        ends: [true, true],
    }
}

fn rail(x: f64) -> Vec<(f64, f64)> {
    vec![(x, 0.0), (x, 400.0)]
}

#[test]
fn a_rail_closer_to_a_road_than_the_clearance_is_a_shortfall_with_its_metres() {
    // the road's edge is at x = 3.5 and the track at 8: 4.5 m, 1.5 m short of 6
    let near = around(vec![road_at(0.0, 3.5)], &[rail(8.0)]);
    let short = shortfalls(&rail(8.0), &near, RAIL_ROAD_CLEARANCE_M);
    assert_ne!(short.len(), 0);
    assert!(
        short.iter().all(|s| (s.shortfall_m - 1.5).abs() < 1e-6),
        "{short:?}"
    );
    assert_eq!(
        shortfalls(
            &rail(10.0),
            &around(vec![road_at(0.0, 3.5)], &[rail(10.0)]),
            RAIL_ROAD_CLEARANCE_M
        )
        .len(),
        0
    );
}

#[test]
fn a_road_that_crosses_the_rail_is_no_neighbour_at_the_crossing() {
    let across = Neighbour {
        line: vec![(-100.0, 200.0), (100.0, 200.0)],
        half_width: 3.5,
        ends: [true, true],
    };
    let short = shortfalls(
        &rail(0.0),
        &around(vec![across], &[rail(0.0)]),
        RAIL_ROAD_CLEARANCE_M,
    );
    assert!(short.is_empty(), "{short:?}");
}

#[test]
fn the_push_moves_the_line_away_from_the_road_to_the_clearance_and_holds_its_ends() {
    let road = road_at(0.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (8.0, f64::from(k) * 4.0)).collect();
    // the ends are held where the line is 4.5 m from the road: they stay short, the middle gets its room
    let near = around(vec![road.clone()], std::slice::from_ref(&line));
    let (pushed, moved) = push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &accept).unwrap();
    assert!(moved > 1.0 && moved < 2.0, "{moved}");
    let middle = pushed.iter().find(|p| (p.1 - 200.0).abs() < 2.0).unwrap();
    assert!(middle.0 - 3.5 >= RAIL_ROAD_CLEARANCE_M - 0.05, "{middle:?}");
    assert!((pushed[0].0 - 8.0).abs() < 1e-9 && (pushed[pushed.len() - 1].0 - 8.0).abs() < 1e-9);
    // a line with room is left alone
    let roomy = around(vec![road], &[rail(12.0)]);
    assert!(push_from_roads(&rail(12.0), &roomy, RAIL_ROAD_CLEARANCE_M, &accept).is_none());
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
    // another track 4 m from the centre (its bed reaches 2.5 m): the platform's half width and clear space need 4.885 m
    let other = [(4.0, -50.0), (4.0, 250.0)];
    let short = platform_shortfall((0.0, 100.0), &[], &[other.as_slice()]).unwrap();
    assert!((short - 0.885).abs() < 1e-9, "{short}");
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
        ends: [true, true],
    };
    let line: Vec<(f64, f64)> = (0..=200).map(|k| (f64::from(k) * 4.0, 6.0)).collect();
    let near = around(vec![road], std::slice::from_ref(&line));
    let (pushed, moved) = push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &accept).unwrap();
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
    let near = around(vec![road], std::slice::from_ref(&line));
    let (pushed, moved) = push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &accept).unwrap();
    assert!(moved <= MAX_PUSH_M + 0.05, "{moved}");
    let left = shortfalls(&pushed, &near, RAIL_ROAD_CLEARANCE_M);
    assert!(
        left.iter()
            .any(|s| s.shortfall_m > 0.9 && s.shortfall_m < 1.2),
        "{left:?}"
    );
}

#[test]
fn the_heading_at_both_ends_of_a_pushed_line_stays_the_lines_own() {
    // a road along the whole line: the push must not turn the first and the last segment (the joins to a bridge or a switch)
    let road = road_at(0.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (6.0, f64::from(k) * 4.0)).collect();
    let near = around(vec![road], std::slice::from_ref(&line));
    let (pushed, _) = push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &accept).unwrap();
    let heading = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).atan2(b.1 - a.1).to_degrees();
    let (first, last) = (pushed.first().unwrap(), pushed.last().unwrap());
    let start = heading(*first, pushed[1]);
    let end = heading(pushed[pushed.len() - 2], *last);
    assert!(start.abs() < 1.0, "start {start} degrees");
    assert!(end.abs() < 1.0, "end {end} degrees");
    // and nothing within the lead of an end is moved
    for p in pushed
        .iter()
        .filter(|p| p.1 < LEAD_M - 1.0 || p.1 > 400.0 - LEAD_M + 1.0)
    {
        assert!((p.0 - 6.0).abs() < 1e-6, "{p:?}");
    }
}

#[test]
fn a_road_that_crosses_the_next_stretch_is_no_neighbour_of_the_approaches() {
    // the road crosses a bridge stretch (the line after this one) 6 m past its end: where this line runs along it, beside the
    // crossing, it is the crossing's zone and no neighbour
    let line: Vec<(f64, f64)> = (0..=25).map(|k| (f64::from(k) * 4.0, 0.0)).collect();
    let bridge: Vec<(f64, f64)> = (0..=25)
        .map(|k| (100.0 + f64::from(k) * 4.0, 0.0))
        .collect();
    let road = Neighbour {
        line: vec![(106.0, -300.0), (106.0, 300.0)],
        half_width: 3.5,
        ends: [true, true],
    };
    // the road runs 6 m beyond this line's end, across the bridge: its edge is 2.5 m from the line's end
    let near = around(vec![road], &[line.clone(), bridge]);
    let short = shortfalls(&line, &near, RAIL_ROAD_CLEARANCE_M);
    assert!(short.is_empty(), "{short:?}");
}

#[test]
fn an_oblique_road_is_pushed_against_only_beside_the_line_not_where_it_crosses() {
    // a road that crosses at 20 degrees runs close to the line over a long stretch: the zone is where its edge is within the
    // clearance, far longer than 40 m of a perpendicular crossing's, and the line is not pushed there
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (f64::from(k) * 4.0, 0.0)).collect();
    let slope = 20.0_f64.to_radians();
    let road = Neighbour {
        line: vec![
            (200.0 - 400.0 * slope.cos(), -400.0 * slope.sin()),
            (200.0 + 400.0 * slope.cos(), 400.0 * slope.sin()),
        ],
        half_width: 3.5,
        ends: [true, true],
    };
    let near = around(vec![road], std::slice::from_ref(&line));
    assert_eq!(shortfalls(&line, &near, RAIL_ROAD_CLEARANCE_M).len(), 0);
    assert!(push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &accept).is_none());
}

#[test]
fn a_push_that_is_not_acceptable_is_dropped_and_the_line_stays() {
    let road = road_at(0.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (8.0, f64::from(k) * 4.0)).collect();
    let near = around(vec![road], std::slice::from_ref(&line));
    assert!(push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &|_| false).is_none());
}

/// A heightmap of `size` vertices 2 m apart, the height `f(x)` along the x axis.
fn ground(size: u32, f: impl Fn(f64) -> f64) -> std::sync::Arc<naves_core::heightmap::Heightmap> {
    let mut h = Vec::new();
    for _row in 0..size {
        for col in 0..size {
            #[expect(clippy::cast_possible_truncation, reason = "a test height")]
            h.push(f(f64::from(col) * 2.0) as f32);
        }
    }
    std::sync::Arc::new(naves_core::heightmap::Heightmap {
        size,
        cell_m: 2.0,
        h,
    })
}

#[test]
fn a_rail_below_a_road_on_a_slope_needs_the_room_of_the_slope_between_them() {
    use naves_core::rail::{RAIL_BED_SINGLE_M, RAIL_CUT_SLOPE};
    // the road's edge is at x = 103.5, the track 6 m from it (the level-ground clearance), the ground 4 m lower at the track
    let road = road_at(100.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (109.5, f64::from(k) * 4.0)).collect();
    let step = |x: f64| if x < 106.0 { 100.0 } else { 96.0 };
    let level =
        around(vec![road.clone()], std::slice::from_ref(&line)).with_ground(ground(200, |_| 100.0));
    assert_eq!(shortfalls(&line, &level, RAIL_ROAD_CLEARANCE_M).len(), 0);
    let hill = around(vec![road], std::slice::from_ref(&line)).with_ground(ground(200, step));
    let short = shortfalls(&line, &hill, RAIL_ROAD_CLEARANCE_M);
    assert_ne!(short.len(), 0);
    // the bed's half width, the slope of 4 m of fall in a cut, and the ditch at its foot
    let need = RAIL_BED_SINGLE_M / 2.0 + 4.0 / RAIL_CUT_SLOPE + 1.5;
    assert!(
        short
            .iter()
            .all(|s| (s.shortfall_m - (need - 6.0)).abs() < 0.3),
        "{short:?}"
    );
    // and the push gives the room (the middle of the line, away from the held ends)
    let (pushed, _) = push_from_roads(&line, &hill, RAIL_ROAD_CLEARANCE_M, &accept).unwrap();
    let middle = pushed.iter().find(|p| (p.1 - 200.0).abs() < 2.0).unwrap();
    assert!(middle.0 - 103.5 >= 6.0 + 2.0, "{middle:?}");
}

// --- ruling R51: the room is measured once, on the line as it was, and a push must reduce what is short ---------------------------

#[test]
fn a_road_far_up_a_hillside_is_no_neighbour() {
    // the road's edge is 26.5 m from the track and 20 m higher: the slope between them would need 34 m, but a road whose edge is
    // beyond the reach of 15 m is held to the level-ground clearance only, which it has
    let road = road_at(100.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (130.0, f64::from(k) * 4.0)).collect();
    let hill = around(vec![road], std::slice::from_ref(&line))
        .with_ground(ground(200, |x| 120.0 - (x - 100.0).max(0.0) * 0.7));
    let short = shortfalls(&line, &hill, RAIL_ROAD_CLEARANCE_M);
    assert!(short.is_empty(), "{short:?}");
}

#[test]
fn the_push_on_a_hillside_moves_the_line_by_what_the_line_lacked_and_no_further() {
    // the ground falls away from the road's edge at 1:2; at the track (6 m from it) it is 3 m lower, so the room needed is the
    // bed's half, 4.5 m of cut slope and the ditch: 8.5 m, 2.5 m more than there is. Measured on the line as it was, the move is
    // 2.5 m; measured again on the moved line the fall grows with every metre and the move chases it to the cap
    let road = road_at(100.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (109.5, f64::from(k) * 4.0)).collect();
    let hill = around(vec![road], std::slice::from_ref(&line))
        .with_ground(ground(200, |x| 100.0 - (x - 103.5).max(0.0) * 0.5));
    let (pushed, _) = push_from_roads(&line, &hill, RAIL_ROAD_CLEARANCE_M, &accept).unwrap();
    let middle = pushed.iter().find(|p| (p.1 - 200.0).abs() < 2.0).unwrap();
    let need =
        naves_core::rail::RAIL_BED_SINGLE_M / 2.0 + 3.0 / naves_core::rail::RAIL_CUT_SLOPE + 1.5;
    assert!(
        middle.0 - 103.5 >= need - 0.1 && middle.0 - 103.5 <= need + 0.5,
        "{middle:?}: {} m from the road's edge, {need} m needed",
        middle.0 - 103.5
    );
}

#[test]
fn a_push_that_only_moves_the_shortfall_to_another_road_is_dropped() {
    // the track runs between two roads and is short of both: a move away from one is as much closer to the other, the summed
    // shortfall does not go down, and the line stays
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (8.0, f64::from(k) * 4.0)).collect();
    let near = around(
        vec![road_at(0.0, 3.5), road_at(16.5, 3.5)],
        std::slice::from_ref(&line),
    );
    assert_ne!(shortfalls(&line, &near, RAIL_ROAD_CLEARANCE_M).len(), 0);
    assert!(push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &accept).is_none());
}

#[test]
fn a_road_that_ends_at_the_line_is_a_crossing_at_its_foot() {
    // a road that comes up to the track and ends 2 m short of it (a yard's access, a level crossing whose road the data cut) is
    // the crossing's zone, not a neighbour
    let road = Neighbour {
        line: vec![(-200.0, 200.0), (-2.0, 200.0)],
        half_width: 3.5,
        ends: [true, true],
    };
    let short = shortfalls(
        &rail(0.0),
        &around(vec![road], &[rail(0.0)]),
        RAIL_ROAD_CLEARANCE_M,
    );
    assert!(short.is_empty(), "{short:?}");
}

#[test]
fn a_sample_the_lead_lets_move_less_than_it_needs_moves_as_far_as_it_may() {
    // a line of 160 m with the road along it 2 m too close: in its middle, 80 m from both ends, the lead allows 1.6 m. Every sample
    // needs more than it may move; each is pushed as far as it may (the smoothing of the bend takes some of it in the middle), the
    // line is not left where it was
    let road = road_at(0.0, 3.5);
    let line: Vec<(f64, f64)> = (0..=40).map(|k| (7.5, f64::from(k) * 4.0)).collect();
    let near = around(vec![road], std::slice::from_ref(&line));
    let (pushed, _) = push_from_roads(&line, &near, RAIL_ROAD_CLEARANCE_M, &accept).unwrap();
    let middle = pushed.iter().find(|p| (p.1 - 80.0).abs() < 1e-6).unwrap();
    let allowed = (80.0 - LEAD_M) / 25.0;
    assert!(
        middle.0 - 7.5 >= allowed / 2.0,
        "{middle:?}, {allowed} m allowed"
    );
}

#[test]
fn a_road_that_crosses_and_then_runs_along_the_track_is_short_beyond_the_crossing() {
    // R59: the road crosses the line almost square at y = 100 and then runs 100 m beside it, its edge 2 m from the track: the
    // crossing's zone ends (6 m + its half width) / the sine of the crossing angle (+ a sample) from the crossing, not 150 m on
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (0.0, f64::from(k) * 4.0)).collect();
    let road = Neighbour {
        line: vec![(-50.0, 95.0), (5.5, 100.0), (5.5, 200.0), (60.0, 210.0)],
        half_width: 3.5,
        ends: [true, true],
    };
    let near = around(vec![road], std::slice::from_ref(&line));
    let short = shortfalls(&line, &near, RAIL_ROAD_CLEARANCE_M);
    // beside the road from 20 m past the crossing to its end: short by 4 m
    for y in [120.0, 160.0, 196.0] {
        assert!(
            short
                .iter()
                .any(|s| (s.at.1 - y).abs() < 2.1 && (s.shortfall_m - 4.0).abs() < 0.1),
            "nothing short at y = {y}: {short:?}"
        );
    }
    // at the crossing itself nothing
    assert!(
        short.iter().all(|s| (s.at.1 - 100.0).abs() > 8.0),
        "{short:?}"
    );
}

// --- ruling R61: zones only where a road crosses, at a true road end, and as far as they reach ----------------------------------------

#[test]
fn a_road_that_wanders_across_the_track_close_beside_it_is_short_over_its_whole_length() {
    // the road stays within 2 m of the track's centre and crosses it twice at about 1 degree: it runs along the track, its
    // crossings are no crossings of a road over a railway and have no zone; every sample of the line is short
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (0.0, f64::from(k) * 4.0)).collect();
    let road = Neighbour {
        line: vec![(-1.5, -50.0), (1.5, 150.0), (-1.5, 350.0), (-1.5, 450.0)],
        half_width: 2.0,
        ends: [true, true],
    };
    let near = around(vec![road], std::slice::from_ref(&line));
    let short = shortfalls(&line, &near, RAIL_ROAD_CLEARANCE_M);
    assert_eq!(short.len(), line.len(), "{short:?}");
}

#[test]
fn a_road_stretch_that_ends_at_a_junction_beside_the_track_has_no_end_zone() {
    // the stretch comes square up to the track and stops 5 m from it, where other roads go on (a junction, not the road's end):
    // it is a road beside the track there, not a crossing at its foot
    let road = Neighbour {
        line: vec![(60.0, 200.0), (5.0, 200.0)],
        half_width: 3.5,
        ends: [true, false],
    };
    let short = shortfalls(
        &rail(0.0),
        &around(vec![road], &[rail(0.0)]),
        RAIL_ROAD_CLEARANCE_M,
    );
    assert!(
        short.iter().any(|s| (s.at.1 - 200.0).abs() < 2.1),
        "{short:?}"
    );
}

#[test]
fn the_angle_of_a_road_end_is_that_of_its_last_ten_metres() {
    // the road comes square up to the track and bends along it in its last 5 m: it ends across the track (the angle over its
    // last 10 m), not along it (the angle of its last segment), and the end is a crossing at its foot
    let road = Neighbour {
        line: vec![(60.0, 200.0), (6.0, 200.0), (5.0, 205.0)],
        half_width: 3.5,
        ends: [true, true],
    };
    let short = shortfalls(
        &rail(0.0),
        &around(vec![road], &[rail(0.0)]),
        RAIL_ROAD_CLEARANCE_M,
    );
    assert!(short.is_empty(), "{short:?}");
}

#[test]
fn a_crossing_zone_ends_at_its_reach() {
    // the road crosses square at y = 100 and runs on 2 m beside the track: the zone reaches (6 m + 3.5 m) / 1 and a sample, 13.5 m;
    // the sample at 16 m from the crossing is beyond it and short (the sample is added once, not again where the zone is asked)
    let line: Vec<(f64, f64)> = (0..=100).map(|k| (0.0, f64::from(k) * 4.0)).collect();
    let road = Neighbour {
        line: vec![(-50.0, 100.0), (5.5, 100.0), (5.5, 200.0), (60.0, 200.0)],
        half_width: 3.5,
        ends: [true, true],
    };
    let near = around(vec![road], std::slice::from_ref(&line));
    let short = shortfalls(&line, &near, RAIL_ROAD_CLEARANCE_M);
    assert!(
        short.iter().any(|s| (s.at.1 - 116.0).abs() < 1e-6),
        "{short:?}"
    );
    assert!(
        short.iter().all(|s| (s.at.1 - 100.0).abs() > 13.5),
        "{short:?}"
    );
}
