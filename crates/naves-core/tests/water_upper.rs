// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The upper course of a river and the water under its bridges (`naves_core::water::upper`).

#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test fails loudly"
)]

mod waterfix;

use std::collections::BTreeSet;

use naves_core::corridor::{Pt, WaterClass};
use naves_core::water::beds::Water;
use naves_core::water::bridges::WaterUnderDeck;
use naves_core::water::crossings::{CrossingKind, ReachSpan, Spans, WaterCrossing};
use naves_core::water::levels::{Levels, water_levels, water_levels_under};
use naves_core::water::network::{FlowNetwork, NodeRef, Reach};
use naves_core::water::openings::Closed;
use naves_core::water::passages::{CROSSING_LOWER_MAX_M, PIPE_ROOM_M, ROOM_TOL_M};
use naves_core::water::stands::Caps;
use naves_core::water::upper::{
    DeckOver, bridged, closed_passages, deck_caps, give_way, upper_courses,
};
use naves_core::water::{BANK_FREEBOARD_M, WATER_CLEARANCE_ROW_M};
use waterfix::{grid, one_reach};

/// A reach of `class` along `points` that flows into the reach `into`.
fn reach(id: &str, class: WaterClass, points: Vec<Pt>, into: Option<&str>) -> Reach {
    Reach {
        downstream: into.map(|into| NodeRef::Reach(into.to_string(), 0.0)),
        ..one_reach(id, class, 1.0, points).reaches[0].clone()
    }
}

/// A river from (300, 200) eastwards. Two streams meet at (200, 200) and go on into it; a third joins where it begins.
fn valley() -> FlowNetwork {
    use WaterClass::{Creek, River, Stream};
    let mut net = one_reach("river", River, 6.0, vec![(300.0, 200.0), (390.0, 200.0)]);
    net.reaches.extend([
        reach(
            "main",
            Stream,
            vec![(200.0, 200.0), (300.0, 200.0)],
            Some("river"),
        ),
        reach(
            "long",
            Creek,
            vec![(20.0, 200.0), (200.0, 200.0)],
            Some("main"),
        ),
        reach(
            "short",
            Stream,
            vec![(200.0, 300.0), (200.0, 200.0)],
            Some("main"),
        ),
        reach(
            "side",
            Stream,
            vec![(300.0, 380.0), (300.0, 200.0)],
            Some("river"),
        ),
    ]);
    net
}

#[test]
fn the_longest_arm_is_the_upper_course_of_a_river_up_to_its_source() {
    // `side` is longer than `main` alone, but not than the water that comes down `main`
    let upper = upper_courses(&valley());
    let expected: BTreeSet<String> = ["main", "long"].map(str::to_string).into();
    assert_eq!(upper, expected);
}

#[test]
fn a_reach_that_feeds_both_arms_of_a_fork_counts_for_each_of_them() {
    use WaterClass::{River, Stream};
    // `feed` ends where `bend` and `straight` begin; both end where the river begins, and `bend` takes the longer way
    let arm = |id: &str, points: Vec<Pt>| Reach {
        nodes: [2, 3],
        ..reach(id, Stream, points, Some("river"))
    };
    let long = arm("bend", vec![(200.0, 200.0), (205.0, 211.0), (210.0, 200.0)]);
    let short = arm("straight", vec![(200.0, 200.0), (210.0, 200.0)]);
    for arms in [[long.clone(), short.clone()], [short, long]] {
        for into in ["bend", "straight"] {
            let mut net = one_reach("river", River, 6.0, vec![(210.0, 200.0), (390.0, 200.0)]);
            net.reaches[0].nodes = [3, 4];
            net.reaches.push(Reach {
                nodes: [1, 2],
                ..reach(
                    "feed",
                    Stream,
                    vec![(100.0, 200.0), (200.0, 200.0)],
                    Some(into),
                )
            });
            net.reaches.extend(arms.clone());
            let expected: BTreeSet<String> = ["bend", "feed"].map(str::to_string).into();
            assert_eq!(
                upper_courses(&net),
                expected,
                "{into}, {} first",
                arms[0].id
            );
        }
    }
}

