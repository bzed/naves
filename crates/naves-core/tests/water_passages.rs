// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water comes down at a crossing until a pipe has room under the road or the track (`naves_core::water::passages`).

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test fails loudly"
)]

mod waterfix;

use std::collections::BTreeMap;

use naves_core::corridor::{Channel, Pt, TieEnd, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::water::crossings::{CrossingKind, Part, Passage, WaterCrossing};
use naves_core::water::levels::{Levels, water_levels, water_levels_under};
use naves_core::water::network::{FlowNetwork, NodeRef, Reach};
use naves_core::water::passages::{
    CROSSING_LOWER_MAX_M, CROSSING_RISE_DEG, Cause, PIPE_ROOM_M, closed, pipe_caps, road_floor,
};
use naves_core::water::stands::{Caps, Stand};
use waterfix::{grid, lake_of, lakes_net, one_reach, rectangle};

const CELL_M: f64 = 4.0;
/// The depth of a stream's bed under its bank top.
const DEEP_M: f64 = 0.75;

/// A stream along y = 200 from x = 20 to x = 380.
fn stream() -> FlowNetwork {
    one_reach(
        "w",
        WaterClass::Stream,
        1.0,
        vec![(20.0, 200.0), (380.0, 200.0)],
    )
}

/// A road or a track of 6 m straight north at `x` over the reach `reach`, which it meets `along_m` along it.
fn passage(reach: &str, x: f64, along_m: f64, rail: bool) -> Passage {
    Passage {
        crossing: WaterCrossing {
            line: "r".to_string(),
            rail,
            reach: reach.to_string(),
            at: (x, 200.0),
            along_m,
            angle_deg: 90.0,
            kind: CrossingKind::Culvert,
        },
        parts: vec![Part {
            reach: reach.to_string(),
            from_m: along_m - 5.0,
            to_m: along_m + 5.0,
        }],
        line: vec![((x, 100.0), (x, 300.0))],
        half_m: 3.0,
    }
}

/// The places of a road straight north at `x`, at the height `z`.
fn stands(x: f64, z: f64) -> Vec<Stand> {
    (100..=300)
        .map(|y| Stand {
            at: (x, f64::from(y)),
            height_m: z,
            half_m: 3.0,
            heading: Some((0.0, 1.0)),
        })
        .collect()
}

/// The first levels of `net` on `base` and the ones with room for a pipe at `passages`.
fn solved(
    net: &FlowNetwork,
    base: &Heightmap,
    passages: &[Passage],
    stands: &[Stand],
) -> (Levels, Levels) {
    let (first, _) = water_levels(net, base);
    let caps = Caps {
        reaches: pipe_caps(net, &first, passages, stands),
        ..Caps::default()
    };
    let (under, _) = water_levels_under(net, base, &caps);
    (first, under)
}

fn bed(levels: &Levels, along: f64) -> f64 {
    levels.bank_top("w", along).unwrap() - DEEP_M
}

/// The steepest the bed of `w` rises upstream between `from` and `to` metres along it, in degrees.
fn steepest(levels: &Levels, from: f64, to: f64) -> f64 {
    levels.reach_bank_top["w"]
        .windows(2)
        .filter(|pair| pair[0].0 >= from && pair[1].0 <= to)
        .map(|pair| ((pair[0].1 - pair[1].1) / (pair[1].0 - pair[0].0)).atan())
        .fold(0.0, f64::max)
        .to_degrees()
}

#[test]
fn the_bed_comes_down_under_a_flat_road_until_a_pipe_fits() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let (first, under) = solved(
        &stream(),
        &base,
        &[passage("w", 200.0, 180.0, false)],
        &stands(200.0, 100.0),
    );
    for along in [175.0, 180.0, 185.0] {
        let room = 100.0 - bed(&under, along);
        assert!((room - PIPE_ROOM_M).abs() < 1e-6, "{along}: {room}");
    }
    assert!((bed(&under, 160.0) - bed(&first, 160.0)).abs() < 1e-9);
    // behind the road the water goes on as low and never rises
    assert!((bed(&under, 300.0) - bed(&under, 185.0)).abs() < 1e-9);
}

