// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Waterways drawn across a spur move into lower ground (water plan Task 8b).

#![expect(clippy::expect_used, reason = "a test helper's expect fails the test")]

use naves_core::corridor::{Member, Pt, WaterClass};
use naves_core::features::{Feature, FeatureKind, Source, WaterStep};
use naves_core::heightmap::Heightmap;
use naves_core::roadnet::{NO_NODE, lines_cross_at};
use naves_core::water::levels::water_levels;
use naves_core::water::network::{FlowNetwork, Lake, Reach, flow_network};
use naves_core::water::spurs::{
    SPUR_MOVE_M, SPUR_WINDOW_MAX_M, SpurMoves, Way, move_off_spurs, stretches_of,
};

/// A map of 400 m with cells of 4 m, falling gently to the east, with `rise` on top.
fn ground(rise: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = 101_u16;
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
            #[expect(clippy::cast_possible_truncation, reason = "test heights")]
            h.push((100.0 - 0.01 * x + rise(x, y)) as f32);
        }
    }
    Heightmap {
        size: u32::from(size),
        cell_m: 4.0,
        h,
    }
}

/// A spur the line at y = 200 runs over, 15 m high at its middle, with flat ground 14 m to either side.
fn spur(x: f64, y: f64) -> f64 {
    15.0 * (1.0 - ((x - 200.0) / 40.0).hypot((y - 200.0) / 14.0)).max(0.0)
}

/// A ridge right across the map.
fn ridge(x: f64, _: f64) -> f64 {
    15.0 * (1.0 - (x - 200.0).abs() / 40.0).max(0.0)
}

fn stream(way: i64, points: &[(i64, Pt)]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Waterway {
            class: WaterClass::Stream,
            width_m: None,
            culvert: false,
            tunnel: false,
            intermittent: false,
        },
        points: points.iter().map(|p| p.1).collect(),
        nodes: points.iter().map(|p| p.0).collect(),
    }
}

fn straight() -> Vec<Feature> {
    vec![stream(1, &[(11, (20.0, 200.0)), (12, (380.0, 200.0))])]
}

/// Roads of 6 m on the lines `ways`.
fn roads(ways: &[&[Pt]]) -> Vec<Way> {
    ways.iter()
        .map(|line| Way {
            member: Member::road("road", line.to_vec(), [NO_NODE; 2], 6.0, 12.0),
            ford: false,
        })
        .collect()
}

fn run(
    features: &[Feature],
    base: &Heightmap,
    ways: &[&[Pt]],
) -> (FlowNetwork, FlowNetwork, SpurMoves) {
    let drawn = flow_network(features, &[], base).0;
    let ways = roads(ways);
    let (moved, report) = move_off_spurs(&drawn, &ways, base);
    let again = move_off_spurs(&drawn, &ways, base);
    assert_eq!(
        (&moved, &report),
        (&again.0, &again.1),
        "the same input, the same output"
    );
    (drawn, moved, report)
}

fn reach<'a>(net: &'a FlowNetwork, id: &str) -> &'a Reach {
    let found = net.reaches.iter().find(|r| r.id == id);
    found.expect("the reach")
}

/// How far the line `of` reaches to the side of y = 200.
fn aside(of: &Reach) -> (f64, f64) {
    of.points.iter().fold((0.0, 0.0), |(low, high), p| {
        (f64::min(low, p.1 - 200.0), f64::max(high, p.1 - 200.0))
    })
}

fn over(net: &FlowNetwork, id: &str, base: &Heightmap) -> Vec<(f64, f64)> {
    stretches_of(reach(net, id), &water_levels(net, base).0, base)
}