#[test]
fn a_river_that_goes_on_in_another_reach_begins_only_once_and_a_stream_has_no_upper_course() {
    let mut net = valley();
    net.reaches[0].downstream = Some(NodeRef::Reach("below".to_string(), 0.0));
    net.reaches.push(reach(
        "below",
        WaterClass::River,
        vec![(390.0, 200.0), (399.0, 200.0)],
        None,
    ));
    net.reaches.push(reach(
        "joins",
        WaterClass::Stream,
        vec![(390.0, 10.0), (390.0, 200.0)],
        Some("below"),
    ));
    assert!(!upper_courses(&net).contains("joins"));
    assert_eq!(upper_courses(&net).len(), 2);
    for reach in &mut net.reaches {
        reach.class = WaterClass::Stream;
    }
    assert_eq!(upper_courses(&net), BTreeSet::new());
}

fn surface(levels: &Levels, id: &str, along: f64) -> f64 {
    levels.bank_top(id, along).unwrap() - BANK_FREEBOARD_M
}

#[test]
fn the_water_comes_down_under_a_low_deck_over_the_upper_course() {
    let net = valley();
    let base = grid(4.0, 400.0, |x, _| 120.0 - x * 0.05);
    let (first, _) = water_levels(&net, &base);
    let before = surface(&first, "main", 50.0);
    let solved = |at: Pt, underside_m: f64| {
        let deck = DeckOver {
            at,
            underside_m,
            road_m: underside_m + 2.0,
        };
        let caps = Caps {
            reaches: deck_caps(&net, &first, &[deck]),
            ..Caps::default()
        };
        water_levels_under(&net, &base, &caps).0
    };
    // a deck at the level of the water
    let under = solved((250.0, 200.0), before);
    let room = before - surface(&under, "main", 50.0);
    assert!(
        (room - WATER_CLEARANCE_ROW_M).abs() < 0.3 && room >= WATER_CLEARANCE_ROW_M - 1e-6,
        "{room:.2}"
    );
    // the bed slopes down to it and is as it was further up
    assert!((surface(&under, "long", 60.0) - surface(&first, "long", 60.0)).abs() < 1e-9);
    // no further than its limit
    let deep = solved((250.0, 200.0), before - 9.0);
    let down = before - surface(&deep, "main", 50.0);
    assert!(down <= CROSSING_LOWER_MAX_M + 1e-6, "{down:.2}");
    // and a side stream keeps its level, and so does water under a high deck
    for (at, underside) in [((300.0, 300.0), 0.0), ((250.0, 200.0), before + 5.0)] {
        assert_eq!(solved(at, underside), first, "{at:?}");
    }
}

#[test]
fn the_water_under_a_thin_deck_leaves_room_for_a_pipe_under_the_road_beside_it() {
    let net = valley();
    let base = grid(4.0, 400.0, |x, _| 120.0 - x * 0.05);
    let (first, _) = water_levels(&net, &base);
    let underside_m = surface(&first, "main", 50.0);
    let bed_under = |thickness: f64| {
        let deck = DeckOver {
            at: (250.0, 200.0),
            underside_m,
            road_m: underside_m + thickness,
        };
        let caps = Caps {
            reaches: deck_caps(&net, &first, &[deck]),
            ..Caps::default()
        };
        let levels = water_levels_under(&net, &base, &caps).0;
        levels.bank_top("main", 50.0).unwrap() - net.reaches[1].channel.depth_m
    };
    let (thin, thick) = (bed_under(0.2), bed_under(2.0));
    // the grid solve may lay the road a little lower than the one the water is fitted to
    let room = underside_m + 0.2 - thin;
    assert!(room >= PIPE_ROOM_M + ROOM_TOL_M - 1e-6, "{room:.2}");
    assert!(thick > thin + 0.1, "{thick:.2} {thin:.2}");
}