#[test]
fn the_bed_slopes_down_to_a_road_in_a_cut_and_does_not_fall_into_it() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let (first, under) = solved(
        &stream(),
        &base,
        &[passage("w", 200.0, 180.0, false)],
        &stands(200.0, 97.5),
    );
    assert!((97.5 - bed(&under, 180.0) - PIPE_ROOM_M).abs() < 1e-6);
    let steep = steepest(&under, 0.0, 176.0);
    assert!(
        steep > 10.0 && steep <= CROSSING_RISE_DEG + 1e-6,
        "{steep:.1} degrees"
    );
    assert!((bed(&under, 150.0) - bed(&first, 150.0)).abs() < 1e-9);
}

#[test]
fn the_slope_goes_on_into_the_water_that_arrives() {
    // two reaches in a row, the road 4 m behind the place they meet
    let mut net = one_reach(
        "up",
        WaterClass::Stream,
        1.0,
        vec![(20.0, 200.0), (196.0, 200.0)],
    );
    net.reaches[0].nodes = [1, 2];
    net.reaches[0].downstream = Some(NodeRef::Reach("w".to_string(), 0.0));
    net.reaches.push(Reach {
        id: "w".to_string(),
        points: vec![(196.0, 200.0), (380.0, 200.0)],
        nodes: [2, 3],
        downstream: None,
        ..net.reaches[0].clone()
    });
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let mut over = passage("w", 202.0, 6.0, false);
    over.parts[0].from_m = 1.0;
    let (first, under) = solved(&net, &base, &[over], &stands(202.0, 97.5));
    let at = |levels: &Levels, along: f64| levels.bank_top("up", along).unwrap();
    assert!(
        at(&under, 176.0) - bed(&under, 1.0) - DEEP_M < 1.0,
        "a fall at the node"
    );
    assert!((at(&under, 150.0) - at(&first, 150.0)).abs() < 1e-9);
}

/// Two streams that meet at (196, 200) and go on as `w`: `high` from the west over level ground, and `low` from the north
/// through a hollow 10 m deep, which takes `w` down with it.
fn arms_of_unequal_height() -> (FlowNetwork, Heightmap) {
    let mut net = stream();
    let reach = |id: &str, points: Vec<Pt>, nodes: [i64; 2], into: Option<&str>| Reach {
        id: id.to_string(),
        points,
        nodes,
        downstream: into.map(|into| NodeRef::Reach(into.to_string(), 0.0)),
        ..net.reaches[0].clone()
    };
    net.reaches = vec![
        reach(
            "high",
            vec![(20.0, 200.0), (196.0, 200.0)],
            [1, 2],
            Some("w"),
        ),
        reach(
            "low",
            vec![(196.0, 380.0), (196.0, 200.0)],
            [3, 2],
            Some("w"),
        ),
        reach("w", vec![(196.0, 200.0), (380.0, 200.0)], [2, 4], None),
    ];
    let base = grid(CELL_M, 400.0, |_, y| {
        if (260.0..300.0).contains(&y) {
            90.0
        } else {
            100.0
        }
    });
    (net, base)
}

#[test]
fn an_arm_of_a_confluence_stays_where_the_crossing_behind_it_has_room() {
    let (net, base) = arms_of_unequal_height();
    let mut over = passage("w", 202.0, 6.0, false);
    over.parts[0].from_m = 1.0;
    let (first, under) = solved(&net, &base, &[over], &stands(202.0, 97.5));
    let end = |levels: &Levels, id: &str| levels.bank_top(id, 176.0).unwrap();
    assert!(end(&first, "high") - bed(&first, 0.0) > 9.0);
    assert!(bed(&first, 6.0) + PIPE_ROOM_M < 97.5, "room as it is");
    assert!(under == first, "an arm came down for nothing");
}