#[test]
fn a_stream_over_a_spur_goes_round_it() {
    let base = ground(spur);
    let (drawn, moved, report) = run(&straight(), &base, &[]);
    assert_ne!(over(&drawn, "1#0", &base), []);
    assert!(
        over(&moved, "1#0", &base).is_empty(),
        "{:?}",
        over(&moved, "1#0", &base)
    );
    assert_eq!(
        (report.reaches, report.moved, report.left_no_gain),
        (1, 1, 0),
        "{report:?}"
    );
    assert!(report.metres > 40.0, "{report:?}");
    let line = reach(&moved, "1#0");
    let (low, high) = aside(line);
    assert!(
        high.max(-low) > 6.0 && high.max(-low) <= SPUR_MOVE_M + 0.01,
        "{low} {high}"
    );
    assert_eq!(line.points.first(), Some(&(20.0, 200.0)));
    assert_eq!(line.points.last(), Some(&(380.0, 200.0)));
    // continuous, with no kink: no turn of more than 30 degrees from one step to the next
    for w in line.points.windows(3) {
        let a = (w[1].1 - w[0].1).atan2(w[1].0 - w[0].0);
        let b = (w[2].1 - w[1].1).atan2(w[2].0 - w[1].0);
        assert!((a - b).abs().to_degrees() <= 30.0, "{w:?}");
        assert!(
            (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) <= 8.0 || (w[1].1 - w[0].1).abs() < 0.01,
            "{w:?}"
        );
    }
}

#[test]
fn a_stream_over_a_ridge_stays_and_is_counted() {
    let base = ground(ridge);
    let (drawn, moved, report) = run(&straight(), &base, &[]);
    assert_eq!(drawn, moved);
    assert_eq!(
        (report.reaches, report.moved, report.left_no_gain),
        (0, 0, 1),
        "{report:?}"
    );
}

#[test]
fn an_end_of_a_reach_on_the_spur_stays() {
    let base = ground(spur);
    let features = vec![stream(1, &[(11, (195.0, 200.0)), (12, (380.0, 200.0))])];
    let (_, moved, _) = run(&features, &base, &[]);
    assert_eq!(reach(&moved, "1#0").points.first(), Some(&(195.0, 200.0)));
    assert_eq!(reach(&moved, "1#0").points.last(), Some(&(380.0, 200.0)));
}

#[test]
fn level_ground_moves_nothing() {
    let base = ground(|_, _| 0.0);
    let (drawn, moved, report) = run(&straight(), &base, &[]);
    assert_eq!(drawn, moved);
    assert_eq!(report, SpurMoves::default());
}

#[test]
fn a_confluence_in_the_run_out_stays() {
    let base = ground(spur);
    let features = vec![
        stream(1, &[(11, (20.0, 200.0)), (13, (235.0, 200.0))]),
        stream(2, &[(13, (235.0, 200.0)), (12, (380.0, 200.0))]),
        stream(3, &[(14, (235.0, 300.0)), (13, (235.0, 200.0))]),
    ];
    let (drawn, moved, report) = run(&features, &base, &[]);
    assert!(report.moved >= 1, "{report:?}");
    assert_eq!(reach(&moved, "1#0").points.last(), Some(&(235.0, 200.0)));
    assert_eq!(reach(&moved, "2#0").points.first(), Some(&(235.0, 200.0)));
    assert_eq!(moved.confluences, drawn.confluences);
    assert_eq!(reach(&moved, "3#0"), reach(&drawn, "3#0"));
}

#[test]
fn another_reach_in_the_way_sends_it_to_the_other_side() {
    let base = ground(spur);
    let north = stream(2, &[(21, (100.0, 210.0)), (22, (300.0, 210.0))]);
    let south = stream(3, &[(31, (100.0, 190.0)), (32, (300.0, 190.0))]);
    let mut features = straight();
    features.push(north);
    let (drawn, moved, report) = run(&features, &base, &[]);
    assert_eq!(report.moved, 1, "{report:?}");
    let (low, high) = aside(reach(&moved, "1#0"));
    assert!(low < -6.0 && high < 0.01, "{low} {high}");
    assert_eq!(reach(&moved, "2#0"), reach(&drawn, "2#0"));

    features.push(south);
    let (drawn, moved, report) = run(&features, &base, &[]);
    assert_eq!(reach(&moved, "1#0"), reach(&drawn, "1#0"), "{report:?}");
}

#[test]
fn a_lake_is_not_entered() {
    let base = ground(spur);
    let mut drawn = flow_network(&straight(), &[], &base).0;
    let box_of = |a: f64, b: f64| vec![(150.0, a), (250.0, a), (250.0, b), (150.0, b), (150.0, a)];
    drawn.lakes.push(Lake {
        id: "osm/way/9".to_owned(),
        outline: box_of(207.0, 240.0),
        level_from: Vec::new(),
        holes: Vec::new(),
        intermittent: false,
    });
    let (moved, report) = move_off_spurs(&drawn, &[], &base);
    assert_eq!(report.moved, 1, "{report:?}");
    assert!(
        aside(reach(&moved, "1#0")).1 <= 7.0,
        "{:?}",
        aside(reach(&moved, "1#0"))
    );
}