#[test]
fn a_road_rises_only_for_what_the_water_under_its_bridge_cannot_give() {
    let net = valley();
    // the river begins 1 m under the water of its upper course at the bridge, and holds it there
    let base = grid(4.0, 400.0, |x, _| 120.0 - x * 0.02);
    let (levels, _) = water_levels(&net, &base);
    let deck = |at: Pt, surface: f64| WaterUnderDeck {
        stretch: "b".to_string(),
        at,
        surface,
        thickness: 1.0,
        rail: false,
    };
    let (main, side) = (
        surface(&levels, "main", 50.0),
        surface(&levels, "side", 90.0),
    );
    let mut decks = [deck((250.0, 200.0), main), deck((300.0, 290.0), side)];
    give_way(&Water::of(&net, &levels), &mut decks);
    let river = surface(&levels, "river", 0.0);
    assert!(main - river > 0.5, "{main} {river}");
    assert!(
        (decks[0].surface - river.min(main)).abs() < 1e-6,
        "{decks:?} {river}"
    );
    assert!((decks[1].surface - side).abs() < 1e-9, "{decks:?}");
}

#[test]
fn the_upper_course_is_kept_open_beside_its_bridges_up_to_the_next_culvert() {
    let net = valley();
    let crossing = |reach: &str, along_m: f64, kind: CrossingKind| WaterCrossing {
        line: "b".to_string(),
        rail: false,
        reach: reach.to_string(),
        at: (0.0, 0.0),
        along_m,
        angle_deg: 90.0,
        kind,
    };
    let bridge = CrossingKind::Bridge { added: false };
    let crossings = [
        crossing("main", 90.0, bridge),
        crossing("main", 50.0, bridge),
        crossing("main", 75.0, bridge),
        crossing("main", 35.0, CrossingKind::Culvert),
        crossing("side", 90.0, bridge),
        crossing("river", 20.0, bridge),
    ];
    let spans: Spans = [("main".to_string(), vec![ReachSpan::left_out(30.0, 40.0)])].into();
    let parts: Vec<_> = bridged(&net, &crossings, &spans)
        .into_iter()
        .map(|part| (part.reach, part.from_m, part.to_m))
        .collect();
    assert_eq!(parts, [("main".to_string(), 40.0, 100.0)]);
}

#[test]
fn the_row_under_a_bridge_begins_in_the_closed_place_beside_it() {
    let net = valley();
    let bridge = |reach: &str, along_m: f64| WaterCrossing {
        line: format!("road over {reach}"),
        rail: false,
        reach: reach.to_string(),
        at: (200.0 + along_m, 200.0),
        along_m,
        angle_deg: 90.0,
        kind: CrossingKind::Bridge { added: false },
    };
    let closed = |reach: &str, from_m: f64, to_m: f64| Closed {
        reach: reach.to_string(),
        from_m,
        to_m,
        at: (200.0 + f64::midpoint(from_m, to_m), 200.0),
    };
    let crossings = [
        bridge("main", 20.0),
        bridge("main", 50.0),
        bridge("river", 10.0),
    ];
    // closed behind the second bridge, around the first, in a river, and where no bridge is
    let found = closed_passages(
        &net,
        &crossings,
        &[
            closed("main", 53.0, 69.0),
            closed("main", 12.0, 24.0),
            closed("river", 5.0, 15.0),
            closed("side", 5.0, 15.0),
        ],
    );
    let of: Vec<(&str, f64, Pt)> = found
        .iter()
        .map(|p| (p.crossing.line.as_str(), p.crossing.along_m, p.crossing.at))
        .collect();
    assert_eq!(
        of,
        [
            ("road over main", 53.0, (253.0, 200.0)),
            ("road over main", 20.0, (220.0, 200.0)),
        ]
    );
    let parts: Vec<(f64, f64)> = found
        .iter()
        .map(|p| (p.parts[0].from_m, p.parts[0].to_m))
        .collect();
    assert_eq!(parts, [(53.0, 69.0), (12.0, 24.0)]);
}