#[test]
fn each_arm_of_a_confluence_comes_down_by_no_more_than_the_limit_under_its_own_level() {
    let (net, base) = arms_of_unequal_height();
    let (first, _) = water_levels(&net, &base);
    let mut over = passage("w", 202.0, 6.0, false);
    over.parts[0].from_m = 1.0;
    let road = bed(&first, 6.0) + PIPE_ROOM_M - 2.0;
    let (first, under) = solved(&net, &base, &[over], &stands(202.0, road));
    assert!(bed(&under, 6.0) < bed(&first, 6.0) - 1.9);
    for knot in 0..first.reach_bank_top["high"].len() {
        let (along, before) = first.reach_bank_top["high"][knot];
        let down = before - under.reach_bank_top["high"][knot].1;
        assert!(
            down <= CROSSING_LOWER_MAX_M + 1e-6,
            "{along} m along the higher arm: {down:.2} m"
        );
    }
}

#[test]
fn on_a_hillside_steeper_than_the_slope_the_cut_ends() {
    // ground that falls 24 degrees along the water
    let base = grid(CELL_M, 400.0, |x, _| 400.0 - x * 0.445);
    let net = stream();
    let (first, _) = water_levels(&net, &base);
    let road = first.bank_top("w", 180.0).unwrap() - 1.0;
    let (first, under) = solved(
        &net,
        &base,
        &[passage("w", 200.0, 180.0, false)],
        &stands(200.0, road),
    );
    assert!(bed(&under, 180.0) < bed(&first, 180.0) - 1.0);
    assert!((bed(&under, 80.0) - bed(&first, 80.0)).abs() < 1e-9);
    // the ground of the grid falls in steps, so it is read over a stretch
    let rise = (bed(&under, 130.0) - bed(&under, 170.0)) / 40.0;
    assert!(rise.atan().to_degrees() < 30.0, "{rise:.2}");
}

#[test]
fn a_road_that_falls_with_the_water_is_read_place_by_place() {
    // a road that runs 4 degrees off the water over 40 m of it, 2 m over the bed at every place, on ground that falls 1 in 5
    let base = grid(CELL_M, 400.0, |x, _| 400.0 - x * 0.2);
    let net = stream();
    let (first, _) = water_levels(&net, &base);
    let line: Vec<(Pt, Pt)> = vec![((150.0, 197.0), (250.0, 203.0))];
    let road: Vec<Stand> = (150..=250)
        .map(|x| Stand {
            at: (f64::from(x), 197.0 + f64::from(x - 150) * 0.06),
            height_m: bed(&first, f64::from(x) - 20.0) + 2.0,
            half_m: 3.0,
            heading: Some((1.0, 0.0)),
        })
        .collect();
    let mut over = passage("w", 200.0, 180.0, false);
    over.line = line;
    over.parts[0].from_m = 160.0;
    over.parts[0].to_m = 200.0;
    let (_, under) = solved(&net, &base, std::slice::from_ref(&over), &road);
    for along in [160.0, 180.0, 200.0] {
        let down = bed(&first, along) - bed(&under, along);
        assert!(down < 0.5, "{along}: {down:.2} m lower for nothing");
    }
    assert_eq!(closed(&net, &first, &[over], &road), []);
}

#[test]
fn the_last_digit_of_the_line_of_the_water_moves_its_levels_by_no_more() {
    // the road climbs along its line, and the water crosses it exactly between two of its places
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let places: Vec<Stand> = (100..300)
        .map(|y| {
            let y = f64::from(y) + 0.5;
            Stand {
                at: (200.0, y),
                height_m: 99.0 + (y - 200.0) * 0.1,
                half_m: 3.0,
                heading: Some((0.0, 1.0)),
            }
        })
        .collect();
    let caps = |off: f64| {
        let mut net = stream();
        for p in &mut net.reaches[0].points {
            p.1 += off;
        }
        let mut over = passage("w", 200.0, 180.0, false);
        over.crossing.at.1 += off;
        // wider than what its places cover: the height beside them is that of the nearest
        over.half_m = 5.0;
        let (first, _) = water_levels(&net, &base);
        pipe_caps(&net, &first, &[over], &places)["w"].clone()
    };
    let exact = caps(0.0);
    for off in [-1e-9, 1e-9] {
        for (knot, (a, b)) in exact.iter().zip(caps(off)).enumerate() {
            // a knot nothing caps is infinite
            let apart = (a.min(1e6) - b.min(1e6)).abs();
            assert!(apart < 1e-6, "{off} at {knot}: {a}, {b}");
        }
    }
}