#[test]
fn a_road_keeps_its_one_crossing_and_gets_no_new_one() {
    let base = ground(spur);
    // a road across the stream on the spur, and one along it to one side: the path takes the other side
    let across: Vec<Pt> = vec![(200.0, 100.0), (200.0, 300.0)];
    for side in [194.0, 206.0] {
        let beside: Vec<Pt> = vec![(100.0, side), (199.0, side)];
        let (_, moved, report) = run(&straight(), &base, &[&across, &beside]);
        assert_eq!(report.moved, 1, "{side}: {report:?}");
        let line = &reach(&moved, "1#0").points;
        assert_eq!(lines_cross_at(line, &across).len(), 1);
        assert_eq!(lines_cross_at(line, &beside).len(), 0);
    }
}

#[test]
fn a_road_beside_the_path_keeps_its_room() {
    let base = ground(spur);
    let mut drawn = flow_network(&straight(), &[], &base).0;
    // a lake shuts the south, so only the north is left, and a road runs along it there
    drawn.lakes.push(Lake {
        id: "osm/way/9".to_owned(),
        outline: vec![
            (150.0, 160.0),
            (250.0, 160.0),
            (250.0, 193.0),
            (150.0, 193.0),
            (150.0, 160.0),
        ],
        level_from: Vec::new(),
        holes: Vec::new(),
        intermittent: false,
    });
    let beside: Vec<Pt> = vec![(100.0, 225.0), (300.0, 225.0)];
    let (moved, report) = move_off_spurs(&drawn, &roads(&[&beside]), &base);
    let near = reach(&moved, "1#0")
        .points
        .iter()
        .map(|p| (p.1 - 225.0).abs())
        .fold(f64::INFINITY, f64::min);
    // half the road, the margins, half the channel and the slope between them
    assert_eq!(report.moved, 1, "{report:?}");
    assert!(near >= 13.0, "{near} {report:?}");
}

#[test]
fn a_crossing_that_a_move_would_lose_keeps_the_line() {
    let base = ground(spur);
    let stub: Vec<Pt> = vec![(200.0, 199.5), (200.0, 200.5)];
    let (drawn, moved, report) = run(&straight(), &base, &[&stub]);
    assert_eq!(drawn, moved);
    assert_eq!(report.left_crossing, 1, "{report:?}");
}

#[test]
fn a_step_and_a_culvert_stay_where_they_are() {
    let base = ground(spur);
    let mut drawn = flow_network(&straight(), &[], &base).0;
    // a weir at x = 158 and a culvert from x = 236 to 250, both in the run-outs of the move
    drawn.reaches[0].steps = vec![(138.0 / 360.0, WaterStep::Weir, None)];
    drawn.reaches[0].culverts = vec![(216.0 / 360.0, 230.0 / 360.0)];
    let (moved, report) = move_off_spurs(&drawn, &[], &base);
    assert_eq!(report.moved, 1, "{report:?}");
    let line = reach(&moved, "1#0");
    let at = |share: f64| line.at(share).expect("a place");
    let weir = at(line.steps[0].0);
    let (from, to) = (at(line.culverts[0].0), at(line.culverts[0].1));
    assert!(
        (weir.0 - 158.0).abs() < 0.1 && (weir.1 - 200.0).abs() < 0.1,
        "{weir:?}"
    );
    assert!(
        (from.0 - 236.0).abs() < 0.1 && (to.0 - 250.0).abs() < 0.1,
        "{from:?} {to:?}"
    );
}

#[test]
fn a_move_that_stays_over_the_limit_needs_a_clear_gain() {
    // a spur too wide to get round within reach: nothing gets under the limit
    let base =
        ground(|x, y| 40.0 * (1.0 - ((x - 200.0) / 40.0).hypot((y - 200.0) / 200.0)).max(0.0));
    let (drawn, moved, report) = run(&straight(), &base, &[]);
    assert_eq!(drawn, moved, "{report:?}");
}

