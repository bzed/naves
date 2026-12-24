// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Waterways drawn across a spur move into lower ground (water plan Task 8b).

#![expect(clippy::expect_used, reason = "a test helper's expect fails the test")]

use naves_core::corridor::{Pt, WaterClass};
use naves_core::features::{Feature, FeatureKind, Source, WaterStep};
use naves_core::heightmap::Heightmap;
use naves_core::roadnet::lines_cross_at;
use naves_core::water::levels::water_levels;
use naves_core::water::network::{FlowNetwork, Lake, Reach, flow_network};
use naves_core::water::spurs::{SPUR_MOVE_M, SpurMoves, move_off_spurs, stretches_of};

/// A map of 400 m with cells of 4 m, falling gently to the east, with `rise` on top.
fn ground(rise: impl Fn(f64, f64) -> f64) -> Heightmap {
    let size = 101_u16;
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            let (x, y) = (f64::from(col) * 4.0, f64::from(row) * 4.0);
            #[allow(clippy::cast_possible_truncation, reason = "test heights")]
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

fn run(
    features: &[Feature],
    base: &Heightmap,
    ways: &[&[Pt]],
) -> (FlowNetwork, FlowNetwork, SpurMoves) {
    let drawn = flow_network(features, &[], base).0;
    let (moved, report) = move_off_spurs(&drawn, ways, base);
    let again = move_off_spurs(&drawn, ways, base);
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
    let beside: Vec<Pt> = vec![(100.0, 215.0), (300.0, 215.0)];
    let (moved, report) = move_off_spurs(&drawn, &[&beside], &base);
    let near = reach(&moved, "1#0")
        .points
        .iter()
        .map(|p| (p.1 - 215.0).abs())
        .fold(f64::INFINITY, f64::min);
    // half the channel and the room of a way
    assert!(near >= 10.0 - 0.01, "{near} {report:?}");
}

#[test]
fn a_crossing_that_a_move_would_lose_keeps_the_line() {
    let base = ground(spur);
    let stub: Vec<Pt> = vec![(200.0, 197.0), (200.0, 203.0)];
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