#[test]
fn the_bed_stays_low_as_far_as_a_road_covers_the_water() {
    // beside the crossing the ground over the water is road for 12 m more on either side, lower the further it goes
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let mut road = stands(200.0, 100.0);
    for (aside, z) in [(6.0, 99.5), (12.0, 99.0)] {
        road.extend(stands(200.0 - aside, z));
        road.extend(stands(200.0 + aside, z));
    }
    let over = [passage("w", 200.0, 180.0, false)];
    let (first, under) = solved(&stream(), &base, &over, &road);
    for along in [166.0, 170.0, 190.0, 194.0] {
        let room = 99.0 - bed(&under, along);
        assert!(room > PIPE_ROOM_M - 1e-6, "{along}: {room}");
    }
    assert!((bed(&under, 120.0) - bed(&first, 120.0)).abs() < 1e-9);
    assert_eq!(closed(&stream(), &under, &over, &road), []);
    // and where it is not low enough there, that is told
    let told = closed(&stream(), &first, &over, &road);
    assert!((told[0].missing_m - (PIPE_ROOM_M - 99.0 + bed(&first, 190.0))).abs() < 1e-6);
}

#[test]
fn the_water_gives_way_no_further_than_its_limit_and_the_rest_is_told() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let net = stream();
    for (rail, cause) in [(false, Cause::Road), (true, Cause::Railway)] {
        let over = [passage("w", 200.0, 180.0, rail)];
        let road = stands(200.0, 96.0);
        let (first, under) = solved(&net, &base, &over, &road);
        let down = bed(&first, 180.0) - bed(&under, 180.0);
        assert!((down - CROSSING_LOWER_MAX_M).abs() < 1e-6, "{down}");
        let told = closed(&net, &under, &over, &road);
        assert_eq!(told.len(), 1);
        let missing = PIPE_ROOM_M - (96.0 - bed(&under, 180.0));
        assert!((told[0].missing_m - missing).abs() < 1e-6, "{told:?}");
        assert_eq!(told[0].cause, cause);
        assert_eq!(told[0].crossing, over[0].crossing);
    }
    let over = [passage("w", 200.0, 180.0, false)];
    let open = stands(200.0, 99.0);
    let (_, under) = solved(&net, &base, &over, &open);
    assert_eq!(closed(&net, &under, &over, &open), []);
}

#[test]
fn a_road_high_over_the_water_and_a_bridge_ask_for_nothing() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let net = stream();
    let (first, _) = water_levels(&net, &base);
    let over = [passage("w", 200.0, 180.0, false)];
    for road in [stands(200.0, 103.0), stands(260.0, 90.0), Vec::new()] {
        assert!(pipe_caps(&net, &first, &over, &road).is_empty());
    }
    assert!(pipe_caps(&net, &first, &[], &stands(200.0, 90.0)).is_empty());
    assert_eq!(closed(&net, &first, &over, &[]), []);
}

/// A stream from the west that ends in `into`, 30 m behind the road at x = 200, with a river from north to south there or a lake.
fn tributary(into: NodeRef) -> FlowNetwork {
    let mut net = one_reach(
        "w",
        WaterClass::Stream,
        1.0,
        vec![(20.0, 200.0), (230.0, 200.0)],
    );
    net.reaches[0].nodes = [1, 5];
    if matches!(into, NodeRef::Lake(_)) {
        net.lakes
            .push(lake_of("lake", rectangle((270.0, 200.0), 80.0, 80.0, 0.0)));
    } else {
        for (id, nodes, ends, next) in [
            ("river/0", [4, 5], (20.0, 200.0), Some("river/1")),
            ("river/1", [5, 6], (200.0, 380.0), None),
        ] {
            net.reaches.push(Reach {
                id: id.to_string(),
                class: WaterClass::River,
                points: vec![(230.0, ends.0), (230.0, ends.1)],
                channel: Channel::of(WaterClass::River, Some(6.0)),
                nodes,
                downstream: next.map(|id| NodeRef::Reach(id.to_string(), 0.0)),
                ..net.reaches[0].clone()
            });
        }
    }
    net.reaches[0].downstream = Some(into);
    net
}