#[test]
fn the_best_line_is_taken_where_it_saves_cut_clearly() {
    // too high to get under the limit within reach, but far less to cut beside it
    let base =
        ground(|x, y| 60.0 * (1.0 - ((x - 200.0) / 40.0).hypot((y - 200.0) / 23.0)).max(0.0));
    let (drawn, moved, report) = run(&straight(), &base, &[]);
    assert_eq!(report.moved, 1, "{report:?}");
    let left = over(&moved, "1#0", &base);
    assert!(
        !left.is_empty() && left.len() <= over(&drawn, "1#0", &base).len(),
        "{left:?}"
    );
}

/// The turns of `line` by more than 60 degrees.
fn turns(line: &[Pt]) -> usize {
    line.windows(3)
        .filter(|w| match w {
            &[from, here, to] => {
                let a = (here.0 - from.0, here.1 - from.1);
                let b = (to.0 - here.0, to.1 - here.1);
                a.0 * b.0 + a.1 * b.1 < 0.5 * a.0.hypot(a.1) * b.0.hypot(b.1)
            }
            _ => false,
        })
        .count()
}

#[test]
fn a_bend_in_the_window_is_not_folded_into_a_hairpin() {
    // the line bends on the spur: offsets square to it run over each other on the inside of the bend
    for (cx, cy) in [(200.0, 200.0), (210.0, 190.0)] {
        let base = ground(|x, y| 15.0 * (1.0 - ((x - cx) / 30.0).hypot((y - cy) / 30.0)).max(0.0));
        let bend = vec![stream(
            1,
            &[
                (11, (20.0, 200.0)),
                (13, (200.0, 200.0)),
                (12, (330.0, 330.0)),
            ],
        )];
        let (drawn, moved, report) = run(&bend, &base, &[]);
        assert_eq!(report.moved, 1, "{report:?}");
        assert_eq!(turns(&reach(&drawn, "1#0").points), 0);
        let line = &reach(&moved, "1#0").points;
        assert_eq!(turns(line), 0, "({cx}, {cy}): {line:?}");
    }
}

#[test]
fn a_stream_over_a_spur_on_a_steep_hillside_goes_round_it() {
    // a hillside of 40 % across the line: the level of a line beside the drawn one is held by the banks below it, which
    // a programme over single places does not see
    let base = ground(|x, y| {
        0.4 * (y - 200.0).clamp(-40.0, 40.0) * ((x - 200.0) / 60.0).abs().min(1.0)
            + 18.0 * (1.0 - ((x - 200.0) / 30.0).hypot((y - 204.0) / 18.0)).max(0.0)
    });
    let (drawn, moved, report) = run(&straight(), &base, &[]);
    assert_ne!(over(&drawn, "1#0", &base).len(), 0);
    assert_eq!(report.moved, 1, "{report:?}");
    let left = over(&moved, "1#0", &base);
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_ford_keeps_its_crossing_where_it_is_drawn() {
    let base = ground(spur);
    // a road across the stream on the flank of the spur
    let across: Vec<Pt> = vec![(185.0, 100.0), (185.0, 300.0)];
    let drawn = flow_network(&straight(), &[], &base).0;
    let at = |ford: bool| {
        let ways = vec![Way {
            ford,
            ..roads(&[&across]).remove(0)
        }];
        let (moved, report) = move_off_spurs(&drawn, &ways, &base);
        let line = reach(&moved, "1#0").points.clone();
        let crossings = lines_cross_at(&line, &across);
        assert_eq!(crossings.len(), 1, "{ford}: {report:?}");
        crossings[0]
    };
    assert!((at(false).1 - 200.0).abs() > 1.0, "{:?}", at(false));
    assert!((at(true).1 - 200.0).abs() < 0.1, "{:?}", at(true));
}

#[test]
fn a_window_longer_than_the_limit_is_not_searched() {
    // a narrow ridge along the line for 1100 m: easy to get round, but the window is too long
    let size = 401_u16;
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
            let ridge =
                15.0 * (1.0 - ((x - 800.0) / 650.0).powi(8).hypot((y - 800.0) / 14.0)).max(0.0);
            #[expect(clippy::cast_possible_truncation, reason = "test heights")]
            h.push((100.0 - 0.01 * x + ridge) as f32);
        }
    }
    let base = Heightmap {
        size: u32::from(size),
        cell_m: 4.0,
        h,
    };
    let features = vec![stream(1, &[(11, (20.0, 800.0)), (12, (1580.0, 800.0))])];
    let (drawn, moved, report) = run(&features, &base, &[]);
    let long = over(&drawn, "1#0", &base);
    assert!(
        long.iter().any(|(a, b)| b - a + 192.0 > SPUR_WINDOW_MAX_M),
        "{long:?}"
    );
    assert_eq!(drawn, moved, "{report:?}");
    assert_eq!(report.left_no_gain, 1, "{report:?}");
}

/// How far the farthest place of `line`, read every half metre, lies from `drawn`.
fn farthest(line: &[Pt], drawn: &[Pt]) -> f64 {
    let off = |p: Pt| {
        drawn
            .windows(2)
            .filter_map(|pair| match pair {
                &[from, to] => Some((from, to)),
                _ => None,
            })
            .map(|(from, to)| {
                let d = (to.0 - from.0, to.1 - from.1);
                let along = (p.0 - from.0) * d.0 + (p.1 - from.1) * d.1;
                let t = (along / (d.0 * d.0 + d.1 * d.1).max(1e-12)).clamp(0.0, 1.0);
                (p.0 - from.0 - d.0 * t).hypot(p.1 - from.1 - d.1 * t)
            })
            .fold(f64::INFINITY, f64::min)
    };
    let mut most = 0.0_f64;
    for pair in line.windows(2) {
        let &[a, b] = pair else { continue };
        let steps = (b.0 - a.0).hypot(b.1 - a.1).mul_add(2.0, 1.0).floor();
        let mut k = 0.0;
        while k <= steps {
            let t = k / steps;
            most = most.max(off((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)));
            k += 1.0;
        }
    }
    most
}

#[test]
fn a_chord_across_a_bend_stays_within_reach_of_the_drawn_line() {
    // the line turns back on itself on the spur: points that fold are taken out, and the chord over them is long
    let base =
        ground(|x, y| 30.0 * (1.0 - ((x - 200.0) / 60.0).hypot((y - 200.0) / 60.0)).max(0.0));
    let bend = vec![stream(
        1,
        &[
            (11, (20.0, 200.0)),
            (13, (200.0, 200.0)),
            (12, (80.0, 80.0)),
        ],
    )];
    let (drawn, moved, report) = run(&bend, &base, &[]);
    let far = farthest(&reach(&moved, "1#0").points, &reach(&drawn, "1#0").points);
    assert!(far <= SPUR_MOVE_M + 0.3, "{far} {report:?}");
}

#[test]
fn a_reach_of_more_points_than_the_limit_is_left_as_drawn() {
    let base = ground(spur);
    let mut drawn = flow_network(&straight(), &[], &base).0;
    drawn.reaches[0].points = (0..=20_000)
        .map(|k| (20.0 + 360.0 * f64::from(k) / 20_000.0, 200.0))
        .collect();
    let (moved, report) = move_off_spurs(&drawn, &[], &base);
    assert_eq!(drawn, moved, "{report:?}");
}

#[test]
fn a_stream_does_not_cross_its_own_line_further_along() {
    // the stream goes east over the spur and comes back 12 m north of itself; a lake shuts the south
    let base = ground(spur);
    let back = vec![stream(
        1,
        &[
            (11, (20.0, 200.0)),
            (13, (370.0, 200.0)),
            (14, (370.0, 212.0)),
            (12, (20.0, 212.0)),
        ],
    )];
    let mut drawn = flow_network(&back, &[], &base).0;
    drawn.lakes.push(Lake {
        id: "osm/way/9".to_owned(),
        outline: vec![
            (150.0, 160.0),
            (250.0, 160.0),
            (250.0, 193.0),
            (150.0, 193.0),
            (150.0, 160.0),
        ],
        level_from: Vec::new(),
        holes: Vec::new(),
        intermittent: false,
    });
    let (moved, report) = move_off_spurs(&drawn, &[], &base);
    let line = &reach(&moved, "1#0").points;
    let first: Vec<Pt> = line.iter().copied().take_while(|p| p.0 < 369.0).collect();
    let second: Vec<Pt> = line.iter().copied().skip(first.len()).collect();
    assert_eq!(lines_cross_at(&first, &second), [], "{report:?} {line:?}");
}