#[test]
fn a_side_stream_does_not_pull_its_river_or_its_lake_down() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let over = [passage("w", 200.0, 180.0, false)];
    let road = stands(200.0, 99.0);
    for (into, cause) in [
        (
            NodeRef::Reach("river/1".to_string(), 0.0),
            Cause::River("river/1".to_string()),
        ),
        (
            NodeRef::Lake("lake".to_string()),
            Cause::Lake("lake".to_string()),
        ),
    ] {
        let net = tributary(into);
        let (first, under) = solved(&net, &base, &over, &road);
        assert_eq!(first.lake_level, under.lake_level);
        let river = |levels: &Levels| levels.reach_bank_top.get("river/1").cloned();
        assert_eq!(river(&first), river(&under), "{cause:?}");
        let told = closed(&net, &under, &over, &road);
        assert_eq!(told.len(), 1, "{cause:?}");
        assert_eq!(told[0].cause, cause);
    }
}

#[test]
fn a_road_is_asked_to_rise_to_where_the_lowest_bed_leaves_room() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let road = |net: &FlowNetwork| {
        let (first, _) = water_levels(net, &base);
        let over = passage("w", 200.0, 180.0, false);
        (
            first.bank_top("w", 180.0).unwrap(),
            road_floor(net, &first, &over.crossing).unwrap(),
        )
    };
    // alone the bed may come down by 4 m
    let (top, floor) = road(&stream());
    let wanted = top - CROSSING_LOWER_MAX_M - DEEP_M + PIPE_ROOM_M;
    assert!((floor - wanted).abs() < 1e-9, "{floor}");
    // a lake behind the road holds the bed where it is
    let net = tributary(NodeRef::Lake("lake".to_string()));
    let (top, floor) = road(&net);
    assert!(
        floor > top && floor < top - DEEP_M + PIPE_ROOM_M + 0.5,
        "{floor} over {top}"
    );
}

#[test]
fn a_tie_of_that_floor_lets_the_road_stand_as_high_as_it_likes() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let net = stream();
    let (first, _) = water_levels(&net, &base);
    let over = passage("w", 200.0, 180.0, false);
    let line = |id: &str, points: Vec<Pt>| (id.to_string(), points);
    let lines = [
        line("r", vec![(200.0, 100.0), (200.0, 150.0)]),
        line("r/after1", vec![(200.0, 150.0), (200.0, 300.0)]),
        line("far", vec![(250.0, 100.0), (250.0, 300.0)]),
    ];
    let crossings = [over.crossing.clone()];
    let ties = naves_core::water::passages::road_ties(&net, &first, &crossings, &lines);
    assert_eq!(ties.len(), 1);
    assert_eq!(ties[0].a, "r/after1");
    assert_eq!(
        ties[0].b,
        TieEnd::Fixed(road_floor(&net, &first, &over.crossing).unwrap())
    );
    assert!(ties[0].water && ties[0].below_m.abs() < 1e-9 && ties[0].above_m > 10.0);
    // a railway keeps its height
    let track = [passage("w", 200.0, 180.0, true).crossing];
    assert_eq!(
        naves_core::water::passages::road_ties(&net, &first, &track, &lines),
        []
    );
}

#[test]
fn a_map_without_crossings_has_no_caps() {
    let net = lakes_net(Vec::new());
    assert_eq!(
        pipe_caps(&net, &Levels::default(), &[], &[]),
        BTreeMap::new()
    );
}
