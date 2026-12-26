// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor model: what a road, a track and a channel need between them (spec 4).

use naves_core::corridor::{
    Channel, CorridorError, Extra, Member, RAIL_MARGIN_M, ROAD_MARGIN_M, Side, WaterClass, room,
};
use naves_core::railclear::RAIL_ROAD_CLEARANCE_M;
use naves_core::roadnet::NO_NODE;
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngSeed};

/// The ends of a line that shares no node with another member.
const NONE: [i64; 2] = [NO_NODE, NO_NODE];

/// A member's line; the lengths along it are what the tests ask for.
fn line() -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]
}

/// `got` is `want` to the rounding of the arithmetic.
fn assert_close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-9, "{got} is not {want}");
}

#[test]
fn a_track_needs_six_metres_to_the_edge_of_a_road() {
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    assert_close(room(&rail, 0.0, &road, 0.0, true, 0.0), 6.0 + 3.0);
    assert_close(
        room(&rail, 0.0, &road, 0.0, true, 0.0) - road.half_m,
        RAIL_ROAD_CLEARANCE_M,
    );
}

#[test]
fn channels_have_the_design_s_top_widths() {
    assert_close(Channel::of(WaterClass::River, None).top_m(), 21.0);
    assert_close(Channel::of(WaterClass::Stream, None).top_m(), 4.5);
    assert_close(Channel::of(WaterClass::Creek, None).top_m(), 2.8);
    assert_close(Channel::of(WaterClass::Stream, Some(5.0)).top_m(), 6.5);
}

#[test]
fn unbelievable_widths_fall_back_to_the_class_default() {
    for width in [Some(0.0), Some(-1.0), Some(f64::NAN), Some(1e9)] {
        assert_close(Channel::of(WaterClass::Stream, width).top_m(), 4.5);
        assert_close(Channel::of(WaterClass::River, width).top_m(), 21.0);
    }
    // a width above 200 m is not believed
    assert_close(Channel::of(WaterClass::Stream, Some(201.0)).top_m(), 4.5);
    assert_close(
        Channel::of(WaterClass::River, Some(f64::INFINITY)).top_m(),
        21.0,
    );
    // a believable one replaces the bed, and the banks stay the class's
    assert_close(Channel::of(WaterClass::River, Some(200.0)).top_m(), 206.0);
    // and a narrow one is believed too: a stream of half a metre is half a metre wide, not 3 m (ruling F15)
    assert_close(Channel::of(WaterClass::Stream, Some(0.5)).bed_m, 0.5);
    assert_close(Channel::of(WaterClass::Stream, Some(0.5)).top_m(), 2.0);
}

#[test]
fn odd_input_never_makes_the_room_nan() {
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    for width in [
        None,
        Some(0.0),
        Some(-1.0),
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(1e9),
    ] {
        let stream = Member::water(
            "w",
            line(),
            NONE,
            Channel::of(WaterClass::Stream, width),
            WaterClass::Stream,
        );
        let need = room(&stream, 0.0, &road, 0.0, true, 0.0);
        assert!(need.is_finite() && need > 0.0, "{width:?} gave {need}");
        // the height difference is untrusted too: a NaN one is level ground
        let need = room(&road, 0.0, &stream, 50.0, false, f64::NAN);
        assert!(need.is_finite() && need > 0.0, "{width:?} gave {need}");
    }
    // a channel whose banks are broken still has a bed
    let flat = Channel {
        bed_m: 3.0,
        depth_m: 0.6,
        bank_slope: 0.0,
    };
    let odd = Member::water("w", line(), NONE, flat, WaterClass::Stream);
    assert_close(flat.top_m(), 3.0);
    let need = room(&odd, 0.0, &road, 0.0, true, 4.0);
    assert!(need.is_finite() && need > 0.0, "{need}");
}

#[test]
fn a_channel_needs_its_room_to_a_road_s_edge_and_to_a_track() {
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    for (class, to_road_edge, to_track) in [
        (WaterClass::Stream, 4.75, 7.75),
        (WaterClass::River, 13.0, 16.0),
        (WaterClass::Creek, 3.9, 6.9),
    ] {
        let water = Member::water("w", line(), NONE, Channel::of(class, None), class);
        assert_close(
            room(&water, 0.0, &road, 0.0, true, 0.0) - road.half_m,
            to_road_edge,
        );
        assert_close(room(&water, 0.0, &rail, 0.0, true, 0.0), to_track);
    }
}

#[test]
fn a_hillside_pair_is_held_to_the_room_the_placed_measure_asks() {
    // one measure for the corridor and the placed track (B3b, R1): the build asks the road's edge `max(6, bed_half + s + 1.5)`
    // from a track's centre, never more than 15 m (`railclear::edge_room`), with `s` the width the slope takes (the rail's fill
    // 1:2 where it stands higher, its cut 1:1.5 where lower) and the bed half 2.5 m of a single track. The corridor asks the same of a
    // rail–road pair: on a middle slope less than a clearance plus the slope, which 6 + min(s, 9) overshot by up to 2 m
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    let edge = |dz: f64| room(&rail, 0.0, &road, 0.0, true, dz) - road.half_m;
    let other_way = |dz: f64| room(&road, 0.0, &rail, 0.0, false, -dz) - road.half_m;
    for (dz, want) in [
        (0.0, 6.0),
        (0.5, 6.0),  // s = 1: 5.0 is under the clearance
        (2.0, 8.0),  // s = 4: 2.5 + 4 + 1.5
        (5.0, 14.0), // s = 10
        (12.0, 15.0),
        (30.0, 15.0),
        (-2.0, 7.0), // cut: s = 3
        (-6.0, 13.0),
        (-30.0, 15.0),
    ] {
        assert_close(edge(dz), want);
        // the pair the other way round asks the same: the slope is the track's whichever member comes first
        assert_close(other_way(dz), want);
    }
}

#[test]
fn a_platform_widens_its_side_only_over_its_length() {
    let mut rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    rail.extras.push(Extra {
        from_m: 20.0,
        to_m: 80.0,
        side: Side::Left,
        half_m: 1.5,
    });
    assert!(rail.half_at(50.0, Side::Left) > rail.half_at(50.0, Side::Right));
    assert_close(
        rail.half_at(50.0, Side::Right),
        rail.half_at(10.0, Side::Left),
    );
    assert_close(rail.half_at(50.0, Side::Left), 2.5 + 1.5);
    assert_close(
        rail.half_at(90.0, Side::Left),
        rail.half_at(90.0, Side::Right),
    );
    // and the room to a road on the platform's side is what the platform needs
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    assert!(room(&rail, 50.0, &road, 50.0, true, 0.0) > room(&rail, 50.0, &road, 50.0, false, 0.0));
}

// --- measuring where the room is short (spec 5.2, 5.5) -----------------------------------------------------------------

use naves_core::corridor::{Ground, Obstacle, Run, conflicts, crossings, neighbours};

/// A straight line from `(x0, y)` to `(x1, y)`, sampled by the measurement.
fn across(x0: f64, x1: f64, y: f64) -> Vec<(f64, f64)> {
    vec![(x0, y), (x1, y)]
}

/// `members` with a road of `width` m at `y` and a rail beside it at `rail_y`: the pair of the tests that only need it.
fn road_and_rail(width: f64, y: f64, rail_y: f64, x1: f64) -> Vec<Member> {
    vec![
        Member::rail("track", across(0.0, x1, rail_y), NONE, 5.0, 115.0),
        Member::road("road", across(0.0, x1, y), NONE, width, 12.0),
    ]
}

#[test]
fn a_road_four_metres_from_a_track_is_one_run_two_metres_short() {
    // the road's edge 4 m from the track's centre: 7 m between the centre lines, the room is 9 m
    let members = road_and_rail(6.0, 7.0, 0.0, 200.0);
    let runs = conflicts(&members, &[], None);
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    assert_eq!((run.a, run.b), (0, 1));
    assert_close(run.short_m, 2.0);
    // the run covers the whole pair, up to the half sample at each end
    assert!(
        (run.length_m - 200.0).abs() <= 8.0,
        "the run is {} m long",
        run.length_m
    );
    // edge to edge at the worst sample: 7 m between the centres less both halves
    assert_close(run.gap_m, 7.0 - 2.5 - 3.0);
    assert_close(run.summed_m2, 2.0 * run.length_m);
    assert_close(run.at.1, 0.0);
}

#[test]
fn a_crossing_is_not_a_run() {
    // a road crossing the track at 60 degrees: the crossing zone of R59 and R61 is no neighbourhood
    let members = vec![
        Member::rail("track", across(0.0, 200.0, 0.0), NONE, 5.0, 115.0),
        Member::road("road", vec![(50.0, -86.6), (150.0, 86.6)], NONE, 6.0, 12.0),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::<Run>::new());
    // and the crossing is counted as one
    let mut want = std::collections::BTreeMap::new();
    want.insert((0, 1), 1);
    assert_eq!(crossings(&members), want);
}

#[test]
fn a_road_that_crosses_and_then_runs_along_is_a_run_after_the_zone() {
    let members = vec![
        Member::rail("track", across(0.0, 500.0, 0.0), NONE, 5.0, 115.0),
        Member::road(
            "road",
            vec![(50.0, -86.6), (100.0, 0.0), (250.0, 7.0), (450.0, 7.0)],
            NONE,
            6.0,
            12.0,
        ),
    ];
    let runs = conflicts(&members, &[], None);
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    // the zone ends where the rail's centre is the room (9.0 m, the clearance 6.0 plus the road's half) from the road's
    // centre: 9.0 / sin 60 = 10.4 m along the rail from the crossing at (100, 0), plus the zone's own step of margin, and
    // the worst sample is the first one outside it, within a step
    let zone_end = 100.0 + (6.0 + 3.0) / 0.866 + 4.0;
    assert!(
        (run.at.0 - zone_end).abs() <= 4.0,
        "the worst sample is at {}, the zone ends at {zone_end:.1}",
        run.at.0
    );
    assert!(run.length_m > 250.0, "the run is {} m long", run.length_m);
    assert!(run.short_m > 2.0, "the run is {} m short", run.short_m);
}

#[test]
fn two_stretches_that_meet_end_to_end_are_no_run_and_no_neighbour_pair() {
    // two stretches of one road that continue each other at node 2: a meet, not two lines side by side (spec 5.4)
    let members = vec![
        Member::road("a", across(0.0, 100.0, 0.0), [1, 2], 6.0, 12.0),
        Member::road("b", across(100.0, 200.0, 0.0), [2, 3], 6.0, 12.0),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
    // and the same where the two only meet in the same place, without a node id (1 cm counts as the same place)
    let members = vec![
        Member::road("a", across(0.0, 100.0, 0.0), [1, 2], 6.0, 12.0),
        Member::road("b", vec![(100.005, 0.0), (200.0, 0.0)], [7, 8], 6.0, 12.0),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
}

#[test]
fn a_kink_at_a_node_is_no_run_within_the_room_there() {
    // two stretches that meet at 5 degrees, neither longer than the room: still a meet, and no run
    let members = vec![
        Member::road("a", across(0.0, 8.0, 0.0), [1, 2], 6.0, 12.0),
        Member::road("b", vec![(8.0, 0.0), (16.0, 0.7)], [2, 3], 6.0, 12.0),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
}

#[test]
fn a_road_that_leaves_a_junction_and_runs_along_is_a_run_after_the_meet_zone() {
    // a side road leaves the junction at (100, 0), bends and comes back to run 7 m beside the through road
    let members = vec![
        Member::road(
            "side",
            vec![(100.0, 0.0), (160.0, 52.0), (200.0, 7.0), (400.0, 7.0)],
            [2, 4],
            6.0,
            12.0,
        ),
        Member::road("through", across(100.0, 400.0, 0.0), [2, 3], 6.0, 12.0),
    ];
    let runs = conflicts(&members, &[], None);
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    assert_close(run.short_m, 2.0);
    assert!(run.length_m > 150.0, "the run is {} m long", run.length_m);
    let from_the_node = (run.at.0 - 100.0).hypot(run.at.1);
    assert!(
        from_the_node > 9.0 + 4.0,
        "the worst sample is {from_the_node:.1} m from the junction"
    );
    assert_ne!(neighbours(&members), Vec::new());
}

#[test]
fn rail_stretches_at_a_switch_are_no_run() {
    // the through track and the branch of a switch at 3 degrees: one node, no room to keep
    let members = vec![
        Member::rail("through", across(0.0, 100.0, 0.0), [1, 2], 5.0, 115.0),
        Member::rail(
            "branch",
            vec![(100.0, 0.0), (108.0, 0.42)],
            [2, 3],
            5.0,
            115.0,
        ),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
}

#[test]
fn two_waterways_at_a_confluence_are_no_run() {
    let stream = |id: &str, line: Vec<(f64, f64)>, nodes: [i64; 2]| {
        Member::water(
            id,
            line,
            nodes,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        )
    };
    let members = vec![
        stream("up", across(0.0, 100.0, 0.0), [1, 2]),
        stream("down", across(100.0, 200.0, 0.0), [2, 3]),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
}

#[test]
fn two_tracks_side_by_side_are_no_corridor_pair() {
    // two stretches of track 7 m apart would ask for a bed and its ditch between them, which is the rail stage's question
    // (spec 4.1: a double track is one member), so the corridor does not measure them — but the same two as roads it does
    let tracks = vec![
        Member::rail("a", across(0.0, 200.0, 0.0), NONE, 5.0, 115.0),
        Member::rail("b", across(0.0, 200.0, 7.0), NONE, 5.0, 115.0),
    ];
    assert_eq!(conflicts(&tracks, &[], None), Vec::new());
    assert_eq!(neighbours(&tracks), Vec::new());
    let roads = vec![
        Member::road("a", across(0.0, 200.0, 0.0), NONE, 6.0, 12.0),
        Member::road("b", across(0.0, 200.0, 7.0), NONE, 6.0, 12.0),
    ];
    let runs = conflicts(&roads, &[], None);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_close(runs[0].short_m, 2.0);
}

#[test]
fn a_t_without_a_node_id_is_a_second_contact_and_no_run() {
    // a side road ends on the middle of a through road, its end at no node: the pair meets there without a shared node, so
    // the room within the pair's room of that end is not measured (the plan's second-contacts ruling)
    let members = vec![
        Member::road("through", across(0.0, 400.0, 0.0), NONE, 6.0, 12.0),
        Member::road("side", vec![(200.0, 0.0), (200.0, -150.0)], NONE, 6.0, 12.0),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    // and outside the zone the two are a plain pair, so the solve has something to ask where the room is really short
    let pairs = neighbours(&members);
    assert!(
        pairs.len() < 100,
        "the two have {} sample pairs, which is not a handful past the zone",
        pairs.len()
    );
}

#[test]
fn two_ends_a_few_metres_apart_are_a_second_contact_and_no_run() {
    // two ways of one road that should share a node and do not: their ends 3 m apart, no crossing and no shared node, so
    // the pair meets in a junction cluster and the room within the pair's room of those ends is not measured
    let members = vec![
        Member::road("west", across(0.0, 200.0, 0.0), NONE, 6.0, 12.0),
        Member::road("east", across(203.0, 400.0, -3.0), NONE, 6.0, 12.0),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
}

#[test]
fn a_fork_at_five_degrees_is_no_run_within_the_zone_but_past_its_cap() {
    // the through road runs east from the node; the bough leaves it at 5 degrees, straightens 8.7 m beside it and holds
    // that line: the arms never reach their 9 m, so the meet zone stops at its 120 m cap and the bough is measured past it
    let members = vec![
        Member::road("through", across(0.0, 500.0, 0.0), [1, 2], 6.0, 12.0),
        Member::road(
            "bough",
            vec![(0.0, 0.0), (100.0, 8.7), (500.0, 8.7)],
            [1, 3],
            6.0,
            12.0,
        ),
    ];
    let runs = conflicts(&members, &[], None);
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    assert_close(run.short_m, 0.3);
    let from_the_node = run.at.0.hypot(run.at.1);
    assert!(
        from_the_node > 120.0,
        "the worst sample is {from_the_node:.1} m from the junction"
    );
    assert!(run.length_m > 300.0, "the run is {} m long", run.length_m);
}

#[test]
fn a_fork_on_a_slope_is_held_longer_than_the_same_fork_on_level_ground() {
    // a track running east from the node and a road that leaves it at 5 degrees and straightens 9.5 m beside it: a road
    // has no cut or fill of its own, so the fork is a track and a road, whose 1:1.5 cut sets the slope room
    //
    // on level ground the arms have their 9 m at about 95 m from the node and nothing is asked of them; with the ground
    // rising to the north the room grows with the height between the two, so the arms are still short of it at the 120 m
    // cap, and the road is measured past it
    let members = vec![
        Member::rail("track", across(0.0, 400.0, 0.0), [1, 2], 5.0, 115.0),
        Member::road(
            "road",
            vec![(0.0, 0.0), (100.0, 9.5), (400.0, 9.5)],
            [1, 3],
            6.0,
            12.0,
        ),
    ];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    let ground = |p: (f64, f64)| 100.0 + 0.25 * p.1;
    let runs = conflicts(&members, &[], Some(&Ground(&ground)));
    assert_eq!(runs.len(), 1, "{runs:?}");
    let from_the_node = runs[0].at.0.hypot(runs[0].at.1);
    assert!(
        from_the_node > 120.0,
        "the worst sample is {from_the_node:.1} m from the junction"
    );
    // the road stands 2.4 m higher than the track at 9.5 m: the track's cut takes 3.6 m, and the build asks the road's edge
    // 2.5 + 3.6 + 1.5 = 7.6 m from the track's centre (6.5 m away): 1.1 m short (the corridor asked 6 + 3.6 before it asked
    // the build's measure, B3b R1)
    assert!(
        (runs[0].short_m - 1.1).abs() < 0.1,
        "the run is {} m short",
        runs[0].short_m
    );
}

#[test]
fn a_stream_beside_a_road_is_measured() {
    // the stream's centre 2 m from the edge of a 6 m road: its room is 4.75 m from the edge
    let members = vec![
        Member::road("road", across(0.0, 200.0, 0.0), NONE, 6.0, 12.0),
        Member::water(
            "stream",
            across(0.0, 200.0, 5.0),
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        ),
    ];
    let runs = conflicts(&members, &[], None);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_close(runs[0].short_m, 2.75);
    assert_eq!((runs[0].a, runs[0].b), (0, 1));
}

#[test]
fn a_lake_behind_the_berm_is_measured_and_named_past_the_members() {
    // a road beside a lake's outline: the road's half, its verge and the lake's berm are the room
    let members = vec![Member::road(
        "road",
        across(0.0, 200.0, 0.0),
        NONE,
        6.0,
        12.0,
    )];
    let obstacle = Obstacle {
        id: "lake".to_owned(),
        outline: vec![
            (0.0, 4.0),
            (200.0, 4.0),
            (200.0, 40.0),
            (0.0, 40.0),
            (0.0, 4.0),
        ],
        margin_m: 1.0,
    };
    let runs = conflicts(&members, std::slice::from_ref(&obstacle), None);
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    assert_eq!(
        run.b,
        members.len(),
        "an obstacle is `members.len() + its index`"
    );
    assert_close(run.short_m, 3.0 + 1.5 + 1.0 - 4.0);
    assert_close(run.gap_m, 4.0 - 3.0);
}

#[test]
fn lines_far_apart_have_no_run() {
    let members = road_and_rail(6.0, 100.0, 0.0, 200.0);
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
    assert_eq!(crossings(&members), std::collections::BTreeMap::new());
}

#[test]
fn a_pair_gives_the_same_run_whichever_member_comes_first() {
    // a stream (banks 1:1) and a river (1:1.5) 6 m apart, their surfaces 2 m apart: the room takes the larger slope
    let ground = |p: (f64, f64)| if p.1 > 0.0 { 102.0 } else { 100.0 };
    let stream = || {
        Member::water(
            "stream",
            across(0.0, 120.0, 0.0),
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        )
    };
    let river = || {
        Member::water(
            "river",
            across(0.0, 120.0, 6.0),
            NONE,
            Channel::of(WaterClass::River, None),
            WaterClass::River,
        )
    };
    let first = conflicts(&[stream(), river()], &[], Some(&Ground(&ground)));
    let second = conflicts(&[river(), stream()], &[], Some(&Ground(&ground)));
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(second.len(), 1, "{second:?}");
    let (a, b) = (&first[0], &second[0]);
    assert_close(a.short_m, b.short_m);
    assert_close(a.length_m, b.length_m);
    assert_close(a.gap_m, b.gap_m);
    // 10.5 + 1.0 + 1.0 + 2.25 = 14.75 of level ground, + 2.0 / (1 / 1.5) = 3.0 of slope (the river's fill), less 6.0
    assert_close(a.short_m, 14.75 + 3.0 - 6.0);
    assert_eq!((a.a, a.b), (0, 1));
    assert_eq!((b.a, b.b), (0, 1));
}

#[test]
fn an_end_on_contact_stays_one_crossing_while_the_end_is_within_half_a_metre() {
    // a road whose end lies on the track, 0.3 m short of it or 0.3 m beyond it is one contact; it is the same one as the
    // road that passes the track by 2 m, so a move between these does not change what crosses what (the corridor step compares
    // the counts before and after); a road that ends 0.6 m short of the track has no contact any more
    let count = |end: f64| {
        let members = vec![
            Member::rail("track", across(0.0, 300.0, 0.0), NONE, 5.0, 115.0),
            Member::road("road", vec![(100.0, -50.0), (100.0, end)], NONE, 6.0, 12.0),
        ];
        crossings(&members).get(&(0, 1)).copied().unwrap_or(0)
    };
    for end in [0.0, -0.3, 0.3, 2.0] {
        assert_eq!(count(end), 1, "an end at {end}");
    }
    assert_eq!(count(-0.6), 0);
}

#[test]
fn crossings_counts_each_pair() {
    // a track crossing a road twice, and a road stretch that only meets the track's line at a shared node
    let members = vec![
        Member::rail("track", across(0.0, 300.0, 0.0), NONE, 5.0, 115.0),
        Member::road(
            "twice",
            vec![(60.0, -40.0), (60.0, 40.0), (100.0, 40.0), (100.0, -40.0)],
            NONE,
            6.0,
            12.0,
        ),
        Member::road("end", vec![(300.0, 0.0), (400.0, 0.0)], NONE, 6.0, 12.0),
    ];
    let mut want = std::collections::BTreeMap::new();
    want.insert((0, 1), 2);
    assert_eq!(crossings(&members), want);
}

#[test]
fn neighbours_names_the_samples_of_both_members() {
    let members = road_and_rail(6.0, 10.0, 0.0, 100.0);
    let pairs = neighbours(&members);
    // 26 samples every 4 m each side, and the road's sample opposite each of them
    assert_eq!(pairs.len(), 26, "{pairs:?}");
    assert_eq!(pairs[0], (0, 0, 1, 0));
    assert!(pairs.iter().all(|&(a, k, b, m)| a == 0 && b == 1 && k == m));
    assert_eq!(pairs[25], (0, 25, 1, 25));
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 40,
        rng_seed: RngSeed::Fixed(0x6e61_7665_735f_3063),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/corridor.txt",
        ))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn conflicts_never_panics_and_is_finite(lines in proptest::collection::vec(line_of_points(), 0..3)) {
        let surface = |p: (f64, f64)| 100.0 + (p.0 * 0.5).sin() * 3.0;
        let members: Vec<Member> = lines
            .iter()
            .enumerate()
            .map(|(i, points)| {
                if i % 2 == 0 {
                    Member::road(&format!("road{i}"), points.clone(), NONE, 6.0, 12.0)
                } else {
                    Member::rail(&format!("rail{i}"), points.clone(), NONE, 5.0, 115.0)
                }
            })
            .collect();
        let obstacles = [Obstacle {
            id: "lake".to_owned(),
            outline: vec![(10.0, 10.0), (60.0, 10.0), (60.0, 60.0)],
            margin_m: 1.0,
        }];
        for ground in [None, Some(&Ground(&surface))] {
            for run in conflicts(&members, &obstacles, ground) {
                prop_assert!(run.length_m.is_finite() && run.length_m >= 0.0);
                prop_assert!(run.short_m.is_finite() && run.short_m > 0.0);
                prop_assert!(run.summed_m2.is_finite() && run.summed_m2 >= 0.0);
                prop_assert!(run.at.0.is_finite() && run.at.1.is_finite());
                prop_assert!(run.a < members.len());
                prop_assert!(run.b > run.a && run.b < members.len() + obstacles.len());
            }
            prop_assert!(neighbours(&members).len() < 100_000);
            prop_assert!(crossings(&members).len() < 100_000);
        }
    }
}

/// A line of up to six points within 200 m: two-point lines, points twice at the same place and lines shorter than the step
/// are all in it.
fn line_of_points() -> impl Strategy<Value = Vec<(f64, f64)>> {
    proptest::collection::vec((-100.0_f64..100.0, -100.0_f64..100.0), 0..6).prop_map(
        |points: Vec<(f64, f64)>| {
            let mut out: Vec<(f64, f64)> = Vec::with_capacity(points.len() + 2);
            for (k, p) in points.into_iter().enumerate() {
                if k == 1 {
                    // a doubled point: no length between them
                    out.push(p);
                }
                out.push(p);
            }
            if out.is_empty() {
                out.push((0.0, 0.0));
            }
            out
        },
    )
}

// --- the solve for one group (spec 5.3) ------------------------------------------------------------------------------

use naves_core::corridor::{
    Cause, Hold, Params, ROOM_SLACK_M, Solution, obstacles_near, solve, water_intrusions,
};

/// A straight track along x, 400 m.
fn rail() -> Member {
    Member::rail("track", across(0.0, 400.0, 0.0), NONE, 5.0, 115.0)
}

/// A 6 m road along the track, 2 m to its north, 300 m, both its ends 50 m inside the track's.
fn road() -> Member {
    Member::road("road", across(50.0, 350.0, 2.0), NONE, 6.0, 12.0)
}

/// The least distance between a point of `line` and `other`, in metres.
fn min_distance(line: &[(f64, f64)], other: &[(f64, f64)]) -> f64 {
    line.iter()
        .filter_map(|p| naves_core::railclear::distance_to(*p, other))
        .fold(f64::INFINITY, f64::min)
}

/// The tightest bend of `line`, in metres: the smallest radius of the circles through three consecutive points.
fn tightest_radius(line: &[(f64, f64)]) -> f64 {
    line.windows(3)
        .map(|w| match w {
            [a, b, c] => naves_core::smooth::radius_at(*a, *b, *c),
            _ => f64::INFINITY,
        })
        .fold(f64::INFINITY, f64::min)
}

/// The numbers of a solution as their bit patterns: two runs agree bit for bit or they do not.
fn bits(s: &Solution) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for line in &s.lines {
        for p in line {
            out.push(p.0.to_bits());
            out.push(p.1.to_bits());
        }
    }
    for node in s.nodes.keys() {
        out.push(u64::from_ne_bytes(node.to_ne_bytes()));
    }
    for moved in &s.moved_m {
        out.push(moved.to_bits());
    }
    out
}

#[test]
fn a_road_on_a_track_moves_until_the_track_has_its_room() {
    // rail straight along x, 400 m; 6 m road along it 2 m to the north, 300 m, both ends 50 m inside;
    // the road's ends are `NONE` nodes: free samples (Task 9 keeps that)
    let s = solve(&[rail(), road()], &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[0], rail().line);
    assert!(s.left.is_empty(), "{:?}", s.left);
    // 6.0 to the edge + half the road (the rows ask for 9.0 + ROOM_SLACK_M)
    assert!(min_distance(&s.lines[1][..], &rail().line) >= 9.0);
    assert!(s.moved_m[1] >= 7.0, "it moved {}", s.moved_m[1]);
    assert!(s.lines[1].iter().all(|p| p.1 > 0.0)); // still north of the track
    assert!(tightest_radius(&s.lines[1]) >= 12.0);
}

#[test]
fn the_ends_of_a_moved_line_stay_where_they_were_when_held() {
    // the road's first 20 m lie on a bridge: held, and the move tapers out of them
    let mut road = road();
    road.holds.push(Hold {
        from_m: 0.0,
        to_m: 20.0,
        cause: Cause::Bridge,
        by: "bridge".to_owned(),
    });
    let s = solve(&[rail(), road], &[], None, Params::FIRST).unwrap();
    let (first, last) = (s.lines[1][0], s.lines[1][s.lines[1].len() - 1]);
    assert_close(first.0, 50.0);
    assert_close(first.1, 2.0);
    // the far end is free and goes with the move, and the middle has its room
    assert!(last.1 > 9.0, "the far end is at {}", last.1);
    let furthest = s.lines[1].iter().map(|p| p.1).fold(0.0, f64::max);
    assert!(
        furthest > 9.0,
        "the road's furthest point is at y = {furthest}"
    );
    // and it grows out of the held end gently enough for the road's tightest bend
    assert!(tightest_radius(&s.lines[1]) >= 12.0 - 1e-6);
}

#[test]
fn a_member_far_from_any_neighbour_is_the_same_vec() {
    let members = vec![
        rail(),
        Member::road("far", across(0.0, 300.0, 100.0), NONE, 6.0, 12.0),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[0], members[0].line);
    assert_eq!(s.lines[1], members[1].line);
    assert_eq!(s.moved_m, vec![0.0, 0.0]);
    assert_eq!(s.left, Vec::new());
    assert!(s.nodes.is_empty());
}

#[test]
fn a_road_squeezed_from_both_sides_stays_between_and_is_reported() {
    // tracks 10 m apart with a 6 m road between them: the 9 m of room each side cannot be made in 10 m
    let members = vec![
        Member::rail("south", across(0.0, 300.0, 0.0), NONE, 5.0, 115.0),
        Member::rail("north", across(0.0, 300.0, 10.0), NONE, 5.0, 115.0),
        Member::road("road", across(0.0, 300.0, 5.0), NONE, 6.0, 12.0),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let ys: Vec<f64> = s.lines[2].iter().map(|p| p.1).collect();
    assert!(
        ys.iter().all(|y| *y > 0.0 && *y < 10.0),
        "the road is at {ys:?}"
    );
    assert!(s.moved_m[2] < 0.5, "the road moved {} m", s.moved_m[2]);
    // the two runs are the road against each of the tracks
    assert_eq!(s.left.len(), 2, "{:?}", s.left);
    assert!(s.left.iter().all(|run| run.b == 2), "{:?}", s.left);
    assert!(s.left.iter().all(|run| run.short_m > 3.0), "{:?}", s.left);
}

#[test]
fn a_road_crossing_twice_keeps_both_crossings() {
    let members = vec![
        Member::rail("track", across(0.0, 300.0, 0.0), NONE, 5.0, 115.0),
        Member::road(
            "twice",
            vec![(60.0, -40.0), (60.0, 40.0), (100.0, 40.0), (100.0, -40.0)],
            NONE,
            6.0,
            12.0,
        ),
    ];
    let before = crossings(&members);
    assert_eq!(before.values().copied().collect::<Vec<_>>(), vec![2]);
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let moved: Vec<Member> = members
        .iter()
        .zip(&s.lines)
        .map(|(member, line)| Member {
            line: line.clone(),
            ..member.clone()
        })
        .collect();
    assert_eq!(crossings(&moved), before);
}

#[test]
fn a_road_beside_an_obstacle_moves_and_the_obstacle_s_room_is_kept() {
    // a square lake 1 m from the road: half the road (3.0), its verge (1.5) and the lake's berm (1.0) are 5.5 m
    let lake = Obstacle {
        id: "lake".to_owned(),
        outline: vec![
            (0.0, 5.0),
            (300.0, 5.0),
            (300.0, 200.0),
            (0.0, 200.0),
            (0.0, 5.0),
        ],
        margin_m: 1.0,
    };
    let members = vec![Member::road(
        "road",
        across(0.0, 300.0, 4.0),
        NONE,
        6.0,
        12.0,
    )];
    let s = solve(&members, std::slice::from_ref(&lake), None, Params::FIRST).unwrap();
    assert!(s.moved_m[0] > 4.0, "the road moved {}", s.moved_m[0]);
    assert!(s.left.is_empty(), "{:?}", s.left);
    // the row asks for the room plus ROOM_SLACK_M, and the slack's own cost gives a fraction of a millimetre of it back
    let distance = min_distance(&s.lines[0], &lake.outline);
    assert!(
        distance >= 5.5 + ROOM_SLACK_M - 0.01,
        "the road is {distance} m from the lake"
    );
    // and it moved away from the lake, not into it
    assert!(s.lines[0].iter().all(|p| p.1 < 4.0));
}

#[test]
fn a_move_stops_at_the_member_s_limit() {
    // a bed 50 m wide needs 31.5 m of room from the road's centre: more than the 20 m a road may move
    let members = vec![
        Member::rail("wide", across(0.0, 400.0, 0.0), NONE, 50.0, 115.0),
        road(),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        s.moved_m[1] <= 20.0 + 1e-6,
        "the road moved {}",
        s.moved_m[1]
    );
    assert!(s.moved_m[1] > 19.5, "the road moved {}", s.moved_m[1]);
    assert_ne!(s.left, Vec::new());
}

#[test]
fn with_rails_free_the_rail_takes_a_sixteenth_of_a_six_metre_road_s_move() {
    // level ground, both free: the moves split as the weights do, 1 (the road's width / 6) to 16 (the track's)
    let s = solve(&[rail(), road()], &[], None, Params::SECOND).unwrap();
    let ratio = s.moved_m[0] / s.moved_m[1];
    assert!(
        (ratio - 1.0 / 16.0).abs() <= 0.2 / 16.0,
        "the track took {ratio} of the road's move"
    );
}

#[test]
fn a_road_whose_end_lies_on_another_road_does_not_move() {
    // a side road ends on the middle of a through road, neither end at a node: a second contact, no room rows there, so
    // the solve leaves both lines as they are
    let members = vec![
        Member::road("through", across(0.0, 400.0, 0.0), NONE, 6.0, 12.0),
        Member::road("side", vec![(200.0, 0.0), (200.0, -150.0)], NONE, 6.0, 12.0),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[0], members[0].line);
    assert_eq!(s.lines[1], members[1].line);
    assert_eq!(s.moved_m, vec![0.0, 0.0]);
}

#[test]
fn two_ends_a_few_metres_apart_do_not_move() {
    // the same junction cluster through the solve: the two ways keep their lines, and nothing is left short
    let members = vec![
        Member::road("west", across(0.0, 200.0, 0.0), NONE, 6.0, 12.0),
        Member::road("east", across(203.0, 400.0, -3.0), NONE, 6.0, 12.0),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[0], members[0].line);
    assert_eq!(s.lines[1], members[1].line);
    assert_eq!(s.moved_m, vec![0.0, 0.0]);
}

/// A held curved track 5 km away: a Chebyshev radius of 300 m whose vertices alternate 4.5 m and 1.0 m apart, so that the
/// solve walks it in samples 2.25 m and 1.0 m apart.
fn uneven_curve() -> Member {
    let mut line: Vec<(f64, f64)> = Vec::new();
    let mut angle = 0.0_f64;
    let mut long = true;
    for _ in 0..120 {
        let step = if long { 4.5 } else { 1.0 };
        long = !long;
        angle += step / 300.0;
        line.push((5000.0 + 300.0 * angle.cos(), 5000.0 + 300.0 * angle.sin()));
    }
    Member::rail("curve", line, NONE, 5.0, 115.0)
}

/// The `y` of `line` at `x`, interpolated between its points; `NaN` where `x` lies outside it.
fn y_at(line: &[(f64, f64)], x: f64) -> f64 {
    for w in line.windows(2) {
        if let [a, b] = w
            && (a.0 <= x && x <= b.0 || b.0 <= x && x <= a.0)
            && (a.0 - b.0).abs() > 0.0
        {
            let t = (x - a.0) / (b.0 - a.0);
            return a.1 + t * (b.1 - a.1);
        }
    }
    f64::NAN
}

/// The offset of the moved straight track from its own line at each of its 4 m samples, in metres.
fn rail_offsets(line: &[(f64, f64)]) -> Vec<f64> {
    (0..=100_u32)
        .map(|k| y_at(line, 4.0 * f64::from(k)))
        .collect()
}

/// The nearest point of `line` to `at` and how far away it is.
fn nearest_on(line: &[(f64, f64)], at: (f64, f64)) -> Option<((f64, f64), f64)> {
    let mut best: Option<((f64, f64), f64)> = None;
    for w in line.windows(2) {
        let [a, b] = w else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        if length <= 0.0 {
            continue;
        }
        let t = (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (length * length)).clamp(0.0, 1.0);
        let foot = (a.0 + t * dx, a.1 + t * dy);
        let d = (foot.0 - at.0).hypot(foot.1 - at.1);
        if best.is_none_or(|(_, have)| d < have) {
            best = Some((foot, d));
        }
    }
    best
}

/// Which side of the line `a` the line `b` comes closest to it on: `1` for `a`'s left, `-1` for its right, `0` where the two
/// meet or `a` has no direction there.
fn side_of(a: &[(f64, f64)], b: &[(f64, f64)]) -> i32 {
    let mut best: Option<(f64, i32)> = None;
    for (k, point) in a.iter().enumerate() {
        let Some(next) = a.get(k + 1).map(|p| (p.0 - point.0, p.1 - point.1)) else {
            continue;
        };
        let Some((foot, d)) = nearest_on(b, *point) else {
            continue;
        };
        let cross = next.0 * (foot.1 - point.1) - next.1 * (foot.0 - point.0);
        let side = if cross > 0.0 {
            1
        } else if cross < 0.0 {
            -1
        } else {
            0
        };
        if best.is_none_or(|(have, _)| d < have) {
            best = Some((d, side));
        }
    }
    best.map_or(0, |(_, side)| side)
}

#[test]
fn a_held_curved_rail_with_uneven_vertices_does_not_stop_the_road() {
    // an unrelated held track with a Chebyshev radius of 300 m, its vertices 4.5 m and 1.0 m apart: its own bend rows must
    // not make the group unmeetable, so the road still moves and nothing is left short
    let curve = uneven_curve();
    let members = vec![rail(), road(), curve.clone()];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[2], curve.line);
    assert_eq!(s.moved_m[2], 0.0);
    assert!(s.moved_m[1] >= 7.0, "the road moved {}", s.moved_m[1]);
    assert!(s.left.is_empty(), "{:?}", s.left);
}

#[test]
fn the_ends_of_a_road_beside_a_track_keep_their_room() {
    // the road's ends off the track's sample grid, one x0 per way the two sample sets can fall against each other
    for x0 in [49.5, 50.0, 50.5, 51.0, 51.5, 52.0] {
        let members = vec![
            rail(),
            Member::road("road", across(x0, x0 + 300.0, 2.0), NONE, 6.0, 12.0),
        ];
        let s = solve(&members, &[], None, Params::FIRST).unwrap();
        assert!(s.left.is_empty(), "x0 = {x0}: {:?}", s.left);
        let (first, last) = (s.lines[1][0], s.lines[1][s.lines[1].len() - 1]);
        assert!(
            first.1 >= 9.0 && last.1 >= 9.0,
            "x0 = {x0}: the ends are at {} and {}",
            first.1,
            last.1
        );
    }
}

#[test]
fn a_road_lying_on_the_track_is_moved_off_it() {
    // no direction to read from a distance of zero: the solve takes the side the sample's own normal gives, so the road is
    // moved off the track the same way however the geometry is written down
    let members = vec![
        rail(),
        Member::road("road", across(50.0, 350.0, 0.0), NONE, 6.0, 12.0),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        min_distance(&s.lines[1], &rail().line) >= 9.0,
        "{:?}",
        s.lines[1]
    );
    assert!(s.left.is_empty(), "{:?}", s.left);
    // the same road written with a negative zero goes the same way, to the bit
    let members = vec![
        rail(),
        Member::road("road", across(50.0, 350.0, -0.0), NONE, 6.0, 12.0),
    ];
    let same = solve(&members, &[], None, Params::FIRST).unwrap();
    assert_eq!(bits(&s), bits(&same));
}

#[test]
fn a_freed_rail_never_changes_its_offset_faster_than_the_spec_allows() {
    // only a 25 m road is beside the track, so its free window is 145 m of its 400 m and its move has to ramp out: the
    // steepest thing the solve may use is 1 m in 25 m, and 1 m in 50 m on the retry
    for (params, per_m) in [(Params::SECOND, 1.0 / 25.0), (Params::RETRY, 1.0 / 50.0)] {
        let members = vec![
            rail(),
            Member::road("road", across(190.0, 215.0, 2.0), NONE, 6.0, 12.0),
        ];
        let s = solve(&members, &[], None, params).unwrap();
        let offsets = rail_offsets(&s.lines[0]);
        let furthest = offsets.iter().fold(0.0_f64, |worst, o| worst.max(o.abs()));
        assert!(
            furthest > 0.3,
            "{params:?}: the track only moved {furthest} m"
        );
        for pair in offsets.windows(2) {
            if let [a, b] = pair {
                let change = (b - a).abs();
                assert!(
                    change <= per_m * 4.0 + 1e-6,
                    "{params:?}: the track's offset changed {change} m in 4 m"
                );
            }
        }
    }
}

#[test]
fn a_road_between_a_track_and_a_lake_stays_out_of_the_lake() {
    // the road gives way to the track and would run into the lake on its other side: its room to the lake costs it part of
    // that move. The row is posed at every free sample of the road that could reach the water, not only at the samples that
    // are already short, and it may not give up more of the lake's room than it is short of already, so the road stops at the
    // room it needs (5.5 m: half the road, its verge and the lake's margin) and the metre it cannot give the track is
    // reported. Round 1 let it come 3.1 m from the water and move 6.9 m; a lake at 12 m of its line now leaves it 4.4 m.
    let near = lake_at(12.0);
    let members = vec![rail(), road()];
    let s = solve(&members, std::slice::from_ref(&near), None, Params::FIRST).unwrap();
    assert!(s.moved_m[1] > 4.0, "the road moved {}", s.moved_m[1]);
    assert!(
        s.moved_m[1] < 4.7,
        "the road moved its whole 7.1 m into the lake's room: {}",
        s.moved_m[1]
    );
    let distance = min_distance(&s.lines[1], &near.outline);
    assert!(distance >= 5.5, "the road is {distance} m from the water");
    assert_ne!(s.left, Vec::new());
    // 17 m beyond it both rooms are makeable, so the road moves its full 7.1 m and leaves nothing short
    let far = lake_at(17.0);
    let s = solve(&members, std::slice::from_ref(&far), None, Params::FIRST).unwrap();
    assert!(s.moved_m[1] > 7.0, "the road moved {}", s.moved_m[1]);
    let distance = min_distance(&s.lines[1], &far.outline);
    assert!(distance >= 4.0, "the road is {distance} m from the lake");
    assert_eq!(s.left, Vec::new());
}

/// A lake whose near shore runs along `y`, from x = 0 to x = 400, with the water to the north of it.
fn lake_at(y: f64) -> Obstacle {
    Obstacle {
        id: "lake".to_owned(),
        outline: vec![
            (0.0, y),
            (400.0, y),
            (400.0, y + 40.0),
            (0.0, y + 40.0),
            (0.0, y),
        ],
        margin_m: 1.0,
    }
}

#[test]
fn the_same_pair_moves_the_same_however_the_sample_grids_fall() {
    // the track is sampled every 4 m from 0, so a road from 50 has its samples halfway between the track's while a road from
    // 52 lines them up. The room of the pair is asked at the track's samples, one row per sample, each weighed by the 4 m of
    // line it stands for, so the road's move is the same either way: 0.1 mm apart here. The track is held, so nothing but the
    // grid can decide the move; the two sides squeezing a road between them is `a_road_squeezed_by_two_tracks_…`.
    let offset = solve(
        &[
            rail(),
            Member::road("road", across(50.0, 350.0, 2.0), NONE, 6.0, 12.0),
        ],
        &[],
        None,
        Params::FIRST,
    )
    .unwrap();
    let aligned = solve(
        &[
            rail(),
            Member::road("road", across(52.0, 350.0, 2.0), NONE, 6.0, 12.0),
        ],
        &[],
        None,
        Params::FIRST,
    )
    .unwrap();
    for (one, other) in offset.moved_m.iter().zip(&aligned.moved_m) {
        assert!(
            (one - other).abs() <= 0.01,
            "the grids decide the move: {one} against {other}"
        );
    }
}

#[test]
fn a_road_squeezed_by_two_tracks_stays_centred_whatever_the_grids_do() {
    // two held tracks 14 m apart with a road between them, 9.1 m of room needed to each: it cannot have both, so the same
    // shortfall is given up on each side and the road stays where it is. A metre of room must not cost more on one side
    // because the two sample grids happen to fall together there: the samples of a track are 4 m apart from 0 or from 2, the
    // road's from 50, so it is offset from a track at 0 and lined up with one at 2.
    for (south, north) in [(0.0, 0.0), (0.0, 2.0), (2.0, 2.0)] {
        let members = vec![
            Member::rail("south", across(south, 400.0, 0.0), NONE, 5.0, 115.0),
            Member::rail("north", across(north, 400.0, 14.0), NONE, 5.0, 115.0),
            Member::road("road", across(50.0, 350.0, 7.0), NONE, 6.0, 12.0),
        ];
        let s = solve(&members, &[], None, Params::FIRST).unwrap();
        let y = y_at(&s.lines[2], 200.0);
        assert!(
            (y - 7.0).abs() <= 0.05,
            "the grids decide the squeeze: the road is at {y} m with the tracks at {south} and {north}"
        );
    }
}

#[test]
fn a_road_inside_a_lake_is_moved_out_of_it_and_never_deeper() {
    // the lake's body lies north of its shore at y = 1 and the road runs at y = 2, a metre inside the water: its room lies
    // south of it, so the road has to leave the lake, not sink further into it
    let lake = lake_at(1.0);
    let members = vec![Member::road(
        "road",
        across(100.0, 300.0, 2.0),
        NONE,
        6.0,
        12.0,
    )];
    let s = solve(&members, std::slice::from_ref(&lake), None, Params::FIRST).unwrap();
    let y = y_at(&s.lines[0], 200.0);
    assert!(y < 2.0, "the road sank to {y} m, deeper into the lake");
    // free to leave it, it takes the 5.5 m of room it needs and stands out of the water
    let distance = min_distance(&s.lines[0], &lake.outline);
    assert!(distance >= 5.5, "the road is {distance} m from the shore");
    assert_eq!(s.left, Vec::new());
    // held to 2 m of move it cannot have its room, and what it lacks is reported against the lake
    let mut held = members.clone();
    held[0].max_move_m = 2.0;
    let s = solve(&held, std::slice::from_ref(&lake), None, Params::FIRST).unwrap();
    let y = y_at(&s.lines[0], 200.0);
    assert!(y < 2.0, "the road sank to {y} m, deeper into the lake");
    assert!(
        s.left.iter().any(|run| run.a == 0 && run.b == 1),
        "the lake's shortfall is not reported: {:?}",
        s.left
    );
}

#[test]
fn two_outlines_facing_a_road_under_a_hand_span_leave_the_group_solvable() {
    // a road on a causeway with water 5 cm on either side: neither room can be made and both have to be given up, so what
    // keeps the group from being abandoned is that a slack may reach past the room of the model
    let causeway = Obstacle {
        id: "north".to_owned(),
        outline: vec![
            (0.0, 0.05),
            (400.0, 0.05),
            (400.0, 40.0),
            (0.0, 40.0),
            (0.0, 0.05),
        ],
        margin_m: 1.0,
    };
    let south = Obstacle {
        id: "south".to_owned(),
        outline: vec![
            (0.0, -0.05),
            (0.0, -40.0),
            (400.0, -40.0),
            (400.0, -0.05),
            (0.0, -0.05),
        ],
        margin_m: 1.0,
    };
    let members = vec![
        Member::road("road", across(100.0, 300.0, 0.0), NONE, 6.0, 12.0),
        Member::road("other", across(100.0, 300.0, 50.0), NONE, 6.0, 12.0),
    ];
    let shore = lake_at(55.0);
    let obstacles = vec![causeway, south, shore];
    let s = solve(&members, &obstacles, None, Params::FIRST).unwrap();
    // the other road has a lake of its own to keep clear of, which the group has to solve for
    assert!(
        s.moved_m[1] > 0.4,
        "the group was abandoned: the other road moved {}",
        s.moved_m[1]
    );
    assert!(
        y_at(&s.lines[0], 200.0).abs() < 0.15,
        "the causeway road left its causeway"
    );
}

#[test]
fn a_lake_s_room_is_never_given_up() {
    // the lake's outline is 6 m beyond the road's line and the road needs 5.5 m of it (half the road, its verge and the
    // lake's margin): the road may come 0.4 m closer to the water and not a centimetre more, so it cannot give the track its
    // 7.1 m and the track's shortfall is what is left to report. Before the ruling it ran to within 0.1 m of the water.
    let lake = lake_at(8.0);
    let members = vec![rail(), road()];
    let s = solve(&members, std::slice::from_ref(&lake), None, Params::FIRST).unwrap();
    let distance = min_distance(&s.lines[1], &lake.outline);
    assert!(
        distance >= 5.5,
        "the road is {distance} m from the water, not the 5.5 m it needs of it"
    );
    assert!(
        s.moved_m[1] > 0.3,
        "the road did not use the room the lake leaves it: {}",
        s.moved_m[1]
    );
    // the rest of the track's room is reported, not made: the lake is not moved and the road may not be pushed into it
    let short = s
        .left
        .iter()
        .find(|run| run.a == 0 && run.b == 1)
        .unwrap_or_else(|| panic!("the track's shortfall is not reported: {:?}", s.left));
    assert!(short.short_m > 5.0, "{short:?}");
}

#[test]
fn a_road_dead_ending_beside_the_end_of_a_track_gets_no_rows() {
    // a road ends 4 m from the track, just past its last point and at an angle: every foot of the pair is an end of one of
    // the two lines, so no room row can be posed and the room there is left to the nodes and to the findings
    let members = vec![
        rail(),
        Member::road("stub", vec![(398.0, 30.0), (400.5, 4.0)], NONE, 6.0, 12.0),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert_eq!(s.lines[1], members[1].line);
    assert_eq!(s.moved_m, vec![0.0, 0.0]);
    assert_ne!(s.left, Vec::new());
}

#[test]
fn a_platform_is_read_where_the_foot_is_and_not_at_the_nearest_sample() {
    // the track is sampled every 4 m from 0 and the road from 50, so every foot of a track sample on the road falls 2 m from a
    // road sample; the road's halt is 1 m long and covers that foot alone. A row that read the road at its nearest sample
    // would not see the halt, and would give the track 1 m less room than the road's own platform takes
    let mut road = road();
    for side in [Side::Left, Side::Right] {
        road.extras.push(Extra {
            from_m: 1.5,
            to_m: 2.5,
            side,
            half_m: 1.0,
        });
    }
    let s = solve(&[rail(), road], &[], None, Params::FIRST).unwrap();
    // half the road (3.0), half the track (2.5), the clearance between them (3.5) and the halt (1.0): the road's line has to
    // reach 10.0 m, so it gives 8.1 m and not the 7.1 m the narrow road alone asks for
    assert!(
        s.moved_m[1] >= 8.0,
        "the road moved {} m, not the 8.1 m its halt asks for",
        s.moved_m[1]
    );
}

#[test]
fn a_track_between_two_roads_gives_each_of_them_its_room() {
    // a held track with a road 2 m north and another 2 m south: every sample of the track has a row to each of them. A sample
    // that had its row to one partner and none to the other left the second road where it was
    for roads_first in [false, true] {
        let north = Member::road("north", across(50.0, 350.0, 2.0), NONE, 6.0, 12.0);
        let south = Member::road("south", across(50.0, 350.0, -2.0), NONE, 6.0, 12.0);
        let members = if roads_first {
            vec![north, south, rail()]
        } else {
            vec![rail(), north, south]
        };
        let (n, s_at) = if roads_first { (0, 1) } else { (1, 2) };
        let s = solve(&members, &[], None, Params::FIRST).unwrap();
        let north_y = y_at(&s.lines[n], 200.0);
        let south_y = y_at(&s.lines[s_at], 200.0);
        assert!(north_y >= 9.0, "the north road is at {north_y} m");
        assert!(south_y <= -9.0, "the south road is at {south_y} m");
        assert!(s.left.is_empty(), "{:?}", s.left);
    }
}

/// A river area 40 m wide (x 180 to 220) with a 2 m margin, crossed obliquely by a road from (0, 0) to (400, 60), which is
/// held 25 m either side of the part inside the outline: a bridge.
fn bridge_over_a_river() -> (Member, Obstacle) {
    let river = Obstacle {
        id: "river".to_owned(),
        outline: vec![
            (180.0, -200.0),
            (220.0, -200.0),
            (220.0, 200.0),
            (180.0, 200.0),
            (180.0, -200.0),
        ],
        margin_m: 2.0,
    };
    let mut road = Member::road("road", vec![(0.0, 0.0), (400.0, 60.0)], NONE, 6.0, 12.0);
    let length = 400.0_f64.hypot(60.0);
    let (enter, leave) = (180.0 / 400.0 * length, 220.0 / 400.0 * length);
    road.holds.push(Hold {
        from_m: enter - 25.0,
        to_m: leave + 25.0,
        cause: Cause::Bridge,
        by: "bridge".to_owned(),
    });
    (road, river)
}

#[test]
fn a_held_bridge_is_not_inside_the_river_it_crosses() {
    let (road, river) = bridge_over_a_river();
    let members = vec![road];
    let obstacles = vec![river];
    let s = solve(&members, &obstacles, None, Params::FIRST).unwrap();
    assert_eq!(s.moved_m, vec![0.0]);
    assert!(s.left.is_empty(), "{:?}", s.left);
    let runs = naves_core::corridor::conflicts(&members, &obstacles, None);
    assert!(
        runs.iter().all(|run| run.b != 1),
        "the bridge is reported against the river: {runs:?}"
    );
}

#[test]
fn a_road_deep_inside_a_big_lake_is_reported() {
    // 100 m from the nearest shore of a 2 km lake: further than any member's reach, and still in the water
    let lake = Obstacle {
        id: "lake".to_owned(),
        outline: vec![
            (0.0, 0.0),
            (2000.0, 0.0),
            (2000.0, 2000.0),
            (0.0, 2000.0),
            (0.0, 0.0),
        ],
        margin_m: 1.0,
    };
    let members = vec![Member::road(
        "road",
        across(500.0, 1500.0, 100.0),
        NONE,
        6.0,
        12.0,
    )];
    let runs = naves_core::corridor::conflicts(&members, &[lake], None);
    assert!(
        runs.iter().any(|run| run.a == 0 && run.b == 1),
        "a road inside the lake is not reported: {runs:?}"
    );
}

#[test]
fn the_same_input_gives_the_same_bits() {
    let members = vec![rail(), road()];
    let first = solve(&members, &[], None, Params::SECOND).unwrap();
    let second = solve(&members, &[], None, Params::SECOND).unwrap();
    assert_eq!(bits(&first), bits(&second));
    // the solve reads no map and starts no thread of its own, so the same group is the same group however often it runs
    assert_eq!(
        bits(&first),
        bits(&solve(&members, &[], None, Params::SECOND).unwrap())
    );
}

// --- the nodes of a group (spec 5.4) --------------------------------------------------------------------------------

use naves_core::roadnet::ROUNDABOUT_KEEP_M;

/// How far apart two points are, in metres.
fn apart(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The length of `line`, in metres.
fn length_of(line: &[(f64, f64)]) -> f64 {
    line.windows(2)
        .map(|w| match w {
            [a, b] => apart(*a, *b),
            _ => 0.0,
        })
        .sum()
}

/// The heading of the first segment of `line`, in degrees.
fn heading_from_start(line: &[(f64, f64)]) -> f64 {
    match line {
        [a, b, ..] => (b.1 - a.1).atan2(b.0 - a.0).to_degrees(),
        _ => f64::NAN,
    }
}

/// The heading of the last segment of `line`, in degrees.
fn heading_into_end(line: &[(f64, f64)]) -> f64 {
    let n = line.len();
    match (line.get(n.wrapping_sub(2)), line.get(n.wrapping_sub(1))) {
        (Some(a), Some(b)) => (b.1 - a.1).atan2(b.0 - a.0).to_degrees(),
        _ => f64::NAN,
    }
}

/// How far a heading turned, in degrees, whatever the full turn it took.
fn turned(before: f64, after: f64) -> f64 {
    ((after - before + 180.0).rem_euclid(360.0) - 180.0).abs()
}

/// The heading of the last `along` metres of `line`, in degrees, read from its end: the direction from that end to the point
/// that far back along the line. `NaN` where the line has no length there.
fn heading_over_end(line: &[(f64, f64)], along: f64) -> f64 {
    let Some(&end) = line.last() else {
        return f64::NAN;
    };
    let mut walked = 0.0;
    for w in line.windows(2).rev() {
        let [a, b] = w else {
            continue;
        };
        let step = apart(*a, *b);
        if walked + step >= along && step > 0.0 {
            let back = (along - walked) / step;
            let reach = (b.0 + back * (a.0 - b.0), b.1 + back * (a.1 - b.1));
            return (reach.1 - end.1).atan2(reach.0 - end.0).to_degrees();
        }
        walked += step;
    }
    let Some(&start) = line.first() else {
        return f64::NAN;
    };
    (start.1 - end.1).atan2(start.0 - end.0).to_degrees()
}

/// The tightest bend of a ring of points, in metres: the smallest circle through three of its points in a row, the ends
/// being the same place.
fn ring_radius(line: &[(f64, f64)]) -> f64 {
    let mut ring: Vec<(f64, f64)> = Vec::new();
    for p in line {
        if ring.last().is_none_or(|last| apart(*last, *p) > 1e-9) {
            ring.push(*p);
        }
    }
    while ring.len() > 1 {
        let (Some(first), Some(last)) = (ring.first(), ring.last()) else {
            break;
        };
        if apart(*first, *last) > 1e-9 {
            break;
        }
        ring.pop();
    }
    let n = ring.len();
    if n < 3 {
        return f64::INFINITY;
    }
    // three copies of the ring, so that every one of its points has a point on each side of it
    let mut round: Vec<(f64, f64)> = Vec::with_capacity(3 * n);
    for _ in 0..3 {
        round.extend_from_slice(&ring);
    }
    round
        .windows(3)
        .skip(n - 1)
        .take(n)
        .map(|w| match w {
            [a, b, c] => naves_core::smooth::radius_at(*a, *b, *c),
            _ => f64::INFINITY,
        })
        .fold(f64::INFINITY, f64::min)
}

/// A turning loop of `radius` m around `centre` whose points turn `turn` metres of arc apart, and whose first and last
/// point are its own node: the southern point of the loop.
fn turning_loop(centre: (f64, f64), radius: f64, turn: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut angle = 0.0;
    while angle < std::f64::consts::TAU - 1e-9 {
        out.push((
            centre.0 + radius * angle.sin(),
            centre.1 - radius * angle.cos(),
        ));
        angle += turn;
    }
    if let Some(&start) = out.first() {
        out.push(start);
    }
    out
}

#[test]
fn a_junction_beside_a_track_moves_with_all_its_arms() {
    // four arms of one junction 3 m from the track: two run along it and two leave them at twenty degrees, so every arm has to
    // come away with the node and every arm keeps the angle it had there
    let junction = 7;
    let fan = 3.0 + 100.0 * 20.0_f64.to_radians().tan();
    let members = vec![
        rail(),
        Member::road(
            "west",
            vec![(100.0, 3.0), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
        Member::road(
            "east",
            vec![(200.0, 3.0), (300.0, 3.0)],
            [junction, NO_NODE],
            6.0,
            12.0,
        ),
        Member::road(
            "north_west",
            vec![(100.0, fan), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
        Member::road(
            "north_east",
            vec![(300.0, fan), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let node = *s
        .nodes
        .get(&junction)
        .expect("a junction beside the track moves");
    let away = min_distance(&[node], &members[0].line);
    assert!(away >= 9.0, "the junction is {away} m from the track");
    for (index, member) in members.iter().enumerate().skip(1) {
        let line = &s.lines[index];
        let (end, before, after) = if member.nodes[1] == junction {
            (
                line[line.len() - 1],
                heading_into_end(&member.line),
                heading_into_end(line),
            )
        } else {
            (
                line[0],
                heading_from_start(&member.line),
                heading_from_start(line),
            )
        };
        assert_eq!(end, node, "{} does not end at the junction", member.id);
        assert!(
            turned(before, after) < 5.0,
            "{} turned {} degrees at the junction",
            member.id,
            turned(before, after)
        );
    }
}

#[test]
fn an_arm_at_twenty_degrees_keeps_the_heading_of_its_first_metres() {
    // the first PLAN_JUNCTION_STRAIGHT_M of every arm translates with its node: an arm that leaves the track at twenty degrees
    // does not rotate towards it, and the angle at the junction is the one that fitted a T piece
    let junction = 9;
    let fan = 3.0 + 100.0 * 20.0_f64.to_radians().tan();
    let members = vec![
        rail(),
        Member::road(
            "west",
            vec![(100.0, 3.0), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
        Member::road(
            "east",
            vec![(200.0, 3.0), (300.0, 3.0)],
            [junction, NO_NODE],
            6.0,
            12.0,
        ),
        Member::road(
            "leaving",
            vec![(100.0, fan), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let node = *s.nodes.get(&junction).expect("the junction moves");
    let arm = &s.lines[3];
    assert_eq!(
        arm[arm.len() - 1],
        node,
        "the arm does not end at the junction"
    );
    let straight = naves_core::reroute::PLAN_JUNCTION_STRAIGHT_M;
    let (before, after) = (
        heading_over_end(&members[3].line, straight),
        heading_over_end(arm, straight),
    );
    assert!(
        turned(before, after) < 1.0,
        "the arm's first {straight} m turned {} degrees: {before} to {after}",
        turned(before, after)
    );
}

#[test]
fn a_t_junction_s_side_road_just_gets_shorter_or_longer() {
    // a through road beside the track with a side road coming down to it: the node moves with the through road, and the
    // side road only gets shorter — its far end stays where it was and its heading does not change
    let junction = 11;
    let members = vec![
        rail(),
        Member::road(
            "west",
            vec![(100.0, 3.0), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
        Member::road(
            "east",
            vec![(200.0, 3.0), (300.0, 3.0)],
            [junction, NO_NODE],
            6.0,
            12.0,
        ),
        Member::road(
            "side",
            vec![(200.0, 60.0), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let node = *s.nodes.get(&junction).expect("the junction moves");
    assert!(min_distance(&[node], &members[0].line) >= 9.0);
    let side = &s.lines[3];
    assert_eq!(
        side[side.len() - 1],
        node,
        "the side road does not end at the junction"
    );
    assert_eq!(side[0], (200.0, 60.0), "the side road's far end moved");
    let (before, after) = (length_of(&members[3].line), length_of(side));
    assert!(
        before - after > 3.0,
        "the side road went from {before:.1} m to {after:.1} m"
    );
    assert!(
        turned(heading_into_end(&members[3].line), heading_into_end(side)) < 1.0,
        "the side road's heading changed"
    );
}

#[test]
fn a_node_shared_by_a_road_and_a_stream_does_not_move() {
    // two roads at one node move it; a road and a stream at another leave it where it is: a stream belongs to a different
    // kind, and its node is a ford whose banks stay as they were drawn
    let road_node = 21;
    let water_node = 22;
    let members = vec![
        rail(),
        Member::road(
            "a_west",
            vec![(40.0, 3.0), (100.0, 3.0)],
            [NO_NODE, road_node],
            6.0,
            12.0,
        ),
        Member::road(
            "between",
            vec![(100.0, 3.0), (200.0, 3.0)],
            [road_node, water_node],
            6.0,
            12.0,
        ),
        Member::road(
            "b_east",
            vec![(200.0, 3.0), (260.0, 3.0)],
            [water_node, NO_NODE],
            6.0,
            12.0,
        ),
        Member::water(
            "stream",
            vec![(200.0, 3.0), (200.0, 60.0)],
            [water_node, NO_NODE],
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        s.nodes.contains_key(&road_node),
        "two roads at a node move it"
    );
    assert!(
        !s.nodes.contains_key(&water_node),
        "a road and a stream share a node that stays"
    );
    let between = &s.lines[2];
    assert_eq!(
        between[between.len() - 1],
        (200.0, 3.0),
        "the road moved off the stream's node"
    );
    assert_eq!(s.lines[3][0], (200.0, 3.0), "the road's arm moved");
    assert_eq!(s.lines[4][0], (200.0, 3.0), "the stream moved off the ford");
    assert!(
        s.moved_m[2] > 1.0,
        "the road beside the track moved {} m",
        s.moved_m[2]
    );
}

#[test]
fn a_node_with_a_held_arm_does_not_move() {
    // one arm of the node lies on a bridge: the node stays, and the other arm's end stays with it
    let held_node = 31;
    let free_node = 32;
    let mut bridge = Member::road(
        "bridge",
        vec![(40.0, 3.0), (100.0, 3.0)],
        [NO_NODE, held_node],
        6.0,
        12.0,
    );
    bridge.holds.push(Hold {
        from_m: 50.0,
        to_m: 60.0,
        cause: Cause::Bridge,
        by: "bridge".to_owned(),
    });
    let members = vec![
        rail(),
        bridge,
        Member::road(
            "east",
            vec![(100.0, 3.0), (200.0, 3.0)],
            [held_node, free_node],
            6.0,
            12.0,
        ),
        Member::road(
            "past",
            vec![(200.0, 3.0), (260.0, 3.0)],
            [free_node, NO_NODE],
            6.0,
            12.0,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        s.nodes.contains_key(&free_node),
        "two roads at a node move it"
    );
    assert!(
        !s.nodes.contains_key(&held_node),
        "a node with a held arm stays"
    );
    assert_eq!(
        s.lines[2][0],
        (100.0, 3.0),
        "the arm of a held node moved off it"
    );
}

#[test]
fn a_road_runs_on_through_a_node_that_does_not_move() {
    // the road beside the track has a junction in its middle with a side road that is held: the junction stays, and both
    // halves of the road move off the track beside it. They leave it as one line, not as the two sides of a V
    let junction = 33;
    let mut side = Member::road(
        "side",
        vec![(200.0, 1.5), (200.0, 60.0)],
        [junction, NO_NODE],
        12.0,
        12.0,
    );
    side.holds.push(Hold {
        from_m: 0.0,
        to_m: 57.0,
        cause: Cause::Lot,
        by: "lot".to_owned(),
    });
    let members = vec![
        rail(),
        Member::road(
            "west",
            vec![(100.0, 1.5), (200.0, 1.5)],
            [NO_NODE, junction],
            12.0,
            12.0,
        ),
        Member::road(
            "east",
            vec![(200.0, 1.5), (300.0, 1.5)],
            [junction, NO_NODE],
            12.0,
            12.0,
        ),
        side,
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        !s.nodes.contains_key(&junction),
        "a node with a held arm stays"
    );
    for (line, moved) in [(1, "west"), (2, "east")] {
        assert!(s.moved_m[line] > 5.0, "{moved} moved {} m", s.moved_m[line]);
    }
    // the samples lie 4 m apart, and a bend of 12 m turns by 19 degrees over that
    let kink = turned(
        heading_into_end(&s.lines[1]),
        heading_from_start(&s.lines[2]),
    );
    assert!(kink <= 20.0, "the road kinks by {kink} degrees at the node");
}

#[test]
fn two_stretches_joined_at_a_degree_two_node_move_as_one_line() {
    let joint = 41;
    let members = vec![
        rail(),
        Member::road(
            "first",
            vec![(100.0, 3.0), (200.0, 3.0)],
            [NO_NODE, joint],
            6.0,
            12.0,
        ),
        Member::road(
            "second",
            vec![(200.0, 3.0), (300.0, 3.0)],
            [joint, NO_NODE],
            6.0,
            12.0,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let node = *s
        .nodes
        .get(&joint)
        .expect("a degree two node moves with both its stretches");
    assert_eq!(s.lines[1][s.lines[1].len() - 1], node);
    assert_eq!(s.lines[2][0], node);
    // no kink at the node: the heading into the first stretch is the heading out of the second, as it was before the move
    let before = turned(
        heading_into_end(&members[1].line),
        heading_from_start(&members[2].line),
    );
    let after = turned(
        heading_into_end(&s.lines[1]),
        heading_from_start(&s.lines[2]),
    );
    assert!(
        after <= before + 1.0,
        "the node kinks by {} degrees",
        after - before
    );
}

#[test]
fn a_turning_loop_keeps_its_node_and_its_radius() {
    // one stretch that starts and ends at its own node: a loop of 15 m whose edge is 4 m from the track (its centre line 7 m
    // from it), kept on its family's tightest arc, which is above the roundabout floor
    let arc = 12.0_f64.max(ROUNDABOUT_KEEP_M);
    let node_id = 51;
    let drawn = turning_loop((200.0, 22.0), 15.0, std::f64::consts::TAU / 24.0);
    let members = vec![
        rail(),
        Member::road("loop", drawn.clone(), [node_id, node_id], 6.0, arc),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let node = *s
        .nodes
        .get(&node_id)
        .expect("a turning loop's node moves with it");
    let ring = &s.lines[1];
    assert_eq!(ring[0], node, "the loop does not start at its node");
    assert_eq!(
        ring[ring.len() - 1],
        node,
        "the loop does not end at its node"
    );
    // the terms it was kept on: the roundabout floor and its family's arc, which the loop moves as one piece with its node
    let radius = ring_radius(ring);
    assert!(
        radius >= ROUNDABOUT_KEEP_M,
        "the loop came out at a radius of {radius} m"
    );
    assert!(
        radius >= arc,
        "the loop came out at a radius of {radius} m, below the {arc} m it was kept on"
    );
    // the radius is a ring's, not a rigid translation's: a sample offsets along its own normal, and a ring's normals turn with
    // it, so a piece of the ring moves by the projection of the node's move on each — the radius shifts by a fraction of the
    // move rather than by none. What the plan names is the terms it was kept on, and those it meets.
    let away = min_distance(ring, &members[0].line);
    assert!(away >= 9.0, "the loop is {away} m from the track");

    // a loop that was already tighter than its arc keeps the radius it had: `collapse_small_rings` has already decided about
    // it, and this step is not the one to tighten it further
    let tight = turning_loop((200.0, 16.6), 8.0, std::f64::consts::TAU / 24.0);
    let members = vec![
        rail(),
        Member::road("loop", tight.clone(), [node_id, node_id], 6.0, arc),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        s.nodes.contains_key(&node_id),
        "the tight loop's node moves"
    );
    let radius = ring_radius(&s.lines[1]);
    let was = ring_radius(&tight);
    assert!(
        radius >= was - 0.5,
        "a loop drawn at {was} m came out at {radius} m"
    );
}

#[test]
fn a_turning_loop_at_a_fixed_node_stays_where_it_was() {
    // the loop's node is shared with a stream, so it does not move: the loop is no rigid piece then, its ends stay with the
    // node, and the group is still solvable
    let node_id = 71;
    let drawn = turning_loop((200.0, 22.0), 15.0, std::f64::consts::TAU / 24.0);
    let members = vec![
        rail(),
        Member::road("loop", drawn.clone(), [node_id, node_id], 6.0, 12.0),
        Member::water(
            "stream",
            vec![(200.0, 7.0), (200.0, 60.0)],
            [node_id, NO_NODE],
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        !s.nodes.contains_key(&node_id),
        "a node shared by a loop and a stream stays"
    );
    assert_eq!(s.lines[1][0], (200.0, 7.0), "the loop's start moved");
    assert_eq!(
        s.lines[1][s.lines[1].len() - 1],
        (200.0, 7.0),
        "the loop's end moved"
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 32,
        rng_seed: RngSeed::Fixed(0x6e61_7665_735f_3064),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/corridor-solve.txt",
        ))),
        ..ProptestConfig::default()
    })]

    // two lines that run along each other, which is the corridor's own case: every one of them has a neighbour pair
    #[test]
    fn members_never_swap_sides_and_stay_finite(
        gap in 0.5_f64..6.0,
        on_the_left in any::<bool>(),
        length in 60.0_f64..200.0,
        bend in -0.15_f64..0.15,
    ) {
        let surface = |p: (f64, f64)| 100.0 + (p.0 * 0.5).sin() * 3.0;
        let offset = if on_the_left { gap } else { -gap };
        let base = vec![(0.0, 0.0), (length * 0.5, length * bend), (length, 0.0)];
        let beside: Vec<(f64, f64)> = base.iter().map(|p| (p.0, p.1 + offset)).collect();
        let members = vec![
            Member::road("road", base, NONE, 6.0, 12.0),
            Member::rail("rail", beside, NONE, 5.0, 115.0),
        ];
        let pairs = neighbours(&members);
        prop_assert!(!pairs.is_empty(), "the two are neighbours by construction");
        let sides: Vec<(usize, usize, i32)> = pairs
            .iter()
            .map(|&(a, _, b, _)| (a, b, side_of(&members[a].line, &members[b].line)))
            .collect();
        let before = crossings(&members);
        let solution = solve(&members, &[], Some(&Ground(&surface)), Params::SECOND).unwrap();
        prop_assert_eq!(solution.lines.len(), members.len());
        for (moved, member) in solution.moved_m.iter().zip(&members) {
            prop_assert!(moved.is_finite(), "a member moved {moved} m");
            prop_assert!(*moved <= member.max_move_m + 1e-6, "a member moved {moved} m");
        }
        for line in &solution.lines {
            for p in line {
                prop_assert!(p.0.is_finite() && p.1.is_finite(), "a point is {p:?}");
            }
        }
        let moved: Vec<Member> = members
            .iter()
            .zip(&solution.lines)
            .map(|(member, line)| Member {
                line: line.clone(),
                ..member.clone()
            })
            .collect();
        // no crossing appeared or disappeared, and no member came out on the other side of another
        prop_assert_eq!(crossings(&moved), before);
        for (a, b, side) in sides {
            let after = side_of(&moved[a].line, &moved[b].line);
            prop_assert_eq!(after, side, "{} and {} came out on the other side", a, b);
        }
    }
}

/// The side road of a T whose through road runs along the track: from its far end down to the junction `at`, leaning `angle`
/// degrees to the through road.
fn leaning_side(at: (f64, f64), angle: f64, junction: i64) -> Member {
    let lean = angle.to_radians();
    let far = (at.0 + 60.0 * lean.cos() / lean.sin(), at.1 + 60.0);
    Member::road("side", vec![far, at], [NO_NODE, junction], 6.0, 12.0)
}

/// The T of the brief with its side road at `angle` degrees: the group, and its node.
fn t_at(angle: f64) -> (Vec<Member>, i64) {
    let junction = 11;
    let members = vec![
        rail(),
        Member::road(
            "west",
            vec![(100.0, 3.0), (200.0, 3.0)],
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
        Member::road(
            "east",
            vec![(200.0, 3.0), (300.0, 3.0)],
            [junction, NO_NODE],
            6.0,
            12.0,
        ),
        leaning_side((200.0, 3.0), angle, junction),
    ];
    (members, junction)
}

/// The furthest a point of `line` is from `drawn`, in metres.
fn largest_offset(line: &[(f64, f64)], drawn: &[(f64, f64)]) -> f64 {
    line.iter()
        .filter_map(|p| nearest_on(drawn, *p))
        .map(|(_, d)| d)
        .fold(0.0, f64::max)
}

#[test]
fn a_t_junction_off_ninety_degrees_keeps_its_node_on_the_through_road() {
    for angle in [85.0, 75.0, 70.0, 60.0] {
        let (members, junction) = t_at(angle);
        let s = solve(&members, &[], None, Params::FIRST).unwrap();
        let node = *s.nodes.get(&junction).expect("the junction moves");
        let step = apart(node, (200.0, 3.0));
        assert!(
            (node.0 - 200.0).abs() < 0.5,
            "at {angle} degrees the node slid {:.2} m along the through road",
            node.0 - 200.0
        );
        let side = &s.lines[3];
        assert_eq!(side[side.len() - 1], node, "at {angle} the side road's end");
        // the side road's own share of the move: the node's displacement seen across it, and nothing more
        let share = step * (angle.to_radians().cos()).abs() + 0.3;
        let off = largest_offset(side, &members[3].line);
        assert!(
            off < share,
            "at {angle} degrees the side road is {off:.2} m off its line, its share is {share:.2} m"
        );
        assert!(s.left.is_empty(), "at {angle} degrees: {:?}", s.left);
        let turn = turned(
            heading_over_end(&members[3].line, 6.25),
            heading_over_end(side, 6.25),
        );
        assert!(
            turn < 1.0,
            "at {angle} degrees the first 6.25 m turned {turn:.2}"
        );
    }
}

#[test]
fn a_turning_loop_moves_as_its_drawn_line_plus_the_nodes_displacement() {
    // loops whose vertices are more than a step apart, and one at its arc, each with its edge 4 m from the track
    for (radius, spacing) in [(20.0, 5.0), (25.0, 5.0), (12.0, 4.5)] {
        let node_id = 51;
        let drawn = turning_loop((200.0, 7.0 + radius), radius, spacing / radius);
        let members = vec![
            rail(),
            Member::road("loop", drawn.clone(), [node_id, node_id], 6.0, 12.0),
        ];
        let s = solve(&members, &[], None, Params::FIRST).unwrap();
        let node = *s
            .nodes
            .get(&node_id)
            .unwrap_or_else(|| panic!("the node of the {radius} m loop did not move"));
        let d = (node.0 - drawn[0].0, node.1 - drawn[0].1);
        let ring = &s.lines[1];
        for p in &drawn {
            let want = (p.0 + d.0, p.1 + d.1);
            assert!(
                ring.iter().any(|q| apart(*q, want) < 1e-9),
                "the {radius} m loop lost the point {want:?}"
            );
        }
        let moved_drawn: Vec<(f64, f64)> = drawn.iter().map(|p| (p.0 + d.0, p.1 + d.1)).collect();
        assert!(
            largest_offset(ring, &moved_drawn) < 1e-9,
            "the {radius} m loop has a point off its drawn line"
        );
        let (was, is) = (ring_radius(&drawn), ring_radius(&moved_drawn));
        // the simplified ring keeps the drawn vertices and only points on the chords between them, so its radius is the
        // drawn ring's, to the bit, whenever the vertices are the drawn ones moved by one displacement
        assert!(
            (was - is).abs() < 1e-9,
            "the {radius} m loop went from {was} m to {is} m"
        );
        let away = min_distance(ring, &members[0].line);
        assert!(
            away >= 9.0,
            "the {radius} m loop is {away} m from the track"
        );
        assert!(s.left.is_empty(), "the {radius} m loop: {:?}", s.left);
    }
}

#[test]
fn a_loop_whose_node_is_fixed_is_reported_and_not_bent() {
    let node_id = 71;
    let drawn = turning_loop((200.0, 27.0), 20.0, 5.0 / 20.0);
    let members = vec![
        rail(),
        Member::road("loop", drawn.clone(), [node_id, node_id], 6.0, 12.0),
        Member::water(
            "stream",
            vec![(200.0, 7.0), (200.0, 60.0)],
            [node_id, NO_NODE],
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(!s.nodes.contains_key(&node_id));
    assert_eq!(s.lines[1][0], (200.0, 7.0));
    assert!(
        !s.left.is_empty(),
        "the room the fixed loop lacks is reported"
    );
}

#[test]
fn a_short_arm_between_a_fixed_node_and_a_free_one_fixes_the_free_node() {
    // a three metre link from a bridge's node to a junction beside the track: no dogleg, and the junction stays
    let held_node = 81;
    let free_node = 82;
    let mut bridge = Member::road(
        "bridge",
        vec![(40.0, 3.0), (100.0, 3.0)],
        [NO_NODE, held_node],
        6.0,
        12.0,
    );
    bridge.holds.push(Hold {
        from_m: 50.0,
        to_m: 60.0,
        cause: Cause::Bridge,
        by: "bridge".to_owned(),
    });
    let members = vec![
        rail(),
        bridge,
        Member::road(
            "link",
            vec![(100.0, 3.0), (103.0, 3.0)],
            [held_node, free_node],
            6.0,
            12.0,
        ),
        Member::road(
            "east",
            vec![(103.0, 3.0), (200.0, 3.0)],
            [free_node, NO_NODE],
            6.0,
            12.0,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        !s.nodes.contains_key(&free_node),
        "a junction one short link from a held node stays"
    );
    assert_eq!(
        s.lines[2],
        vec![(100.0, 3.0), (103.0, 3.0)],
        "the link bent"
    );
}

/// The tightest bend of an open line, in metres, over its vertices.
fn tightest_vertex(line: &[(f64, f64)]) -> f64 {
    line.windows(3)
        .map(|w| match w {
            [a, b, c] => naves_core::smooth::radius_at(*a, *b, *c),
            _ => f64::INFINITY,
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_t_junction_s_side_road_bends_no_tighter_than_its_arc_past_the_stretch() {
    for angle in [20.0, 45.0, 60.0, 70.0, 80.0, 85.0, 89.0] {
        let (members, junction) = t_at(angle);
        let s = solve(&members, &[], None, Params::FIRST).unwrap();
        assert!(
            s.nodes.contains_key(&junction),
            "at {angle} the junction stays"
        );
        let side = &s.lines[3];
        let radius = tightest_vertex(side);
        let drawn = tightest_vertex(&members[3].line);
        // the rows are linearised and the line is simplified to 5 cm: a vertex may come out a few per cent, here up to ten, under the arc
        assert!(
            radius >= 0.9 * members[3].min_radius_m.min(drawn),
            "at {angle} degrees the side road bends at a radius of {radius:.2} m: {side:?}"
        );
    }
}

#[test]
fn a_pinned_end_beside_the_track_buys_no_bulge_and_the_shortfall_is_reported() {
    // a road 3 m from the track with only its last two metres held: it moves off the track as far as the room needs and no
    // further, and the room the pin takes is reported in `left` instead of being bought with a hump
    let mut road = Member::road("road", across(50.0, 350.0, 3.0), NONE, 6.0, 12.0);
    road.holds.push(Hold {
        from_m: 298.0,
        to_m: 300.0,
        cause: Cause::Bridge,
        by: "bridge".to_owned(),
    });
    let members = vec![rail(), road];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let highest = s.lines[1].iter().map(|p| p.1).fold(f64::MIN, f64::max);
    assert!(highest < 10.0, "the road rose to {highest:.1} m");
    assert!(!s.left.is_empty(), "the room the pin takes is not reported");
}

#[test]
fn a_junction_moves_no_further_than_its_limit_in_any_direction() {
    // a junction in the corner between two tracks has to go away from both: north-east. Its limit is the length of the move,
    // not each of its axes (a box would let it go 1.41 times as far on the diagonal); here the limit is 5 m (task 16 B3d)
    let joint = 51;
    let limit = 5.0;
    let road = |id: &str, line: Vec<(f64, f64)>, nodes: [i64; 2]| {
        let mut member = Member::road(id, line, nodes, 6.0, 12.0);
        member.max_move_m = limit;
        member
    };
    let members = vec![
        Member::rail("south", across(-200.0, 300.0, 0.0), NONE, 5.0, 115.0),
        Member::rail("west", vec![(0.0, 12.0), (0.0, 300.0)], NONE, 5.0, 115.0),
        road(
            "a",
            vec![(3.0, 3.0), (60.0, 3.0), (200.0, 140.0)],
            [joint, NO_NODE],
        ),
        road(
            "b",
            vec![(3.0, 3.0), (3.0, 60.0), (140.0, 200.0)],
            [joint, NO_NODE],
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let node = *s.nodes.get(&joint).expect("the junction moves");
    let moved = (node.0 - 3.0).hypot(node.1 - 3.0);
    assert!(
        moved > 1.0,
        "the junction should move for this test: {node:?}"
    );
    assert!(
        moved <= limit + 1e-6,
        "the junction moved {moved:.2} m ({node:?}), more than its limit of {limit} m"
    );
}

#[test]
fn a_node_thirty_metres_from_a_held_one_goes_no_further_than_the_room_needs() {
    let held_node = 91;
    let free_node = 92;
    let mut bridge = Member::road(
        "bridge",
        vec![(40.0, 3.0), (100.0, 3.0)],
        [NO_NODE, held_node],
        6.0,
        12.0,
    );
    bridge.holds.push(Hold {
        from_m: 50.0,
        to_m: 60.0,
        cause: Cause::Bridge,
        by: "bridge".to_owned(),
    });
    let members = vec![
        rail(),
        bridge,
        Member::road(
            "arm",
            vec![(100.0, 3.0), (130.0, 3.0)],
            [held_node, free_node],
            6.0,
            12.0,
        ),
        Member::road(
            "east",
            vec![(130.0, 3.0), (250.0, 3.0)],
            [free_node, NO_NODE],
            6.0,
            12.0,
        ),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    if let Some(node) = s.nodes.get(&free_node) {
        assert!(node.1 < 12.0, "the junction went to {node:?}");
    }
    let highest = s
        .lines
        .iter()
        .flatten()
        .map(|p| p.1)
        .fold(f64::MIN, f64::max);
    assert!(highest < 12.0, "a line rose to {highest:.1} m");
}

// --- the cost of a move: weights and the ground (spec 4.4) ------------------------------------------------------------

/// A 6 m road from `x0` to `x1` at `y`, free and with no node of its own.
fn straight_road(x0: f64, x1: f64, y: f64) -> Member {
    Member::road("road", across(x0, x1, y), NONE, 6.0, 12.0)
}

/// A reach of a waterway of `class` from `x0` to `x1` at `y`, with the class's own channel: free, and with no node.
fn waterway(class: WaterClass, x0: f64, x1: f64, y: f64) -> Member {
    Member::water(
        "water",
        across(x0, x1, y),
        NONE,
        Channel::of(class, None),
        class,
    )
}

/// How far `moved` stands from `drawn` across the line at `x`, in metres: positive where it moved to its left.
fn shift_at(moved: &[(f64, f64)], drawn: &[(f64, f64)], x: f64) -> f64 {
    y_at(moved, x) - y_at(drawn, x)
}

#[test]
fn on_level_ground_a_stream_moves_half_as_far_as_a_six_metre_road() {
    // a stream 5 m from a 6 m road on the flat: the weights are 1 (the road's width / 6) to 2 (the stream's), and with no
    // slope in the ground the earth term adds nothing to either, so the moves split 2 : 1 and the stream takes half
    let road = straight_road(0.0, 300.0, 0.0);
    let stream = waterway(WaterClass::Stream, 0.0, 300.0, 5.0);
    let flat = |_: (f64, f64)| 100.0;
    let s = solve(
        &[road.clone(), stream.clone()],
        &[],
        Some(&Ground(&flat)),
        Params::FIRST,
    )
    .unwrap();
    let road_m = -shift_at(&s.lines[0], &road.line, 150.0);
    let stream_m = shift_at(&s.lines[1], &stream.line, 150.0);
    assert!(
        road_m > 0.5 && stream_m > 0.5,
        "the road moved {road_m} m and the stream {stream_m} m"
    );
    let ratio = stream_m / road_m;
    assert!(
        (ratio - 0.5).abs() <= 0.2 * 0.5,
        "the stream took {ratio} of the road's {road_m} m"
    );
}

#[test]
fn a_river_moves_an_eighth() {
    // a river 12 m from a 6 m road: weights 1 to 8, so the shortfall is given up an eighth to the river
    let road = straight_road(0.0, 300.0, 0.0);
    let river = waterway(WaterClass::River, 0.0, 300.0, 12.0);
    let flat = |_: (f64, f64)| 100.0;
    let s = solve(
        &[road.clone(), river.clone()],
        &[],
        Some(&Ground(&flat)),
        Params::FIRST,
    )
    .unwrap();
    let road_m = -shift_at(&s.lines[0], &road.line, 150.0);
    let river_m = shift_at(&s.lines[1], &river.line, 150.0);
    assert!(
        road_m > 0.5 && river_m > 0.05,
        "the road moved {road_m} m and the river {river_m} m"
    );
    let ratio = river_m / road_m;
    assert!(
        (ratio - 0.125).abs() <= 0.2 * 0.125,
        "the river took {ratio} of the road's {road_m} m"
    );
}

#[test]
fn a_ditch_and_a_road_share_the_move() {
    // a ditch (a creek) 5 m from a 6 m road: both weigh 1, so on the flat they take half the shortfall each
    let road = straight_road(0.0, 300.0, 0.0);
    let ditch = waterway(WaterClass::Creek, 0.0, 300.0, 5.0);
    let flat = |_: (f64, f64)| 100.0;
    let s = solve(
        &[road.clone(), ditch.clone()],
        &[],
        Some(&Ground(&flat)),
        Params::FIRST,
    )
    .unwrap();
    let road_m = -shift_at(&s.lines[0], &road.line, 150.0);
    let ditch_m = shift_at(&s.lines[1], &ditch.line, 150.0);
    assert!(
        road_m > 0.5 && ditch_m > 0.5,
        "the road moved {road_m} m and the ditch {ditch_m} m"
    );
    let ratio = ditch_m / road_m;
    assert!(
        (ratio - 1.0).abs() <= 0.2,
        "the ditch took {ratio} of the road's {road_m} m"
    );
}

#[test]
fn a_stream_that_would_climb_stays_and_the_road_moves() {
    // the ground is flat under the road and rises 30 % beyond the stream, so every metre the stream gives way is a channel
    // dug into the slope while the road's move stays on the flat: the stream stays and the road makes the room
    let road = straight_road(0.0, 300.0, 0.0);
    let stream = waterway(WaterClass::Stream, 0.0, 300.0, 5.0);
    let valley = |p: (f64, f64)| if p.1 > 5.0 { 0.3 * (p.1 - 5.0) } else { 0.0 };
    let s = solve(
        &[road.clone(), stream.clone()],
        &[],
        Some(&Ground(&valley)),
        Params::FIRST,
    )
    .unwrap();
    let road_m = -shift_at(&s.lines[0], &road.line, 150.0);
    let stream_m = shift_at(&s.lines[1], &stream.line, 150.0);
    assert!(road_m > 1.0, "the road moved {road_m} m");
    assert!(
        stream_m < 0.1 * road_m,
        "the stream took {stream_m} m of the road's {road_m} m"
    );
    // and it stayed on its side: no swap, and nothing climbed into it
    assert!(stream_m > 0.0, "the stream went {stream_m} m the other way");
}

#[test]
fn a_road_is_not_pushed_up_a_rock_face_when_the_other_member_can_move() {
    // the ground climbs at 2.5:1 right off the road's north side and the stream beside it stands on the flat: the road's
    // move would be a cut into the rock, so the stream gives way and the road stays at its foot. A road's earth is the small
    // one (ROAD_EARTH), so the face has to be a face: at 2.5:1 the road weighs 1 + 6 × 6.25 = 38.5 against the stream's 2,
    // where a 10 % slope would leave it at 1.06 and it would barely notice
    let road = straight_road(0.0, 300.0, 0.0);
    let stream = waterway(WaterClass::Stream, 0.0, 300.0, -5.0);
    let rock = |p: (f64, f64)| if p.1 > 0.0 { 2.5 * p.1 } else { 0.0 };
    let s = solve(
        &[road.clone(), stream.clone()],
        &[],
        Some(&Ground(&rock)),
        Params::FIRST,
    )
    .unwrap();
    let road_m = shift_at(&s.lines[0], &road.line, 150.0);
    let stream_m = -shift_at(&s.lines[1], &stream.line, 150.0);
    assert!(stream_m > 1.0, "the stream moved {stream_m} m");
    assert!(
        road_m.abs() < 0.1 * stream_m,
        "the road climbed {road_m} m of the {stream_m} m the stream gave"
    );
}

#[test]
fn a_road_at_the_foot_of_a_slope_still_outweighs_the_river_on_the_flat() {
    // a 6 m road at the foot of a 30 % slope beside a river on the flat: the road's earth is the small one (ROAD_EARTH), so
    // it weighs 1 + 6 × 0.09 = 1.54 against the river's 8 and the river still gives way less than the road — with a
    // channel's earth on the road (EARTH for every kind) the road would weigh 11.8 and the river would move 1.5 × as far
    let road = straight_road(0.0, 300.0, 0.0);
    let river = waterway(WaterClass::River, 0.0, 300.0, -12.0);
    let slope = |p: (f64, f64)| if p.1 > 0.0 { 0.3 * p.1 } else { 0.0 };
    let s = solve(
        &[road.clone(), river.clone()],
        &[],
        Some(&Ground(&slope)),
        Params::FIRST,
    )
    .unwrap();
    // the road lies north of the river: it gives way further north, up its slope, and the river to the south
    let road_m = shift_at(&s.lines[0], &road.line, 150.0);
    let river_m = -shift_at(&s.lines[1], &river.line, 150.0);
    assert!(
        road_m > 1.0 && river_m > 0.0,
        "the road moved {road_m} m and the river {river_m} m"
    );
    assert!(
        river_m < road_m,
        "the river took {river_m} m of the road's {road_m} m"
    );
    let ratio = river_m / road_m;
    assert!(
        ratio < 0.5,
        "the river took {ratio} of the road's move: a road on a slope weighs 1.54, not 11.8"
    );
}

/// The junction of two collinear road stretches that end `corner_m` from the corner of a lake, on ground that rises `slope`
/// metres per metre to the north: the node's move as (the slide along its arm to the west, the move across the line to the
/// south), in metres, and the solution it came from.
///
/// # Errors
///
/// As [`solve`].
fn lake_corner(slope: f64, corner_m: f64) -> Result<(f64, f64, Solution), CorridorError> {
    let junction = 21;
    let lake = Obstacle {
        id: "lake".to_owned(),
        outline: vec![
            (203.0, 7.0),
            (400.0, 7.0),
            (400.0, 60.0),
            (203.0, 60.0),
            (203.0, 7.0),
        ],
        margin_m: 1.0,
    };
    let members = vec![
        Member::road(
            "west",
            across(100.0, 200.0, 6.0),
            [NO_NODE, junction],
            6.0,
            12.0,
        ),
        Member::road(
            "east",
            across(200.0, 200.0 + corner_m, 6.0),
            [junction, NO_NODE],
            6.0,
            12.0,
        ),
    ];
    let ground = move |p: (f64, f64)| if p.1 > 6.0 { slope * (p.1 - 6.0) } else { 0.0 };
    let s = solve(
        &members,
        std::slice::from_ref(&lake),
        Some(&Ground(&ground)),
        Params::FIRST,
    )?;
    let node = s.nodes.get(&junction).copied().unwrap_or((200.0, 6.0));
    Ok((200.0 - node.0, 6.0 - node.1, s))
}

#[test]
fn a_junction_on_a_hillside_slides_along_its_arm_and_not_across_it() {
    // two collinear stretches joined at a node 3.2 m from the corner of a lake: the junction has to come away, and on a
    // hillside the direction that digs nothing is along its arm. What moves with the node takes the earth of the move across
    // the line only, so the steeper the hill the more of the move goes along the arm and the less of it across
    let (mut slide, mut across, flat) = lake_corner(0.0, 1.0).unwrap();
    assert!(flat.left.is_empty(), "on the flat: {:?}", flat.left);
    assert!(
        slide > 3.0 && across > 1.0,
        "on the flat: {slide}, {across}"
    );
    for slope in [0.3, 0.6] {
        let (hill_slide, hill_across, s) = lake_corner(slope, 1.0).unwrap();
        assert!(s.left.is_empty(), "at {slope}: {:?}", s.left);
        assert!(
            hill_slide > slide,
            "at {slope} the junction slid {hill_slide} m along its arm, at the gentler ground {slide} m"
        );
        assert!(
            hill_across < across,
            "at {slope} the junction moved {hill_across} m across the line, at the gentler ground {across} m"
        );
        slide = hill_slide;
        across = hill_across;
    }
    // at 60 % the slide carries the move and the cut across is a fraction of the flat one
    assert!(slide > 3.4 && across < 0.6, "at 60 %: {slide}, {across}");
}

#[test]
fn a_hold_over_the_whole_line_keeps_every_point_of_it() {
    // a held way whose hold ends at the summed length of its points: the walk's own sum for the last sample can be a hair
    // longer than that, so a hold compared exactly would leave the end free
    // a line of many small segments, as a road of OpenStreetMap is drawn: the sum over its densified steps is a hair more
    // than its own length, which is what a hold compared exactly trips over
    let line: Vec<(f64, f64)> = vec![
        (50.0, 2.0),
        (53.233_927_296_407_735, 2.252_901_087_296_025),
        (55.956_832_816_103_486, 2.065_280_130_929_973),
        (60.512_486_691_808_22, 1.897_918_034_180_585),
        (64.703_464_554_646_44, 1.650_231_179_978_658_4),
        (66.941_869_234_511_37, 1.764_766_970_255_461_1),
        (71.663_469_127_238_51, 1.942_073_844_535_522_3),
        (74.920_057_808_745_68, 2.068_449_490_806_111),
        (78.732_795_314_228_78, 1.839_813_597_490_946),
        (83.910_313_240_318_74, 2.159_195_546_983_657),
        (86.886_699_283_207_35, 2.059_538_968_206_936_7),
        (90.987_485_298_453_15, 2.300_109_996_458_743),
    ];
    let mut road = Member::road("road", line, NONE, 6.0, 12.0);
    let length: f64 = road
        .line
        .windows(2)
        .map(|w| match w {
            [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum();
    road.holds.push(Hold {
        from_m: 0.0,
        to_m: length,
        cause: Cause::KeptByTag,
        by: "keep".to_owned(),
    });
    let before = road.line.clone();
    let s = solve(&[rail(), road], &[], None, Params::FIRST).unwrap();
    assert!(
        s.moved_m[1] <= 1e-9,
        "the held line moved by {} m",
        s.moved_m[1]
    );
    // the line comes back as it was drawn: every point of either line lies on the other, its ends included
    assert!(
        min_distance(&s.lines[1], &before) <= 1e-9,
        "{:?}",
        s.lines[1]
    );
    assert!(
        min_distance(&before, &s.lines[1]) <= 1e-9,
        "{:?}",
        s.lines[1]
    );
    // and what the line lacks is still reported: held means not moved, not room made
    assert_eq!(s.left.len(), 1, "{:?}", s.left);
}

/// The earthwork between two members (spec 6): the ties that bring their heights together where the slope between
/// them has no room, and the strips that shape the ground from one edge to the other.
mod earthwork {
    use naves_core::conform::{MAX_EARTHWORK_M, conform_areas};
    use naves_core::corridor::{
        BankExcess, BankTie, Cause, Channel, Hold, Member, Pt, TIE_SNAP_M, TieEnd, WaterClass,
        bank_ties, road_sided, slope_strips, snap_to, tie_conflict_message, water_bank_ties,
    };
    use naves_core::heightmap::Heightmap;
    use naves_core::profile::{RAIL_RANK, RoadStrip};
    use naves_core::rail::{RAIL_CUT_SLOPE, RAIL_FILL_SLOPE, along_line};
    use naves_core::railclear::Neighbour;
    use naves_core::roadnet::NO_NODE;

    /// The ends of a line that shares no node with another member.
    const NONE: [i64; 2] = [NO_NODE, NO_NODE];

    /// How far over the rail's own slope a cell between the two edges may be, in rise over run.
    const CELL_SLACK: f64 = 0.05;

    /// A track along `y` from x = 0 to x = 200, its bed 5 m wide (half of it 2.5 m).
    fn track(id: &str, y: f64) -> Member {
        Member::rail(id, vec![(0.0, y), (200.0, y)], NONE, 5.0, 115.0)
    }

    /// A road along `y` from x = 0 to x = 200, 6 m wide (half of it 3 m).
    fn lane(id: &str, y: f64) -> Member {
        Member::road(id, vec![(0.0, y), (200.0, y)], NONE, 6.0, 12.0)
    }

    /// A stream along `y` from x = 0 to x = 200: its bed 3 m, its banks 1:1, its top 4.5 m wide (half of it 2.25 m).
    fn stream(id: &str, y: f64) -> Member {
        Member::water(
            id,
            vec![(0.0, y), (200.0, y)],
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        )
    }

    /// No ford anywhere.
    fn dry(_: Pt) -> bool {
        false
    }

    /// The water floor tie of `road` at `x`, `y` as the build makes it: at or above `top`, the band above open.
    fn floor_tie(road: &str, at: Pt, top: f64) -> BankTie {
        BankTie {
            at_a: at,
            a: road.to_owned(),
            at_b: at,
            b: TieEnd::Fixed(top),
            below_m: 0.0,
            above_m: 50.0,
            water: true,
            soft: false,
        }
    }

    /// The bounds of the band of `tie`: the lowest and the highest height its road may take; not numbers where the tie does
    /// not end on a constant, so that every comparison with them fails.
    fn band(tie: &BankTie) -> (f64, f64) {
        match tie.b {
            TieEnd::Fixed(top) => (top - tie.below_m, top + tie.above_m),
            TieEnd::Member(_) => (f64::NAN, f64::NAN),
        }
    }

    #[test]
    fn a_road_beside_water_is_held_to_the_band_over_its_bank_top() {
        // the edges are 10 - 3 - 2.25 = 4.75 m apart, 2.25 m between the margins (1.5 and 1.0), and the stream's banks take
        // 1 in 1: at or above the bank top, at most 2.25 m above it
        let lines = [lane("a", 0.0), stream("w", 10.0)];
        let ties = water_bank_ties(&lines, &|_, _| Some(100.0), &dry, Vec::new());
        assert!(ties.len() >= 20, "one every 8 m of 200 m: {}", ties.len());
        for tie in &ties {
            assert_eq!(tie.a, "a", "{tie:?}");
            assert!(tie.water, "{tie:?}");
            let (low, high) = band(tie);
            assert!((low - 100.0).abs() < 1e-9, "{tie:?}");
            assert!((high - 102.25).abs() < 1e-9, "{tie:?}");
        }
        for pair in ties.windows(2) {
            assert!(pair[1].at_a.0 - pair[0].at_a.0 >= 7.999, "{pair:?}");
        }
    }

    #[test]
    fn a_track_is_never_tied_to_water() {
        // the maintainer's rule: a track's heights are constants, other lines give way
        let lines = [track("r", 0.0), stream("w", 10.0)];
        let ties = water_bank_ties(&lines, &|_, _| Some(100.0), &dry, Vec::new());
        assert!(ties.is_empty(), "{ties:?}");
    }

    #[test]
    fn a_road_between_two_waters_has_one_band_at_each_place() {
        // the higher bank top is the floor (below it the road is flooded), and no tie may ask for less than that
        let lines = [lane("a", 0.0), stream("low", 10.0), stream("high", -9.0)];
        let top = |id: &str, _: f64| Some(if id == "low" { 100.0 } else { 104.0 });
        let ties = water_bank_ties(&lines, &top, &dry, Vec::new());
        assert!(
            ties.len() >= 20 && ties.len() <= 27,
            "one per place: {}",
            ties.len()
        );
        for tie in &ties {
            let (low, high) = band(tie);
            assert!((low - 104.0).abs() < 1e-9, "{tie:?}");
            assert!(high >= low - 1e-9, "{tie:?}");
        }
    }

    #[test]
    fn the_pair_s_tie_is_never_under_the_water_floor_tie_of_its_place() {
        // the floor tie of a road inside a channel raises the pair's tie of its place to its own floor, so that the two
        // never disagree; it stays as it is itself (the firm tie of the water), and so does one with no pair beside it
        let lines = [lane("a", 0.0), stream("w", 10.0)];
        let floors = vec![
            floor_tie("a", (50.0, 0.0), 101.0),
            floor_tie("b", (50.0, 300.0), 101.0),
        ];
        let ties = water_bank_ties(&lines, &|_, _| Some(100.0), &dry, floors.clone());
        let near: Vec<&BankTie> = ties
            .iter()
            .filter(|tie| tie.soft && (tie.at_a.0 - 50.0).abs() < 8.0)
            .collect();
        assert!(!near.is_empty(), "{ties:?}");
        let nearest = near
            .iter()
            .min_by(|a, b| (a.at_a.0 - 50.0).abs().total_cmp(&(b.at_a.0 - 50.0).abs()));
        assert!(
            nearest.is_some_and(|tie| band(tie).0 >= 101.0 - 1e-9),
            "{near:?}"
        );
        for floor in &floors {
            assert!(ties.contains(floor), "{ties:?}");
        }
    }

    #[test]
    fn the_bank_top_is_read_where_the_road_runs_beside_the_water() {
        // a stream that falls a metre in 20 along its way and turns north half way: the road beside each leg is tied to the
        // top of the bank beside it, not to the one where the water comes in
        let bent = Member::water(
            "w",
            vec![(0.0, 10.0), (100.0, 10.0), (100.0, 110.0)],
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        );
        let lines = [lane("a", 0.0), bent];
        let top = |_: &str, along: f64| Some(100.0 - along / 20.0);
        let ties = water_bank_ties(&lines, &top, &dry, Vec::new());
        let at = |x: f64| {
            ties.iter()
                .find(|tie| (tie.at_a.0 - x).abs() <= 4.0)
                .map_or(f64::NAN, |tie| band(tie).0)
        };
        assert!((at(40.0) - 98.0).abs() < 0.5, "{ties:?}");
        assert!((at(80.0) - 96.0).abs() < 0.5, "{ties:?}");
    }

    #[test]
    fn a_culvert_is_no_partner() {
        let mut pipe = stream("w", 10.0);
        pipe.culvert = true;
        let ties = water_bank_ties(
            &[lane("a", 0.0), pipe],
            &|_, _| Some(100.0),
            &dry,
            Vec::new(),
        );
        assert!(ties.is_empty(), "{ties:?}");
    }

    #[test]
    fn a_place_in_a_ford_has_no_tie_to_the_bank_top() {
        let lines = [lane("a", 0.0), stream("w", 10.0)];
        let ford = |p: Pt| p.0 < 100.0;
        let ties = water_bank_ties(&lines, &|_, _| Some(100.0), &ford, Vec::new());
        assert_ne!(ties.len(), 0);
        assert!(ties.iter().all(|tie| tie.at_a.0 >= 100.0), "{ties:?}");
    }

    #[test]
    fn a_bridge_approach_beside_water_is_not_pulled_down_to_it() {
        // the deck stands where its clearance wants it: the approach is only held out of the water
        let lines = [
            held_at(lane("a", 0.0), 100.0, 200.0, Cause::Bridge, "deck"),
            stream("w", 10.0),
        ];
        let ties = water_bank_ties(&lines, &|_, _| Some(100.0), &dry, Vec::new());
        let (approach, open): (Vec<&BankTie>, Vec<&BankTie>) =
            ties.iter().partition(|tie| tie.at_a.0 >= 100.0);
        assert!(!approach.is_empty() && !open.is_empty());
        assert!(
            approach.iter().all(|tie| tie.above_m >= 49.0),
            "{approach:?}"
        );
        assert!(open.iter().all(|tie| tie.above_m < 3.0), "{open:?}");
    }

    #[test]
    fn a_tie_allows_three_metres_over_six_of_fill() {
        // the bed's edge and the road's edge are 9.5 m apart, 6 m between the two margins: 0.5 m a metre is what the
        // rail's fill takes, 1 in 1.5 what its cut takes
        let ties = bank_ties(&[track("r", 0.0), lane("a", 15.0)]);
        assert!(!ties.is_empty(), "the two run side by side");
        for tie in &ties {
            // the rail is the first end of a rail-road pair, whichever index it has
            assert_eq!(tie.a, "r", "{tie:?}");
            assert_eq!(tie.b, TieEnd::Member("a".to_owned()), "{tie:?}");
            assert!((tie.above_m - 3.0).abs() < 1e-9, "{tie:?}");
            assert!((tie.below_m - 4.0).abs() < 1e-9, "{tie:?}");
        }
    }

    #[test]
    fn members_with_no_room_leave_the_road_no_band() {
        // 2 m between the edges, but the two verges take 3.5 m: no slope is left between them, so the road gets no band
        // around the track's height (the track's height stays what it is; the road is the one that comes to it)
        let ties = bank_ties(&[track("r", 0.0), lane("a", 7.5)]);
        assert!(!ties.is_empty(), "the two run side by side");
        for tie in &ties {
            assert!(tie.above_m.abs() < 1e-9, "{tie:?}");
            assert!(tie.below_m.abs() < 1e-9, "{tie:?}");
        }
    }

    /// `member` held over `from_m` to `to_m` with `cause`, by `by`.
    fn held_at(mut member: Member, from_m: f64, to_m: f64, cause: Cause, by: &str) -> Member {
        member.holds.push(Hold {
            from_m,
            to_m,
            cause,
            by: by.to_owned(),
        });
        member
    }

    /// A road that lies beside the track at first and crosses it at x = 100.
    fn crossing_lane() -> Member {
        Member::road("a", vec![(0.0, 20.0), (200.0, -20.0)], NONE, 6.0, 12.0)
    }

    #[test]
    fn a_pair_that_crosses_on_a_bridge_of_one_of_them_takes_no_bank_tie_there() {
        // a road bridge over the track: the deck is held where it is and its clearance row asks the deck above the track,
        // so a tie that pulled it down to the track's height is no bank at all (plan Task 16, ruling of fix round 1: only
        // a bridge that carries one member over the other counts). The two cross at x = 100, inside the hold on the road.
        for cause in [Cause::Bridge, Cause::Tunnel] {
            let near = bank_ties(&[track("r", 0.0), crossing_lane()]);
            assert!(
                !near.is_empty(),
                "{cause:?}: the two run beside each other first"
            );
            // the road held from 60 m to 140 m of its own line, over the crossing: no tie of the pair lies there
            let held = bank_ties(&[
                track("r", 0.0),
                held_at(crossing_lane(), 60.0, 140.0, cause, "bridge/1"),
            ]);
            assert!(!held.is_empty(), "{cause:?}: the ties beyond the hold stay");
            for tie in &held {
                let along = along_line(&crossing_lane().line, tie.at_b);
                assert!(
                    !(60.0..=140.0).contains(&along),
                    "{cause:?}: a tie at {along} m lies in the hold: {tie:?}"
                );
            }
            // and the same for the track of the pair, held over the crossing it makes
            let held_rail = bank_ties(&[
                held_at(track("r", 0.0), 60.0, 140.0, cause, "bridge/1"),
                crossing_lane(),
            ]);
            assert!(!held_rail.is_empty(), "{cause:?}: the ties beyond it stay");
            for tie in &held_rail {
                assert!(
                    !(60.0..=140.0).contains(&tie.at_a.0),
                    "{cause:?}: a tie at {} m lies in the track's hold: {tie:?}",
                    tie.at_a.0
                );
            }
        }
    }

    #[test]
    fn a_bridge_of_one_of_the_lines_that_does_not_carry_it_over_the_other_takes_no_tie() {
        // the narrowing of fix round 1: a road bridge over a stream beside the track, a side arm at a bridge's end node,
        // a bridge of a third line — the pair does not cross on any of them, so the ground between them is still a bank
        // and its ties stay (the track's height is not the road's to ask for)
        let kept = bank_ties(&[
            track("r", 0.0),
            held_at(lane("a", 15.0), 60.0, 140.0, Cause::Bridge, "bridge/1"),
        ]);
        let plain = bank_ties(&[track("r", 0.0), lane("a", 15.0)]);
        assert_eq!(
            kept.len(),
            plain.len(),
            "a bridge over a stream is no crossing"
        );
        // and a bridge whose hold stops short of the crossing is none either: it does not carry one member over the other
        // there, so every tie of the pair stays
        let short = bank_ties(&[
            track("r", 0.0),
            held_at(crossing_lane(), 0.0, 40.0, Cause::Bridge, "bridge/1"),
        ]);
        let all = bank_ties(&[track("r", 0.0), crossing_lane()]);
        assert_eq!(
            short.len(),
            all.len(),
            "a hold that stops short of the crossing takes no tie"
        );
    }

    #[test]
    fn a_level_crossing_keeps_its_ties() {
        // a road that crosses the track at grade: the road has to come to the track's height there anyway, and the
        // approaches are what hold its profile to the bed beside it, so no tie is taken away (fix round 1: the 60 m
        // window around a crossing is gone)
        let crossing = bank_ties(&[track("r", 0.0), crossing_lane()]);
        assert!(!crossing.is_empty(), "the two run beside each other first");
        let mut near = 0;
        for tie in &crossing {
            if (tie.at_a.0 - 100.0).abs() <= 20.0 {
                near += 1;
            }
        }
        assert!(
            near > 0,
            "no tie is left at the level crossing: {crossing:?}"
        );
    }

    /// A flat terrain of `size` vertices `cell` metres apart at the height `height`, in metres.
    fn terrain(size: u32, cell: f32, height: f32) -> Heightmap {
        let vertices = usize::try_from(size).unwrap_or(0) * usize::try_from(size).unwrap_or(0);
        Heightmap {
            size,
            cell_m: cell,
            h: vec![height; vertices],
        }
    }

    /// The strip of a straight line along `y` from `x0` to `x1`, `half` metres to each side, at the height `z`.
    fn straight(y: f64, x0: f64, x1: f64, half: f64, z: f64, rank: u8) -> RoadStrip {
        let joints: Vec<(f64, f64, f64)> = (0..=19)
            .map(|k| (x0 + (x1 - x0) * f64::from(k) / 19.0, y, z))
            .collect();
        RoadStrip {
            slots: vec![0; joints.len().saturating_sub(1)],
            joints,
            bridge: Vec::new(),
            junction: Vec::new(),
            side_slope: Vec::new(),
            half_width: half,
            rank,
        }
    }

    /// The slopes along x of the cells that lie between y = `from` and y = `to` and between the columns `first` and
    /// `last`, in rise over run: the ground of the run itself, not the caps at its two ends.
    fn slopes_between(hm: &Heightmap, from: f64, to: f64, first: u32, last: u32) -> Vec<f64> {
        let cell = f64::from(hm.cell_m);
        let size = hm.size;
        let Ok(width) = usize::try_from(size) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for row in 0..size {
            let y = f64::from(row) * cell;
            if y <= from || y >= to {
                continue;
            }
            for col in first..last.min(size.saturating_sub(1)) {
                let at = usize::try_from(row)
                    .ok()
                    .and_then(|r| r.checked_mul(width))
                    .and_then(|first| first.checked_add(usize::try_from(col).ok()?));
                let (Some(a), Some(b)) = (at, at.and_then(|first| first.checked_add(1))) else {
                    continue;
                };
                if let (Some(ha), Some(hb)) = (hm.h.get(a), hm.h.get(b)) {
                    out.push((f64::from(*ha) - f64::from(*hb)).abs() / cell);
                }
            }
        }
        out
    }

    #[test]
    fn the_ground_between_is_one_slope_within_the_limits() {
        // the rail's bed edge is 9.5 m from the road's edge and 4 m above it: 42 % across, inside the rail's fill
        let base = terrain(80, 1.0, 98.0);
        let rail = straight(32.0, 10.0, 70.0, 2.5, 100.0, RAIL_RANK);
        let road = straight(47.0, 10.0, 70.0, 3.0, 96.0, 2);
        let road_line = Neighbour {
            line: vec![(10.0, 47.0), (70.0, 47.0)],
            half_width: 3.0,
            ends: [false, false],
        };
        let between_strips = slope_strips(
            &rail.joints,
            2.5,
            std::slice::from_ref(&road_line),
            &|_, _| Some(96.0),
        );
        assert!(!between_strips.is_empty(), "the two are beside each other");
        for strip in &between_strips {
            assert!(strip.half_width <= 0.5 + 1e-9, "{:?}", strip.half_width);
            assert_eq!(strip.rank, 0);
            // no strip reaches into the bed or the road
            for joint in &strip.joints {
                assert!(joint.1 > 32.0 + 2.5 && joint.1 < 47.0 - 3.0, "{joint:?}");
            }
        }
        let mut strips = vec![rail, road];
        strips.extend(between_strips);
        let shaped = conform_areas(&base, &strips, &[], &[], &[]).unwrap_or_else(|e| panic!("{e}"));
        assert!(f64::from(shaped.max_fill_m) <= MAX_EARTHWORK_M);
        let slopes = slopes_between(&shaped.heightmap, 34.5, 44.0, 12, 68);
        assert!(
            !slopes.is_empty(),
            "the ground between the edges was shaped"
        );
        let allowed = RAIL_FILL_SLOPE.max(RAIL_CUT_SLOPE) + CELL_SLACK;
        for slope in slopes {
            assert!(
                slope <= allowed,
                "{slope} is over the {allowed} of the rail"
            );
        }
    }

    /// The ties of a pair: the first is the rail, the second the road, whichever the member order.
    #[test]
    fn the_ties_follow_the_line_of_the_pair() {
        let ties = bank_ties(&[track("r", 0.0), lane("a", 15.0)]);
        assert!(ties.len() >= 2, "{ties:?}");
        let mut last: Option<Pt> = None;
        for tie in &ties {
            let at = tie.at_a;
            assert!(at.1.abs() < 1e-9, "{at:?}");
            if let Some(before) = last {
                assert!(at.0 >= before.0 - 1e-9, "{at:?} after {before:?}");
            }
            last = Some(at);
        }
    }

    #[test]
    fn two_roads_have_no_slope_between_them_and_no_tie() {
        // neither member has a slope, as `slope_room` finds: no room to give, no tie, no pull to one height
        assert_eq!(
            bank_ties(&[lane("a", 0.0), lane("b", 15.0)]),
            Vec::<BankTie>::new()
        );
    }

    #[test]
    fn a_channel_has_no_tie_until_the_water_stage_gives_it_a_bank_top() {
        let water = Member::water(
            "w",
            vec![(0.0, 0.0), (200.0, 0.0)],
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        );
        assert_eq!(
            bank_ties(&[water.clone(), lane("a", 15.0)]),
            Vec::<BankTie>::new()
        );
        assert_eq!(bank_ties(&[water, track("r", 15.0)]), Vec::<BankTie>::new());
    }

    #[test]
    fn a_tie_of_a_track_and_a_road_becomes_the_road_s_height_against_the_track_s() {
        let tie = BankTie {
            at_a: (10.0, 0.0),
            a: "r".to_owned(),
            at_b: (10.0, 15.0),
            b: TieEnd::Member("a".to_owned()),
            below_m: 4.0,
            above_m: 3.0,
            water: false,
            soft: false,
        };
        let is_rail = |id: &str| id == "r";
        let height = |id: &str, at: Pt| (id == "r").then_some(100.0 + at.0);
        let sided = road_sided(std::slice::from_ref(&tie), &is_rail, &height);
        assert_eq!(
            sided,
            vec![BankTie {
                at_a: (10.0, 15.0),
                a: "a".to_owned(),
                at_b: (10.0, 0.0),
                b: TieEnd::Fixed(110.0),
                // z_road - z_rail lies between -above and +below: the two bounds swap
                below_m: 3.0,
                above_m: 4.0,
                water: false,
                soft: false,
            }]
        );
        // a track without a height gives no tie, two tracks give none, two roads keep theirs
        assert_eq!(
            road_sided(std::slice::from_ref(&tie), &is_rail, &|_, _| None),
            Vec::<BankTie>::new()
        );
        assert_eq!(
            road_sided(std::slice::from_ref(&tie), &|_| true, &height),
            Vec::<BankTie>::new()
        );
        assert_eq!(
            road_sided(std::slice::from_ref(&tie), &|_| false, &height),
            vec![tie]
        );
    }

    #[test]
    fn a_tie_end_snaps_to_a_joint_within_four_metres_or_not_at_all() {
        let joints = [((0.0, 0.0), 'a'), ((25.0, 0.0), 'b')];
        assert_eq!(snap_to((3.9, 0.0), joints), Some(((0.0, 0.0), 'a')));
        assert_eq!(snap_to((22.0, 1.0), joints), Some(((25.0, 0.0), 'b')));
        assert!(snap_to((10.0, 0.0), joints).is_none());
        assert!((TIE_SNAP_M - 4.0).abs() < 1e-12);
    }

    #[test]
    fn the_conflict_names_the_track_where_the_tie_ends_on_a_height() {
        let excess = BankExcess {
            at: (120.0, 15.0),
            a: "road/1".to_owned(),
            b: String::new(),
            at_b: (120.0, 0.0),
            over_m: -2.5,
            water: false,
            soft: false,
        };
        let message = tie_conflict_message(&excess);
        assert!(message.contains("the track at (120, 0)"), "{message}");
        assert!(message.contains("2.50 m"), "{message}");
        assert!(
            message.contains("the road cannot come to the track's height"),
            "{message}"
        );
    }
}

// --- a minor road in a bed is cut out, and the findings (spec 5.5, plan Task 15) -------------------------------------

use naves_core::bridgekind::{BridgeKind, BridgeSite, Choice, fit_bridges};
use naves_core::catalog::Family;
use naves_core::catalog::LineKind;
use naves_core::corridor::{
    Dropped, Exception, KeptInBed, WATER_MARGIN_M, drop_in_beds, droppable_stretch, exceptions,
    exceptions_with,
};
use naves_core::features::Oneway;
use naves_core::roadnet::{Crossing, RoadGraph, Stretch};
use std::collections::BTreeMap;

/// A stretch of `family` along `points`, between the nodes `start` and `end`.
fn stretch(id: &str, family: Family, points: Vec<(f64, f64)>, start: i64, end: i64) -> Stretch {
    Stretch {
        id: id.to_owned(),
        family,
        drivable: true,
        bridge: false,
        tunnel: false,
        roundabout: false,
        layer: 0,
        oneway: Oneway::No,
        points,
        start,
        end,
        bridge_kind: None,
        bridge_offset: 0.0,
        use_sidepath: false,
        paved_m: 0.0,
        unpaved_m: 0.0,
        held: false,
        plan: false,
        earthwork: true,
        link: false,
        unclassified: false,
        small_street: false,
        look: naves_core::catalog::RoadLook::Own,
        service: false,
        path: false,
        ways: Vec::new(),
    }
}

/// A 5 m track the corridor step may drop, on the line `points`, between the nodes `start` and `end`.
fn droppable(id: &str, points: Vec<(f64, f64)>, start: i64, end: i64) -> Member {
    let mut member = Member::road(id, points, [start, end], 5.0, 12.0);
    member.droppable = true;
    member
}

/// The track's line of the fixture: 120 m down into the bed of the railway, 72 m along it and 120 m out again. Its
/// samples lie 4 m apart, so 80 m of it are in the bed and both of its parts are long enough for an end cap.
fn through_the_bed(x: f64) -> Vec<(f64, f64)> {
    vec![(x, 120.0), (x, 0.0), (x + 72.0, 0.0), (x + 72.0, 120.0)]
}

/// The way round the track of [`through_the_bed`]: a gravel road from its one end to its other, so that cutting the
/// track out does not leave the network in two pieces.
fn way_round(x: f64) -> Stretch {
    stretch(
        "31:10-11",
        Family::Grav,
        vec![(x, 120.0), (x, 160.0), (x + 72.0, 160.0), (x + 72.0, 120.0)],
        10,
        11,
    )
}

/// The railway the fixture's bed belongs to, along y = 0 from 0 to 400.
fn bed_rail() -> Member {
    Member::rail("track", across(0.0, 400.0, 0.0), NONE, 5.0, 115.0)
}

/// The length of a family's end cap in the fixture, in metres.
fn cap_len(_family: Family) -> f64 {
    6.0
}

/// The place the end cap of `part` reaches to, in map metres: from the part's end nearest the dropped run, `cap` further
/// on the way that end leaves the part.
fn cap_end(part: &[(f64, f64)], cap: f64, at_start: bool) -> Option<(f64, f64)> {
    let (inner, behind) = if at_start {
        (*part.first()?, *part.get(1)?)
    } else {
        let n = part.len();
        (*part.last()?, *part.get(n.checked_sub(2)?)?)
    };
    let length = (inner.0 - behind.0).hypot(inner.1 - behind.1);
    if length <= 0.0 {
        return None;
    }
    let (dx, dy) = ((inner.0 - behind.0) / length, (inner.1 - behind.1) / length);
    Some((inner.0 + dx * cap, inner.1 + dy * cap))
}

#[test]
fn a_track_road_lying_in_the_bed_is_cut_out() {
    // a Mud track (way 30) that runs 80 m of its line in the bed of the railway (way 20), with a gravel road (way 31)
    // round it, so that cutting the track out does not leave the network in two pieces
    let graph = RoadGraph {
        stretches: vec![
            way_round(80.0),
            stretch("30:10-11", Family::Mud, through_the_bed(80.0), 10, 11),
        ],
        crossings: Vec::new(),
    };
    let members = vec![
        bed_rail(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let run = left
        .iter()
        .find(|run| run.a == 0 && run.b == 1)
        .unwrap_or_else(|| panic!("no run of the track in the bed: {left:?}"));
    assert!(run.gap_m <= 0.0, "the two overlap: {run:?}");
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    let cut = dropped.first().unwrap();
    assert_eq!(cut.id, "30:10-11");
    assert_eq!(cut.beside, "track");
    assert!(
        (cut.length_m - 80.0).abs() <= 8.0,
        "the run that is cut out is {} m long, not 80",
        cut.length_m
    );
    // the stretch is gone and its two parts are dead ends at the cuts
    assert!(
        out.stretches.iter().all(|s| s.id != "30:10-11"),
        "{:?}",
        out.stretches
    );
    let parts: Vec<&Stretch> = out
        .stretches
        .iter()
        .filter(|s| s.id.starts_with("30:10-11/part"))
        .collect();
    assert_eq!(parts.len(), 2, "{:?}", out.stretches);
    for (index, part) in parts.iter().enumerate() {
        let inner = if index == 0 { part.end } else { part.start };
        assert_eq!(
            out.stretches
                .iter()
                .filter(|s| s.start == inner || s.end == inner)
                .count(),
            1,
            "the cut end of {} is no dead end",
            part.id
        );
        // and its end cap reaches out of the bed as well: its far end keeps the clearance from the track's centre
        let at = cap_end(&part.points, cap_len(part.family), index == 1)
            .unwrap_or_else(|| panic!("no cap end for {}", part.id));
        let distance = naves_core::railclear::distance_to(at, &members[0].line)
            .unwrap_or_else(|| panic!("no distance for {}", part.id));
        assert!(
            distance >= RAIL_ROAD_CLEARANCE_M,
            "the cap of {} reaches to {distance:.1} m from the track",
            part.id
        );
    }
}

#[test]
fn a_service_road_in_the_bed_is_cut_out() {
    // a `highway=service` road is droppable although its surface is not a track's
    let mut road = stretch("30:10-11", Family::Asf3, through_the_bed(80.0), 10, 11);
    road.service = true;
    assert!(droppable_stretch(&road), "a service road is droppable");
    let graph = RoadGraph {
        stretches: vec![way_round(80.0), road],
        crossings: Vec::new(),
    };
    let mut track = Member::road("30:10-11", through_the_bed(80.0), [10, 11], 7.0, 25.0);
    track.droppable = droppable_stretch(&graph.stretches[1]);
    let members = vec![bed_rail(), track];
    let left = conflicts(&members, &[], None);
    let (_, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert!(
        (dropped[0].length_m - 80.0).abs() <= 8.0,
        "{:?}",
        dropped[0]
    );
}

#[test]
fn an_asphalt_road_is_never_dropped() {
    // an asphalt road is moved, never dropped, and an asphalt road under a track is no bed either
    let asphalt = stretch("30:10-11", Family::Asf3, through_the_bed(80.0), 10, 11);
    assert!(!droppable_stretch(&asphalt));
    // a track whose surface OpenStreetMap tags as asphalt is no line the step may cut out
    let mut paved = stretch("30:10-11", Family::Mud, through_the_bed(80.0), 10, 11);
    paved.paved_m = 40.0;
    assert!(!droppable_stretch(&paved));
    // one of gravel with no such tag is
    let gravel = stretch("31:10-11", Family::Grav, through_the_bed(80.0), 10, 11);
    assert!(droppable_stretch(&gravel));
    // and a line the step may not drop is not cut out, whatever the run says
    let graph = RoadGraph {
        stretches: vec![paved, asphalt],
        crossings: Vec::new(),
    };
    let mut track = Member::road("30:10-11", through_the_bed(80.0), [10, 11], 7.0, 25.0);
    track.droppable = droppable_stretch(&graph.stretches[1]);
    let members = vec![bed_rail(), track];
    let left = conflicts(&members, &[], None);
    assert!(!left.is_empty(), "the fixture has a run");
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(out.stretches, graph.stretches);
}

#[test]
fn a_road_whose_loss_splits_the_network_stays() {
    // the same track, with no way round it: cutting it out would leave the network in two pieces
    let graph = RoadGraph {
        stretches: vec![stretch(
            "30:10-11",
            Family::Mud,
            through_the_bed(80.0),
            10,
            11,
        )],
        crossings: Vec::new(),
    };
    let members = vec![
        bed_rail(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(out.stretches, graph.stretches, "the graph changed");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].id, "30:10-11");
    assert_eq!(kept[0].beside, "track");
    assert_eq!(kept[0].why, Cause::WouldSplitNetwork);
    // and the run is an exception with that cause, not one the step cannot explain
    let (found, unexplained) = exceptions(&members, &left, &kept, &[]);
    assert!(unexplained.is_empty(), "{unexplained:?}");
    let exception = found.first().unwrap_or_else(|| panic!("no exception"));
    assert_eq!(exception.cause, Cause::WouldSplitNetwork);
    assert_eq!(exception.held_by, "track");
    assert!(
        exception
            .message(&names(&members))
            .contains("split the road network"),
        "{}",
        exception.message(&names(&members))
    );
}

/// The fixture of [`a_track_road_lying_in_the_bed_is_cut_out`] with two bridges far from it and two roads that meet at
/// node 31, each crossing as the graph builder makes it (a node where two or more stretches end). The ids sort so that
/// the stretch that is cut lies before the others: its two parts move every later stretch one place on.
fn bed_and_bridges() -> RoadGraph {
    let mut first = stretch(
        "40:20-21",
        Family::Asf3,
        vec![(500.0, 500.0), (520.0, 500.0)],
        20,
        21,
    );
    first.bridge = true;
    let mut second = stretch(
        "42:22-23",
        Family::Asf3,
        vec![(900.0, 900.0), (915.0, 900.0)],
        22,
        23,
    );
    second.bridge = true;
    let line = |node: i64, point: (f64, f64), stretches: Vec<usize>| Crossing {
        node,
        point,
        stretches,
        kinds: (LineKind::Road, LineKind::Road),
    };
    RoadGraph {
        stretches: vec![
            stretch("30:10-11", Family::Mud, through_the_bed(80.0), 10, 11),
            way_round(80.0),
            first,
            stretch(
                "41:30-31",
                Family::Grav,
                vec![(300.0, 300.0), (340.0, 300.0)],
                30,
                31,
            ),
            second,
            stretch(
                "43:31-32",
                Family::Grav,
                vec![(340.0, 300.0), (380.0, 300.0)],
                31,
                32,
            ),
        ],
        crossings: vec![
            line(10, (80.0, 120.0), vec![0, 1]),
            line(11, (152.0, 120.0), vec![0, 1]),
            line(31, (340.0, 300.0), vec![3, 5]),
        ],
    }
}

/// Every crossing of `graph` names stretches that start or end at its node, and every node where two or more stretches
/// end is a crossing: the crossings belong to the stretches they index.
fn assert_crossings_match(graph: &RoadGraph) {
    for crossing in &graph.crossings {
        for &k in &crossing.stretches {
            assert!(
                k < graph.stretches.len(),
                "the crossing at node {} names stretch {k}, which is not there",
                crossing.node
            );
            let Some(s) = graph.stretches.get(k) else {
                continue;
            };
            assert!(
                s.start == crossing.node || s.end == crossing.node,
                "the crossing at node {} names {}, which runs from node {} to {}",
                crossing.node,
                s.id,
                s.start,
                s.end
            );
        }
    }
    let mut ends: BTreeMap<i64, usize> = BTreeMap::new();
    for s in &graph.stretches {
        *ends.entry(s.start).or_default() += 1;
        *ends.entry(s.end).or_default() += 1;
    }
    for (node, count) in ends.into_iter().filter(|(_, count)| *count >= 2) {
        let stretches = graph
            .crossings
            .iter()
            .find(|c| c.node == node)
            .map(|c| c.stretches.len());
        assert_eq!(
            stretches,
            Some(count),
            "node {node}, where {count} stretch ends meet"
        );
    }
}

#[test]
fn a_cut_leaves_the_crossings_on_the_stretches_they_name() {
    // the cut replaces one stretch by its two parts and sorts the stretches again: the crossings index the new order
    let graph = bed_and_bridges();
    assert_crossings_match(&graph);
    let members = vec![
        bed_rail(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_crossings_match(&out);
}

#[test]
fn a_cut_never_joins_two_bridges_that_do_not_meet() {
    // the two bridges of the fixture lie 500 m apart: after the cut each is still one bridge of its own length (Berchtesgaden
    // 2048: a 12.5 m bridge was joined with bridges kilometres away into a deck of 1954 m, whose one height lifted the
    // roads around it far off the ground)
    let graph = bed_and_bridges();
    let members = vec![
        bed_rail(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let (out, dropped, _) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    let plain = |_: &BridgeSite| Choice {
        kind: BridgeKind::Fill,
        length: 0.0,
        grown: (0.0, 0.0),
        fallback: Vec::new(),
        lead_radius: 15.0,
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
    };
    let (_, fits) = fit_bridges(&out, &plain, &|_| 0.0);
    let found: Vec<(Vec<String>, f64)> = fits
        .iter()
        .map(|f| (f.stretches.clone(), (f.length * 10.0).round() / 10.0))
        .collect();
    assert_eq!(
        found,
        vec![
            (vec!["40:20-21".to_string()], 20.0),
            (vec!["42:22-23".to_string()], 15.0)
        ]
    );
}

#[test]
fn bridges_are_joined_only_where_they_meet() {
    // a crossing that names two bridges which do not end at its node (a graph whose crossings were not made again after its
    // stretches changed) joins nothing: the bridges stay apart
    let mut graph = bed_and_bridges();
    graph.crossings = vec![Crossing {
        node: 31,
        point: (340.0, 300.0),
        stretches: vec![2, 4],
        kinds: (LineKind::Road, LineKind::Road),
    }];
    let plain = |_: &BridgeSite| Choice {
        kind: BridgeKind::Fill,
        length: 0.0,
        grown: (0.0, 0.0),
        fallback: Vec::new(),
        lead_radius: 15.0,
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
    };
    let (_, fits) = fit_bridges(&graph, &plain, &|_| 0.0);
    let found: Vec<Vec<String>> = fits.iter().map(|f| f.stretches.clone()).collect();
    assert_eq!(
        found,
        vec![vec!["40:20-21".to_string()], vec!["42:22-23".to_string()]]
    );
}

#[test]
fn bridges_that_meet_are_joined_whatever_crossings_the_graph_lists() {
    // two bridges that follow each other at node 21 are one bridge, also when the graph's crossings do not list that node
    // (a graph whose crossings were not made again after its stretches changed): the join reads the stretches' own ends
    let mut first = stretch(
        "40:20-21",
        Family::Asf3,
        vec![(500.0, 500.0), (520.0, 500.0)],
        20,
        21,
    );
    first.bridge = true;
    let mut second = stretch(
        "41:21-22",
        Family::Asf3,
        vec![(520.0, 500.0), (535.0, 500.0)],
        21,
        22,
    );
    second.bridge = true;
    let graph = RoadGraph {
        stretches: vec![first, second],
        crossings: Vec::new(),
    };
    let plain = |_: &BridgeSite| Choice {
        kind: BridgeKind::Fill,
        length: 0.0,
        grown: (0.0, 0.0),
        fallback: Vec::new(),
        lead_radius: 15.0,
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
    };
    let (_, fits) = fit_bridges(&graph, &plain, &|_| 0.0);
    let found: Vec<(Vec<String>, f64)> = fits
        .iter()
        .map(|f| (f.stretches.clone(), (f.length * 10.0).round() / 10.0))
        .collect();
    assert_eq!(
        found,
        vec![(vec!["40:20-21".to_string(), "41:21-22".to_string()], 35.0)]
    );
}

#[test]
fn a_channel_cap_stays_out_of_the_water() {
    // the same track (way 30) in a river 46 m wide (way 21) instead of a railway's bed: the room the cap keeps is
    // measured from the edge of the channel and not from its centre line, so that the cap does not reach into the water
    let river = Member::water(
        "river",
        across(20.0, 400.0, 0.0),
        NONE,
        Channel::of(WaterClass::River, Some(46.0)),
        WaterClass::River,
    );
    let graph = RoadGraph {
        stretches: vec![
            way_round(80.0),
            stretch("30:10-11", Family::Mud, through_the_bed(80.0), 10, 11),
        ],
        crossings: Vec::new(),
    };
    let members = vec![
        river.clone(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let run = left
        .iter()
        .find(|run| run.a == 0 && run.b == 1)
        .unwrap_or_else(|| panic!("no run of the track in the channel: {left:?}"));
    assert!(run.gap_m <= 0.0, "the two overlap: {run:?}");
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    // the water reaches 26 m either side of the channel's centre line, and a cap within 6 m of it would stand in the river
    assert!(
        river.half_m > RAIL_ROAD_CLEARANCE_M,
        "the fixture's channel is {} m wide",
        2.0 * river.half_m
    );
    let parts: Vec<&Stretch> = out
        .stretches
        .iter()
        .filter(|s| s.id.starts_with("30:10-11/part"))
        .collect();
    assert_eq!(parts.len(), 2, "{:?}", out.stretches);
    for (index, part) in parts.iter().enumerate() {
        let at = cap_end(&part.points, cap_len(part.family), index == 1)
            .unwrap_or_else(|| panic!("no cap end for {}", part.id));
        let distance = naves_core::railclear::distance_to(at, &river.line)
            .unwrap_or_else(|| panic!("no distance for {}", part.id));
        // the edge of the road there, not its centre: it keeps the water's margin from the top of the banks
        assert!(
            distance - part_width(part) / 2.0 >= river.half_m + WATER_MARGIN_M - 0.01,
            "the cap of {} reaches to {distance:.1} m from the channel's centre line, {:.1} m from its edge",
            part.id,
            distance - part_width(part) / 2.0 - river.half_m
        );
    }
}

#[test]
fn a_double_track_cap_keeps_the_room_of_its_whole_bed() {
    // a double track's member is 9.5 m wide, so its centre line lies between the two tracks and the 6 m a single track
    // keeps from its own centre line is not the room: the cap keeps what the corridor's side-by-side rule gives the bed's
    // edge and the road — the bed's half width, the rail's ditch, the road's verge and the road's half width
    let bed = Member::rail("double", across(0.0, 400.0, 0.0), NONE, 9.5, 115.0);
    let graph = RoadGraph {
        stretches: vec![
            way_round(80.0),
            stretch("30:10-11", Family::Mud, through_the_bed(80.0), 10, 11),
        ],
        crossings: Vec::new(),
    };
    let members = vec![
        bed.clone(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    let want = bed.half_m + RAIL_MARGIN_M + ROAD_MARGIN_M + members[1].half_m;
    assert!(
        want > RAIL_ROAD_CLEARANCE_M,
        "the fixture's bed is wider than the 6 m: {want:.2} m"
    );
    let parts: Vec<&Stretch> = out
        .stretches
        .iter()
        .filter(|s| s.id.starts_with("30:10-11/part"))
        .collect();
    assert_eq!(parts.len(), 2, "{:?}", out.stretches);
    for (index, part) in parts.iter().enumerate() {
        let at = cap_end(&part.points, cap_len(part.family), index == 1)
            .unwrap_or_else(|| panic!("no cap end for {}", part.id));
        let distance = naves_core::railclear::distance_to(at, &bed.line)
            .unwrap_or_else(|| panic!("no distance for {}", part.id));
        assert!(
            distance >= want - 0.01,
            "the cap of {} reaches to {distance:.2} m from the track's centre line, not {want:.2} m",
            part.id
        );
    }
}

/// The width of a road stretch's pieces, in metres, from the family it belongs to.
fn part_width(stretch: &Stretch) -> f64 {
    stretch.family.width_m()
}

#[test]
fn one_cut_that_splits_the_network_does_not_hold_up_the_other() {
    // two tracks in the same bed (way 20): way 30 has a gravel road round it (way 31), way 32 has nothing. Cutting the
    // first out leaves the network in one piece and is made; cutting the second apart would, so that one stays and is
    // reported — and it does not block the first
    let graph = RoadGraph {
        stretches: vec![
            way_round(80.0),
            stretch("30:10-11", Family::Mud, through_the_bed(80.0), 10, 11),
            stretch("32:20-21", Family::Mud, through_the_bed(200.0), 20, 21),
        ],
        crossings: Vec::new(),
    };
    let members = vec![
        bed_rail(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
        droppable("32:20-21", through_the_bed(200.0), 20, 21),
    ];
    let left = conflicts(&members, &[], None);
    assert_eq!(left.len(), 2, "both tracks lie in the bed: {left:?}");
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(dropped[0].id, "30:10-11");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].id, "32:20-21");
    assert_eq!(kept[0].beside, "track");
    assert_eq!(kept[0].why, Cause::WouldSplitNetwork);
    // the graph is the one with the first cut made and the second stretch still whole
    assert!(
        out.stretches.iter().all(|s| s.id != "30:10-11"),
        "{:?}",
        out.stretches
    );
    assert!(
        out.stretches.iter().any(|s| s.id == "32:20-21"),
        "{:?}",
        out.stretches
    );
}

#[test]
fn a_dead_end_track_lying_wholly_in_the_bed_is_dropped() {
    // a track that is a dead end (its two nodes lead nowhere) and lies in the bed along its whole line: nothing of it can
    // be kept, so the whole stretch is cut out — a road that cannot be got out of the bed is no road of the map, and the
    // network check has nothing to object to (spec 5.5, item 2)
    let graph = RoadGraph {
        stretches: vec![stretch(
            "30:10-11",
            Family::Mud,
            across(100.0, 200.0, 0.0),
            10,
            11,
        )],
        crossings: Vec::new(),
    };
    let members = vec![
        bed_rail(),
        droppable("30:10-11", across(100.0, 200.0, 0.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(dropped[0].id, "30:10-11");
    assert_eq!(dropped[0].beside, "track");
    assert!(
        (dropped[0].length_m - 100.0).abs() <= 8.0,
        "the whole line goes: {:?}",
        dropped[0]
    );
    // there is no part of it left to keep
    assert!(out.stretches.is_empty(), "{:?}", out.stretches);
}

#[test]
fn a_through_track_lying_wholly_in_the_bed_stays_without_a_way_round() {
    // the same track, but the only link between two roads outside the bed: cutting the whole stretch out would leave the
    // network in two pieces, so it stays and is reported (spec 5.5, item 2)
    let graph = RoadGraph {
        stretches: vec![
            stretch(
                "31:9-10",
                Family::Grav,
                vec![(60.0, 40.0), (100.0, 0.0)],
                9,
                10,
            ),
            stretch("30:10-11", Family::Mud, across(100.0, 200.0, 0.0), 10, 11),
            stretch(
                "32:11-12",
                Family::Grav,
                vec![(200.0, 0.0), (240.0, 40.0)],
                11,
                12,
            ),
        ],
        crossings: Vec::new(),
    };
    let members = vec![
        bed_rail(),
        droppable("30:10-11", across(100.0, 200.0, 0.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let (out, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].id, "30:10-11");
    assert_eq!(kept[0].beside, "track");
    assert_eq!(kept[0].why, Cause::WouldSplitNetwork);
    // and nothing of it is cut: the graph is the one it came in as
    assert_eq!(out.stretches, graph.stretches, "the graph changed");
}

#[test]
fn a_run_under_thirty_metres_stays() {
    // a track that lies only 20 m in the bed: too short to be cut out
    let points = vec![(120.0, 120.0), (120.0, 0.0), (132.0, 0.0), (132.0, 120.0)];
    let graph = RoadGraph {
        stretches: vec![
            stretch(
                "31:10-11",
                Family::Grav,
                vec![(126.0, 160.0), (126.0, 200.0)],
                10,
                11,
            ),
            stretch("30:10-11", Family::Mud, points.clone(), 10, 11),
        ],
        crossings: Vec::new(),
    };
    let members = vec![bed_rail(), droppable("30:10-11", points, 10, 11)];
    let left = conflicts(&members, &[], None);
    let run = left
        .iter()
        .find(|run| run.a == 0 && run.b == 1)
        .unwrap_or_else(|| panic!("no run of the track in the bed: {left:?}"));
    assert!(run.length_m < 30.0, "the fixture's run is {run:?}");
    let (_, dropped, kept) = drop_in_beds(&graph, &members, &left, &cap_len);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert!(kept.is_empty(), "{kept:?}");
}

/// A member held over `from_m` to `to_m` with `cause`, by `by`.
fn held(mut member: Member, from_m: f64, to_m: f64, cause: Cause, by: &str) -> Member {
    member.holds.push(Hold {
        from_m,
        to_m,
        cause,
        by: by.to_owned(),
    });
    member
}

/// One run of the fixture's two members, with `short_m` metres short.
fn one_run() -> Vec<Run> {
    vec![Run {
        a: 0,
        b: 1,
        at: (100.0, 0.0),
        length_m: 60.0,
        from_m: 40.0,
        to_m: 100.0,
        gap_m: -1.0,
        short_m: 2.5,
        summed_m2: 150.0,
    }]
}

/// The names of the members of a fixture, as [`Exception::message`] takes them.
fn names(members: &[Member]) -> Vec<(naves_core::corridor::Kind, String)> {
    members
        .iter()
        .map(|member| (member.kind, member.id.clone()))
        .collect()
}

/// A free 6 m road beside the track of the exception tests.
fn beside() -> Member {
    Member::road("road", across(0.0, 200.0, 4.0), NONE, 6.0, 12.0)
}

#[test]
fn a_cause_of_a_part_holds_that_part_of_its_run_only() {
    let members = [beside(), road()];
    let mut two = one_run();
    two.extend(one_run());
    let parts = [(1, 40.0, 70.0, Cause::Detour, "a detour".to_owned())];
    let (found, unexplained) = exceptions_with(&members, &two, &[], &[], &parts);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].cause, Cause::Detour);
    assert_eq!((found[0].run.from_m, found[0].run.to_m), (40.0, 70.0));
    let mut left: Vec<(f64, f64)> = unexplained.iter().map(|r| (r.from_m, r.to_m)).collect();
    left.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    assert_eq!(left, [(40.0, 100.0), (70.0, 100.0)]);
    assert_ne!(found[0].cause_in_words(), "");
}

/// The parts name the holds where they were found, on the line each was made on; the members' own holds are told in the
/// metres of the drawn line and the runs in those of the moved one, so they are not read a second time.
#[test]
fn with_parts_the_members_holds_are_not_read_a_second_time() {
    let members = [
        held(bed_rail(), 0.0, 400.0, Cause::Bridge, "bridge/1"),
        beside(),
    ];
    let (found, unexplained) = exceptions_with(&members, &one_run(), &[], &[], &[]);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(unexplained.len(), 1, "{unexplained:?}");
}

#[test]
fn every_cause_has_its_exception() {
    // the causes the members' holds carry
    for (cause, by) in [
        (Cause::Bridge, "bridge/1"),
        (Cause::Tunnel, "tunnel/2"),
        (Cause::Crossing, "road/3"),
        (Cause::KeptByTag, "road/4"),
        (Cause::Lot, "lot/5"),
        (Cause::Roundabout, "loop/6"),
        (Cause::MapEdge, "map edge"),
    ] {
        let members = vec![held(bed_rail(), 0.0, 400.0, cause, by), beside()];
        let (found, unexplained) = exceptions(&members, &one_run(), &[], &[]);
        assert!(unexplained.is_empty(), "{cause:?}");
        assert_eq!(found.len(), 1, "{cause:?}");
        assert_eq!(found[0].cause, cause);
        assert_eq!(found[0].held_by, by, "{cause:?}");
        let message = found[0].message(&names(&members));
        for part in ["track", "road", "100.0", "2.5", by] {
            assert!(message.contains(part), "no {part:?} in {message}");
        }
    }
    // the causes only the stage that ran the step knows
    for cause in [Cause::RailFitBreaks, Cause::Platform, Cause::AtLimit] {
        let members = vec![bed_rail(), beside()];
        let refused = vec![(0_usize, cause, "track".to_owned())];
        let (found, unexplained) = exceptions(&members, &one_run(), &[], &refused);
        assert!(unexplained.is_empty(), "{cause:?}");
        assert_eq!(found.len(), 1, "{cause:?}");
        assert_eq!(found[0].cause, cause);
        assert_eq!(found[0].held_by, "track");
    }
    // a droppable line kept in the bed: the network would come apart over it
    {
        let why = Cause::WouldSplitNetwork;
        let members = vec![bed_rail(), beside()];
        let kept = vec![KeptInBed {
            id: "road".to_owned(),
            beside: "track".to_owned(),
            at: (100.0, 4.0),
            why,
        }];
        let (found, unexplained) = exceptions(&members, &one_run(), &kept, &[]);
        assert!(unexplained.is_empty(), "{why:?}");
        assert_eq!(found.len(), 1, "{why:?}");
        assert_eq!(found[0].cause, why);
        assert_eq!(found[0].held_by, "track");
    }
}

#[test]
fn a_road_between_a_railway_and_a_river_names_all_three() {
    // Review Focus 1: a road that has no room on either side, between a railway and a channel. Both runs of the road are
    // exceptions of that kind, and each names the road, the member of its run and the one on the other side
    let members = vec![
        Member::rail("track", across(0.0, 400.0, 0.0), NONE, 5.0, 115.0),
        Member::road("road", across(0.0, 400.0, 5.0), NONE, 6.0, 12.0),
        Member::water(
            "stream#0",
            across(0.0, 400.0, 10.0),
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        ),
    ];
    let left = conflicts(&members, &[], None);
    assert!(left.len() >= 2, "{left:?}");
    let (found, unexplained) = exceptions(&members, &left, &[], &[]);
    assert!(unexplained.is_empty(), "{unexplained:?}");
    assert!(
        found.iter().all(|e| e.cause == Cause::BetweenTwo),
        "{found:?}"
    );
    let between = found
        .iter()
        .find(|e| e.run.b == 1)
        .unwrap_or_else(|| panic!("no run of the road: {found:?}"));
    let message = between.message(&names(&members));
    for id in ["road", "track", "stream#0"] {
        assert!(message.contains(id), "no {id} in {message}");
    }
}

#[test]
fn a_squeeze_takes_a_partner_only_from_within_the_neighbour_reach() {
    // the road lies between the track and the stream where it stands, not where the stream runs 380 m away: a run of the
    // road against that far stream is no partner of this one (plan Task 16)
    let far_away = |stream: Member| {
        vec![
            Member::rail(
                "track",
                across(0.0, 400.0, 0.0),
                NONE,
                naves_core::rail::RAIL_BED_SINGLE_M,
                115.0,
            ),
            Member::road("road", across(0.0, 400.0, 5.0), NONE, 6.0, 12.0),
            stream,
        ]
    };
    let run_of = |a: usize, b: usize, at: (f64, f64), (from_m, to_m): (f64, f64)| Run {
        a,
        b,
        at,
        length_m: to_m - from_m,
        from_m,
        to_m,
        gap_m: -1.0,
        short_m: 4.0,
        summed_m2: 4.0 * (to_m - from_m),
    };
    let stream = |from: f64, to: f64| {
        Member::water(
            "stream#0",
            across(from, to, 10.0),
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        )
    };
    // the stream only at the start of the pair: the run of the track and the road at the far end has no partner there
    let apart = far_away(stream(0.0, 40.0));
    let runs = vec![
        run_of(0, 1, (390.0, 0.0), (380.0, 400.0)),
        run_of(1, 2, (10.0, 5.0), (0.0, 20.0)),
    ];
    let (found, unexplained) = exceptions(&apart, &runs, &[], &[]);
    assert!(
        found.is_empty(),
        "a run 380 m away is no partner: {found:?}"
    );
    assert_eq!(unexplained, runs, "both runs stay unexplained");
    // the same stream beside the run is its partner, and what holds the road is the track on the other side of it
    let beside_it = far_away(stream(340.0, 400.0));
    let runs = vec![
        run_of(0, 1, (390.0, 0.0), (380.0, 400.0)),
        run_of(1, 2, (390.0, 5.0), (380.0, 400.0)),
    ];
    let (found, unexplained) = exceptions(&beside_it, &runs, &[], &[]);
    assert!(unexplained.is_empty(), "{unexplained:?}");
    assert_eq!(found.len(), 2, "{found:?}");
    for exception in &found {
        assert_eq!(exception.cause, Cause::BetweenTwo, "{exception:?}");
    }
    let track_run = found
        .iter()
        .find(|exception| exception.run.b == 1)
        .unwrap_or_else(|| panic!("no run of the track: {found:?}"));
    assert_eq!(track_run.held_by, "stream#0");
}

#[test]
fn a_squeeze_reaches_as_far_as_the_two_runs_lie_along_each_other() {
    // two long runs of the road, one against the track and one against the stream, that lie along each other: their
    // worst places are a hundred metres apart, and neither is nearer the other's worst place than the reach the
    // measurement pairs a sample with — but every metre of the one lies beside the other (plan Task 16, fix round 1)
    let members = vec![
        Member::rail(
            "track",
            across(0.0, 400.0, 0.0),
            NONE,
            naves_core::rail::RAIL_BED_SINGLE_M,
            115.0,
        ),
        Member::road("road", across(0.0, 400.0, 5.0), NONE, 6.0, 12.0),
        Member::water(
            "stream#0",
            across(0.0, 400.0, 10.0),
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        ),
    ];
    let run_of = |a: usize, b: usize, at: (f64, f64), (from_m, to_m): (f64, f64)| Run {
        a,
        b,
        at,
        length_m: to_m - from_m,
        from_m,
        to_m,
        gap_m: -1.0,
        short_m: 4.0,
        summed_m2: 4.0 * (to_m - from_m),
    };
    // the track short of the road over 104 m, worst where it starts; the road short of the stream over 99 m, worst where
    // that run ends: 4 m to 103 m of the member the two share
    let runs = vec![
        run_of(0, 1, (0.0, 0.0), (0.0, 104.0)),
        run_of(1, 2, (103.0, 5.0), (4.0, 103.0)),
    ];
    let (found, unexplained) = exceptions(&members, &runs, &[], &[]);
    let between = found
        .iter()
        .find(|exception| exception.run.a == 0)
        .unwrap_or_else(|| panic!("the run of the track has no partner: {found:?}"));
    assert_eq!(between.cause, Cause::BetweenTwo);
    assert_eq!(between.held_by, "stream#0");
    // the part they lie along each other: the 99 m from 4 m to 103 m (a sliver shorter than the measurement's step at its
    // end goes with the part beside it), and no more
    assert_close(between.run.from_m, 4.0);
    assert!(
        between.run.to_m <= 104.0 && between.run.to_m >= 103.0,
        "the part ends at {} m",
        between.run.to_m
    );
    // what is left of the run beyond the overlap is a run no cause explains
    let left: f64 = unexplained
        .iter()
        .filter(|run| run.a == 0)
        .map(|run| run.length_m)
        .sum();
    assert_close(left, 4.0);
}

#[test]
fn a_squeeze_takes_every_partner_that_lies_beside_the_run() {
    // the road lies between the track and two streams that follow each other along it (one stream is cut in two members at
    // a node): the run of the track against the road is held over the reach of the first stream and of the second, not only
    // of the nearer one (plan Task 16, part B3b)
    let stream = |id: &str, from: f64, to: f64| {
        Member::water(
            id,
            across(from, to, 10.0),
            NONE,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        )
    };
    let members = vec![
        Member::rail(
            "track",
            across(0.0, 400.0, 0.0),
            NONE,
            naves_core::rail::RAIL_BED_SINGLE_M,
            115.0,
        ),
        Member::road("road", across(0.0, 400.0, 5.0), NONE, 6.0, 12.0),
        stream("stream#0", 0.0, 200.0),
        stream("stream#1", 200.0, 400.0),
    ];
    let run_of = |a: usize, b: usize, at: (f64, f64), (from_m, to_m): (f64, f64)| Run {
        a,
        b,
        at,
        length_m: to_m - from_m,
        from_m,
        to_m,
        gap_m: -1.0,
        short_m: 4.0,
        summed_m2: 4.0 * (to_m - from_m),
    };
    let runs = vec![
        run_of(0, 1, (100.0, 0.0), (0.0, 400.0)),
        run_of(1, 2, (100.0, 5.0), (0.0, 200.0)),
        run_of(1, 3, (300.0, 5.0), (200.0, 400.0)),
    ];
    let (found, unexplained) = exceptions(&members, &runs, &[], &[]);
    assert!(unexplained.is_empty(), "{unexplained:?}");
    let track: Vec<_> = found.iter().filter(|e| e.run.a == 0).collect();
    assert_eq!(track.len(), 2, "{found:?}");
    assert!(track.iter().all(|e| e.cause == Cause::BetweenTwo));
    let mut held: Vec<&str> = track.iter().map(|e| e.held_by.as_str()).collect();
    held.sort_unstable();
    assert_eq!(held, ["stream#0", "stream#1"]);
}

/// A run of the track (index 0) against the road (index 1) from `from_m` to `to_m` along the track, worst at `at`.
fn run_between(from_m: f64, to_m: f64, at: (f64, f64)) -> Run {
    Run {
        a: 0,
        b: 1,
        at,
        length_m: to_m - from_m,
        from_m,
        to_m,
        gap_m: -1.0,
        short_m: 2.5,
        summed_m2: 2.5 * (to_m - from_m),
    }
}

#[test]
fn an_exception_covers_only_the_part_of_the_run_its_cause_holds() {
    // a crossing holds 20 m of the track, and the run of 146 m lies 126 m beyond it: the hold is the cause of its own 20 m
    // and the rest of the run is one the step cannot explain (plan Task 16)
    let members = vec![
        held(bed_rail(), 40.0, 60.0, Cause::Crossing, "road/3"),
        beside(),
    ];
    let (found, unexplained) =
        exceptions(&members, &[run_between(40.0, 186.0, (50.0, 0.0))], &[], &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].cause, Cause::Crossing);
    assert!((found[0].run.length_m - 20.0).abs() < 1e-9, "{found:?}");
    let left: f64 = unexplained.iter().map(|run| run.length_m).sum();
    assert!((left - 126.0).abs() < 1e-9, "{unexplained:?}");
    assert!(
        unexplained.iter().all(|run| run.a == 0 && run.b == 1),
        "{unexplained:?}"
    );
    // the crossing's part starts where the hold does, and the rest of the run is one part from there to its end
    assert!((found[0].run.from_m - 40.0).abs() < 1e-9, "{found:?}");
    assert!((found[0].run.to_m - 60.0).abs() < 1e-9, "{found:?}");
    assert_eq!(unexplained.len(), 1, "{unexplained:?}");
    assert!(
        (unexplained[0].from_m - 60.0).abs() < 1e-9,
        "{unexplained:?}"
    );
    assert!(
        (unexplained[0].to_m - 186.0).abs() < 1e-9,
        "{unexplained:?}"
    );
}

#[test]
fn a_run_that_lies_wholly_in_a_hold_stays_one_exception() {
    // the bridge holds the track from 0 m to 400 m and the run lies well inside it: one exception, nothing unexplained,
    // and the run keeps its own length
    let members = vec![
        held(bed_rail(), 0.0, 400.0, Cause::Bridge, "bridge/1"),
        beside(),
    ];
    let (found, unexplained) = exceptions(
        &members,
        &[run_between(100.0, 140.0, (120.0, 0.0))],
        &[],
        &[],
    );
    assert!(unexplained.is_empty(), "{unexplained:?}");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].cause, Cause::Bridge);
    assert!((found[0].run.length_m - 40.0).abs() < 1e-9, "{found:?}");
    assert_eq!(found[0].run.at, (120.0, 0.0));
}

#[test]
fn a_run_with_a_cause_is_an_exception_and_not_a_conflict() {
    let members = vec![
        held(bed_rail(), 0.0, 400.0, Cause::Bridge, "bridge/1"),
        beside(),
    ];
    let left = conflicts(&members, &[], None);
    assert!(!left.is_empty(), "the fixture has a run");
    let (found, unexplained): (Vec<Exception>, Vec<Run>) = exceptions(&members, &left, &[], &[]);
    assert_eq!(found.len(), left.len());
    assert!(unexplained.is_empty(), "{unexplained:?}");
}

#[test]
fn a_run_without_a_cause_stays_a_conflict() {
    // two free members, no hold, no kept line and no refused move: the step cannot say why the room is short
    let members = vec![bed_rail(), beside()];
    let left = conflicts(&members, &[], None);
    assert!(!left.is_empty(), "the fixture has a run");
    let (found, unexplained) = exceptions(&members, &left, &[], &[]);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(unexplained, left);
}

#[test]
fn a_crossing_refusal_is_the_cause_of_its_run() {
    // ruling R1 is applied by the stage that ran the step, which drops the refusals of members it moved and kept: what
    // reaches `exceptions` is a member the crossing held there, and that is the cause of the run
    let left = one_run();
    let refused = vec![(0_usize, Cause::Crossing, "other".to_owned())];
    let (found, unexplained) = exceptions(&[bed_rail(), beside()], &left, &[], &refused);
    assert!(unexplained.is_empty(), "{unexplained:?}");
    assert_eq!(found.len(), left.len(), "{found:?}");
    assert!(
        found.iter().all(|e| e.cause == Cause::Crossing),
        "{found:?}"
    );
    // and a refusal of a run that is no run of `left` any more is none
    let refused = vec![(7_usize, Cause::Crossing, "other".to_owned())];
    let (found, unexplained) = exceptions(&[bed_rail(), beside()], &left, &[], &refused);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(unexplained, left);
}

#[test]
fn the_run_a_cut_removes_is_the_one_in_the_bed() {
    let graph = RoadGraph {
        stretches: vec![
            way_round(80.0),
            stretch("30:10-11", Family::Mud, through_the_bed(80.0), 10, 11),
        ],
        crossings: Vec::new(),
    };
    let members = vec![
        bed_rail(),
        droppable("30:10-11", through_the_bed(80.0), 10, 11),
    ];
    let left = conflicts(&members, &[], None);
    let (_, dropped, _) = drop_in_beds(&graph, &members, &left, &cap_len);
    let cut: &Dropped = dropped.first().unwrap_or_else(|| panic!("nothing dropped"));
    assert!(
        (cut.from - 116.0).abs() <= 8.0,
        "the run starts at {:.1} m",
        cut.from
    );
    assert!(
        (cut.to - 196.0).abs() <= 8.0,
        "the run ends at {:.1} m",
        cut.to
    );
}

/// The sharpest turn of a line between two legs, in degrees.
fn max_turn_deg(line: &[(f64, f64)]) -> f64 {
    line.windows(3)
        .map(|three| {
            let &[from, at, to] = three else {
                return 0.0;
            };
            let (come, go) = ((at.0 - from.0, at.1 - from.1), (to.0 - at.0, to.1 - at.1));
            let norm = come.0.hypot(come.1) * go.0.hypot(go.1);
            if norm > 0.0 {
                ((come.0 * go.0 + come.1 * go.1) / norm)
                    .clamp(-1.0, 1.0)
                    .acos()
                    .to_degrees()
            } else {
                0.0
            }
        })
        .fold(0.0, f64::max)
}

/// Asserts that moving `drawn` into `line` made no corner sharper than it was drawn, give or take the sampling.
fn assert_no_new_fold(line: &[(f64, f64)], drawn: &[(f64, f64)]) {
    let (now, before) = (max_turn_deg(line), max_turn_deg(drawn));
    assert!(
        now <= before + 25.0,
        "a turn of {now:.0} degrees where the drawn line turns {before:.0}: {line:?}"
    );
}

#[test]
fn a_corner_moved_sideways_does_not_fold_back_on_itself() {
    // a road drawn with a corner of 108 degrees at (60, 0) and a track beside its first leg: the samples before the corner
    // would be moved up the corner's inside by more than the corner allows (plan Task 16, part B3a)
    let drawn = vec![(0.0, 0.0), (60.0, 0.0), (50.0, 30.0), (30.0, 60.0)];
    let road = Member::road("road", drawn.clone(), NONE, 6.0, 12.0);
    let track = Member::rail("track", across(-20.0, 80.0, -1.0), NONE, 5.0, 115.0);
    let solved = solve(&[track, road], &[], None, Params::SECOND).unwrap();
    assert!(
        solved.moved_m[1] > 0.5,
        "the road moved {}",
        solved.moved_m[1]
    );
    assert_no_new_fold(&solved.lines[1], &drawn);
}

#[test]
fn a_hairpin_moved_sideways_does_not_fold_back_on_itself() {
    // a hairpin the road is drawn with (legs 6 m long, 152 degrees at the tip) and a track that crosses its inside
    let drawn = vec![
        (0.0, 0.0),
        (30.0, 0.0),
        (36.0, 1.5),
        (30.0, 3.0),
        (0.0, 3.0),
    ];
    let road = Member::road("road", drawn.clone(), NONE, 4.0, 12.0);
    let track = Member::rail("track", across(-20.0, 80.0, 6.0), NONE, 5.0, 115.0);
    let solved = solve(&[track, road], &[], None, Params::FIRST).unwrap();
    assert!(
        solved.moved_m[1] > 1.0,
        "the road moved {}",
        solved.moved_m[1]
    );
    // no turn beyond the drawn tip's (152 degrees) and a few degrees of sampling: a fold is a reversal of 170 or more
    let turn = max_turn_deg(&solved.lines[1]);
    assert!(
        turn < 160.0,
        "a turn of {turn:.0} degrees: {:?}",
        solved.lines[1]
    );
}

#[test]
fn a_hairpin_moved_sideways_as_a_whole_moves_freely() {
    // a hairpin 6 m wide and a track under both legs: the whole hairpin has to go up, the lower leg to its inside and the
    // upper to its outside, and the rows do not stand in its way: both legs make the room and the tip does not fold
    let drawn = vec![
        (0.0, 0.0),
        (30.0, 0.0),
        (46.0, 3.0),
        (30.0, 6.0),
        (0.0, 6.0),
    ];
    let road = Member::road("road", drawn.clone(), NONE, 4.0, 12.0);
    let track = Member::rail("track", across(-20.0, 80.0, -3.0), NONE, 5.0, 115.0);
    let solved = solve(&[track, road], &[], None, Params::FIRST).unwrap();
    let line = &solved.lines[1];
    let y_at = |x: f64| {
        line.windows(2)
            .filter(|two| two[0].0.min(two[1].0) <= x && x <= two[0].0.max(two[1].0))
            .map(|two| two[0].1)
            .collect::<Vec<f64>>()
    };
    let at_10 = y_at(10.0);
    let (low, high) = (
        at_10.iter().copied().fold(f64::MAX, f64::min),
        at_10.iter().copied().fold(f64::MIN, f64::max),
    );
    assert!(low > 4.5, "the lower leg is at y = {low}: {line:?}");
    assert!(high >= low, "the upper leg is at y = {high}: {line:?}");
    assert!(max_turn_deg(line) < 175.0, "{line:?}");
}

#[test]
fn samples_far_from_a_corner_are_not_held_by_it() {
    // a 170-degree hairpin 300 m down the road, and a track under the road's first 150 m: the road moves up there by what
    // the track asks, 200 m from the corner (the legs of a corner reach 20 m)
    let drawn = vec![
        (0.0, 0.0),
        (300.0, 0.0),
        (310.0, 0.5),
        (300.0, 1.0),
        (0.0, 1.0),
    ];
    let road = Member::road("road", drawn, NONE, 4.0, 12.0);
    let track = Member::rail("track", across(0.0, 150.0, -3.0), NONE, 5.0, 115.0);
    let solved = solve(&[track, road], &[], None, Params::FIRST).unwrap();
    let line = &solved.lines[1];
    let at_100 = line
        .windows(2)
        .filter(|two| two[0].0.min(two[1].0) <= 100.0 && 100.0 <= two[0].0.max(two[1].0))
        .map(|two| two[0].1)
        .fold(f64::MIN, f64::max);
    assert!(
        at_100 > 4.0,
        "the road is at y = {at_100} 200 m from the corner: {line:?}"
    );
}

#[test]
fn a_right_angle_moved_sideways_does_not_fold_back_on_itself() {
    let drawn = vec![(0.0, 0.0), (40.0, 0.0), (40.0, 8.0), (0.0, 8.0)];
    let road = Member::road("road", drawn.clone(), NONE, 4.0, 12.0);
    let track = Member::rail("track", across(-20.0, 80.0, -3.0), NONE, 5.0, 115.0);
    let solved = solve(&[track, road], &[], None, Params::FIRST).unwrap();
    assert!(
        solved.moved_m[1] > 1.0,
        "the road moved {}",
        solved.moved_m[1]
    );
    assert_no_new_fold(&solved.lines[1], &drawn);
}

#[test]
fn a_rail_moved_sideways_does_not_fold_back_on_itself() {
    // a track drawn with right angles (a short connector), moved by a road beside it: the freed rail is not trimmed either
    let drawn = vec![(0.0, 0.0), (40.0, 0.0), (40.0, 8.0), (0.0, 8.0)];
    let track = Member::rail("track", drawn.clone(), NONE, 5.0, 115.0);
    let road = Member::road("road", across(-20.0, 80.0, -1.0), NONE, 6.0, 12.0);
    let solved = solve(&[road, track], &[], None, Params::SECOND).unwrap();
    assert_no_new_fold(&solved.lines[1], &drawn);
}

#[test]
fn a_turning_loop_moved_sideways_is_not_shortened_to_nothing() {
    // a drawn loop that starts and ends at one place (road 39624157 of the Berchtesgaden map), and a track beside it
    let drawn = vec![
        (0.0, 0.0),
        (3.0, 1.0),
        (5.0, 4.0),
        (3.0, 7.0),
        (0.0, 8.0),
        (-3.0, 4.0),
        (0.0, 0.0),
    ];
    let road = Member {
        nodes: [7, 7],
        ..Member::road("loop", drawn.clone(), NONE, 5.0, 3.0)
    };
    let track = Member::rail("track", across(-30.0, 30.0, -4.0), NONE, 5.0, 115.0);
    let solved = solve(&[track, road], &[], None, Params::FIRST).unwrap();
    let line = &solved.lines[1];
    assert!(
        length_of(line) > 0.8 * length_of(&drawn),
        "the loop is shorter ({} of {}): {line:?}",
        length_of(line),
        length_of(&drawn)
    );
    assert_no_new_fold(line, &drawn);
}

/// A lake with its shore at `y = 7` and a stream 1 m below a road drawn along `y = 0` (the water is no member that moves).
fn road_between_a_stream_and_a_lake() -> (Vec<Member>, Obstacle) {
    let lake = Obstacle {
        id: "water-area-0".to_owned(),
        outline: vec![
            (-20.0, 7.0),
            (320.0, 7.0),
            (320.0, 200.0),
            (-20.0, 200.0),
            (-20.0, 7.0),
        ],
        margin_m: 0.0,
    };
    let stream = Member::water(
        "stream",
        across(0.0, 300.0, -1.0),
        NONE,
        Channel::of(WaterClass::Stream, Some(20.0)),
        WaterClass::Stream,
    );
    let road = Member::road("road", across(0.0, 300.0, 0.0), NONE, 6.0, 12.0);
    (vec![stream, road], lake)
}

#[test]
fn a_road_the_corridor_moves_into_a_water_area_is_named() {
    let (members, lake) = road_between_a_stream_and_a_lake();
    // the stream sends the road into the lake...
    let solved = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(
        solved.lines[1].iter().any(|p| p.1 > 7.0),
        "the road has no reason to enter the lake: {:?}",
        solved.lines[1]
    );
    // ...and it is the road that is named, not the stream
    let areas = obstacles_near(&members, std::slice::from_ref(&lake), 40.0);
    assert_eq!(areas.len(), 1);
    let named: Vec<usize> = water_intrusions(&members, &solved.lines, &areas)
        .iter()
        .map(|(i, _)| *i)
        .collect();
    assert_eq!(named, vec![1]);
    // a road that stays out of it is no intrusion
    let held = [
        members[0].clone(),
        Member {
            free: false,
            ..members[1].clone()
        },
    ];
    let kept = solve(&held, &[], None, Params::FIRST).unwrap();
    assert_eq!(water_intrusions(&held, &kept.lines, &areas).len(), 0);
}

#[test]
fn a_ford_is_exempt_only_where_it_crosses_the_water() {
    let pond = |id: &str, x0: f64, x1: f64| Obstacle {
        id: id.to_owned(),
        outline: vec![
            (x0, -10.0),
            (x1, -10.0),
            (x1, 10.0),
            (x0, 10.0),
            (x0, -10.0),
        ],
        margin_m: 0.0,
    };
    let ponds = [pond("a", 100.0, 140.0), pond("b", 200.0, 220.0)];
    // a road drawn along y = 0 up to x = 140 (it fords the first pond), then away to y = 30
    let ford = Member::road(
        "road",
        vec![(0.0, 0.0), (140.0, 0.0), (160.0, 30.0), (300.0, 30.0)],
        NONE,
        6.0,
        12.0,
    );
    // moved 5 m up along its whole line it stays in the first pond, where it fords, and the rest of it is at y = 30 or 5 m
    // up from the ford: no intrusion
    let up = vec![vec![(0.0, 5.0), (140.0, 5.0), (160.0, 30.0), (300.0, 30.0)]];
    assert_eq!(
        water_intrusions(std::slice::from_ref(&ford), &up, &ponds).len(),
        0
    );
    // moved down into the second pond, 60 m from its ford, it is an intrusion, and the points named are in that pond
    let down = vec![vec![(0.0, 0.0), (140.0, 0.0), (160.0, 5.0), (300.0, 5.0)]];
    let found = water_intrusions(std::slice::from_ref(&ford), &down, &ponds);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_ne!(found[0].1.len(), 0);
    assert!(found[0].1.iter().all(|p| p.0 >= 200.0), "{found:?}");
    // a lake further than the reach is no obstacle of the group
    let (members, lake) = road_between_a_stream_and_a_lake();
    assert_eq!(
        obstacles_near(&members, std::slice::from_ref(&lake), 5.0).len(),
        0
    );
}

#[test]
fn a_road_drawn_within_the_margin_is_an_intrusion_only_where_it_gets_nearer_to_the_water() {
    // a shore road drawn 4 m from a pond stays the drawing's own when it moves along or away, and is an intrusion when a
    // move takes it 3 m nearer (the stub at (5612, 5046) was moved so, past the end of its line); with no limit on how much
    // nearer it may get, a road in the margin is the drawing's own wherever it goes in it (what the group's solve is judged by)
    let pond = Obstacle {
        id: "water-area-0".to_owned(),
        outline: vec![
            (0.0, 10.0),
            (100.0, 10.0),
            (100.0, 100.0),
            (0.0, 100.0),
            (0.0, 10.0),
        ],
        margin_m: 6.0,
    };
    let road = Member::road("road", across(0.0, 100.0, 6.0), NONE, 6.0, 12.0);
    let wet = |line: Vec<(f64, f64)>| {
        water_intrusions(
            std::slice::from_ref(&road),
            &[line],
            std::slice::from_ref(&pond),
        )
        .len()
    };
    assert_eq!(wet(across(0.0, 100.0, 5.5)), 0);
    assert_eq!(wet(across(0.0, 100.0, 2.0)), 0);
    assert_eq!(wet(across(0.0, 100.0, 9.0)), 1);
}

#[test]
fn a_line_that_comes_within_the_margin_of_a_water_area_is_an_intrusion() {
    // the piece of a road at a node stands a few metres past the end of its line, so the margin of the area counts as water:
    // a line moved to 4 m from the shore stands in it, one drawn there is a ford of it, one 8 m off is clear
    let pond = Obstacle {
        id: "water-area-0".to_owned(),
        outline: vec![
            (0.0, 10.0),
            (100.0, 10.0),
            (100.0, 100.0),
            (0.0, 100.0),
            (0.0, 10.0),
        ],
        margin_m: 6.0,
    };
    let road = Member::road("road", across(0.0, 100.0, 0.0), NONE, 6.0, 12.0);
    let near = vec![across(0.0, 100.0, 6.0)];
    assert_eq!(
        water_intrusions(
            std::slice::from_ref(&road),
            &near,
            std::slice::from_ref(&pond)
        )
        .len(),
        1
    );
    let clear = vec![across(0.0, 100.0, 2.0)];
    assert_eq!(
        water_intrusions(
            std::slice::from_ref(&road),
            &clear,
            std::slice::from_ref(&pond)
        )
        .len(),
        0
    );
    let shore = Member::road("road", across(0.0, 100.0, 6.0), NONE, 6.0, 12.0);
    assert_eq!(
        water_intrusions(
            std::slice::from_ref(&shore),
            &near,
            std::slice::from_ref(&pond)
        )
        .len(),
        0
    );
}

#[test]
fn a_line_the_solve_did_not_change_is_no_intrusion_where_it_stands() {
    // the guard of the corridor step reads only the lines a solve changed (plan Task 16, part B4): a line that stands where it
    // was drawn is exactly as deep in the water as it was drawn, so no point of it is deeper — also when the drawing itself
    // runs through the pond — and a solve that moves nothing intrudes nowhere
    let pond = Obstacle {
        id: "water-area-0".to_owned(),
        outline: vec![
            (0.0, 10.0),
            (100.0, 10.0),
            (100.0, 100.0),
            (0.0, 100.0),
            (0.0, 10.0),
        ],
        margin_m: 0.0,
    };
    let drawn = across(0.0, 100.0, 40.0);
    let road = Member::road("road", drawn.clone(), NONE, 6.0, 12.0);
    let wet = |line: &[(f64, f64)]| {
        water_intrusions(
            std::slice::from_ref(&road),
            &[line.to_vec()],
            std::slice::from_ref(&pond),
        )
        .len()
    };
    assert_eq!(
        wet(&drawn),
        0,
        "a road drawn through a pond is where it was drawn"
    );
    assert_eq!(
        wet(&across(0.0, 100.0, 60.0)),
        1,
        "a line moved deeper is one"
    );
}

use naves_core::corridor::folds;

/// A hairpin whose two legs run up `x = 0` and `x = gap` from `y = 0` to `y = 60`, joined by a half circle.
fn hairpin(gap: f64) -> Vec<(f64, f64)> {
    let r = gap / 2.0;
    let mut out = vec![(0.0, 0.0), (0.0, 30.0)];
    for k in 0..=6 {
        let a = std::f64::consts::PI * (1.0 - f64::from(k) / 6.0);
        out.push((r + r * a.cos(), 60.0 + r * a.sin()));
    }
    out.extend([(gap, 30.0), (gap, 0.0)]);
    out
}

#[test]
fn a_knot_the_drawn_line_does_not_have_is_a_fold() {
    // the tip of a hairpin squeezed into a knot (road 591438390 of the Berchtesgaden map: the placement could not follow it and
    // ran its pieces 120 m off the line, onto a bridge and into the water)
    let road = Member::road("road", hairpin(9.0), NONE, 10.0, 10.0);
    let knotted = vec![
        (0.0, 0.0),
        (0.0, 52.5),
        (1.3, 59.8),
        (2.5, 61.1),
        (3.8, 61.2),
        (4.5, 60.4),
        (4.2, 59.6),
        (3.3, 59.3),
        (4.6, 59.4),
        (7.6, 56.3),
        (9.2, 52.5),
        (9.0, 0.0),
    ];
    let found = folds(std::slice::from_ref(&road), &[knotted]);
    assert_eq!(found.len(), 1, "{found:?}");
    let (index, knots) = &found[0];
    assert_eq!(*index, 0);
    assert!(
        knots.iter().all(|k| k.at.1 > 55.0 && k.turn_deg > 225.0),
        "the fold is at the tip: {knots:?}"
    );
}

#[test]
fn a_drawn_tight_loop_moved_whole_is_no_fold() {
    // a closed ring of 3 m radius (a turning loop) moved 10 m sideways as a whole: it turns 360 degrees in 19 m, as drawn
    let ring: Vec<(f64, f64)> = (0..=16)
        .map(|k| {
            let a = std::f64::consts::TAU * f64::from(k) / 16.0;
            (3.0 * a.cos(), 3.0 * a.sin())
        })
        .collect();
    let road = Member::road("loop", ring.clone(), NONE, 5.0, 3.0);
    let moved: Vec<(f64, f64)> = ring.iter().map(|p| (p.0 + 10.0, p.1)).collect();
    assert_eq!(folds(std::slice::from_ref(&road), &[moved]), Vec::new());
}

#[test]
fn a_hairpin_moved_as_it_is_drawn_is_no_fold() {
    // the drawn tip turns as sharply as the moved one: a line moved whole, and one that is not moved at all
    let drawn = hairpin(3.0);
    let road = Member::road("road", drawn.clone(), NONE, 10.0, 10.0);
    let moved: Vec<(f64, f64)> = drawn.iter().map(|p| (p.0 - 6.0, p.1 + 2.0)).collect();
    assert_eq!(folds(std::slice::from_ref(&road), &[moved]), Vec::new());
    assert_eq!(folds(std::slice::from_ref(&road), &[drawn]), Vec::new());
}

#[test]
fn a_bend_moved_to_its_inside_is_no_fold() {
    // a right-angle bend of a road moved 3 m to its inside: sharper, but no line that turns back on itself
    let road = Member::road(
        "road",
        vec![(0.0, 0.0), (50.0, 0.0), (50.0, 50.0)],
        NONE,
        6.0,
        12.0,
    );
    let moved = vec![(0.0, 3.0), (47.0, 3.0), (47.0, 50.0)];
    assert_eq!(folds(&[road], &[moved]), Vec::new());
}

#[test]
fn a_junction_moves_no_further_than_the_arm_with_the_least_move_left() {
    // the corner junction of the 20 m test, but road a has only 1 m of its move left (an earlier pass took the rest): its
    // first metres move with the junction, so the junction may go no further than 1 m either (task 16 B3d, N1)
    let joint = 52;
    let road = |id: &str, line: Vec<(f64, f64)>, limit: f64| {
        let mut member = Member::road(id, line, [joint, NO_NODE], 6.0, 12.0);
        member.max_move_m = limit;
        member
    };
    let members = vec![
        Member::rail("south", across(-200.0, 300.0, 0.0), NONE, 5.0, 115.0),
        Member::rail("west", vec![(0.0, 12.0), (0.0, 300.0)], NONE, 5.0, 115.0),
        road("a", vec![(3.0, 3.0), (60.0, 3.0), (200.0, 140.0)], 1.0),
        road("b", vec![(3.0, 3.0), (3.0, 60.0), (140.0, 200.0)], 20.0),
    ];
    let s = solve(&members, &[], None, Params::FIRST).unwrap();
    let node = *s.nodes.get(&joint).expect("the junction moves");
    let moved = (node.0 - 3.0).hypot(node.1 - 3.0);
    assert!(
        moved > 0.1,
        "the junction should move for this test: {node:?}"
    );
    assert!(
        moved <= 1.0 + 1e-6,
        "the junction moved {moved:.2} m ({node:?}), more than road a has left"
    );
}

#[test]
fn a_road_short_of_a_trackbed_is_told_the_trackbed_holds_it_unless_its_own_cause_is_more_useful() {
    let bed = || Member::trackbed("bed", across(0.0, 200.0, 0.0), NONE, 3.0);
    // a free road beside a trackbed: the trackbed holds the whole run
    let members = vec![bed(), beside()];
    let (found, unexplained) = exceptions(&members, &one_run(), &[], &[]);
    assert_eq!(unexplained.len(), 0);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].cause, Cause::Trackbed);
    assert_eq!(found[0].held_by, "bed");
    // a road kept by its tag is told that first, over the part its hold covers
    let mut kept = beside();
    kept.holds.push(Hold {
        from_m: 0.0,
        to_m: 200.0,
        cause: Cause::KeptByTag,
        by: "road".to_owned(),
    });
    let members = vec![bed(), kept];
    let (found, _) = exceptions(&members, &one_run(), &[], &[]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].cause, Cause::KeptByTag);
    // a hold over part of the run: that part is the road's own cause and the rest of the run is the trackbed's
    let mut part = beside();
    part.holds.push(Hold {
        from_m: 0.0,
        to_m: 70.0,
        cause: Cause::KeptByTag,
        by: "road".to_owned(),
    });
    let members = vec![bed(), part];
    let (found, unexplained) = exceptions(&members, &one_run(), &[], &[]);
    assert_eq!(unexplained.len(), 0);
    let parts: Vec<(Cause, String)> = found.iter().map(|e| (e.cause, e.held_by.clone())).collect();
    assert_eq!(
        parts,
        vec![
            (Cause::KeptByTag, "road".to_owned()),
            (Cause::Trackbed, "bed".to_owned())
        ]
    );
    assert!(found[0].run.to_m <= found[1].run.from_m + 1e-6);
}

/// A stream member along `line`.
fn stream_member(line: &[(f64, f64)]) -> Member {
    Member::water(
        "w#0",
        line.to_vec(),
        [NO_NODE; 2],
        Channel::of(WaterClass::Stream, None),
        WaterClass::Stream,
    )
}

#[test]
fn a_moved_stream_may_not_cross_itself_leave_the_map_or_enter_a_lake() {
    use naves_core::corridor::{Broke, water_breaks};
    let drawn = [(10.0, 50.0), (90.0, 50.0)];
    let lake = Obstacle {
        id: "water-area-0".to_owned(),
        outline: vec![
            (40.0, 60.0),
            (60.0, 60.0),
            (60.0, 80.0),
            (40.0, 80.0),
            (40.0, 60.0),
        ],
        margin_m: 6.0,
    };
    let map = ((0.0, 0.0), (100.0, 100.0));
    let breaks = |line: &[(f64, f64)]| {
        let found = water_breaks(
            &[stream_member(&drawn)],
            &[line.to_vec()],
            std::slice::from_ref(&lake),
            map,
        );
        let mut what: Vec<Broke> = found
            .iter()
            .flat_map(|(_, at)| at.iter().map(|(_, broke)| broke.clone()))
            .collect();
        what.dedup();
        what
    };
    // within the lake's margin is no break: the stream has no room to keep from a lake
    assert_eq!(breaks(&[(10.0, 50.0), (50.0, 58.0), (90.0, 50.0)]), []);
    assert_eq!(
        breaks(&[(10.0, 50.0), (50.0, 70.0), (90.0, 50.0)]),
        [Broke::Area("water-area-0".to_owned())]
    );
    assert_eq!(
        breaks(&[(10.0, 50.0), (50.0, -5.0), (90.0, 50.0)]),
        [Broke::OffMap]
    );
    let looped = [
        (10.0, 50.0),
        (60.0, 50.0),
        (60.0, 30.0),
        (40.0, 30.0),
        (40.0, 55.0),
        (90.0, 50.0),
    ];
    assert_eq!(breaks(&looped), [Broke::Itself]);
}

#[test]
fn a_stream_keeps_no_room_from_a_lake() {
    let lake = Obstacle {
        id: "water-area-0".to_owned(),
        outline: vec![
            (40.0, 52.0),
            (60.0, 52.0),
            (60.0, 80.0),
            (40.0, 80.0),
            (40.0, 52.0),
        ],
        margin_m: 6.0,
    };
    let members = [stream_member(&[(10.0, 50.0), (90.0, 50.0)])];
    assert_eq!(
        conflicts(&members, std::slice::from_ref(&lake), None).len(),
        0
    );
    let solved = solve(&members, std::slice::from_ref(&lake), None, Params::FIRST).unwrap();
    assert!(solved.moved_m[0] < 0.01, "{:?}", solved.moved_m);
}

/// A reach of the flow network from `from` to `to`, with `nodes` at its ends.
fn reach(id: &str, from: (f64, f64), to: (f64, f64), nodes: [i64; 2]) -> Member {
    Member {
        reach: true,
        ..Member::water(
            id,
            vec![from, to],
            nodes,
            Channel::of(WaterClass::Stream, None),
            WaterClass::Stream,
        )
    }
}

/// A road that crosses a stream at 25 degrees at (100, 0), the stream split at a node 4 m past the crossing.
fn crossing_beside_a_node() -> Vec<Member> {
    let slope = 25.0_f64.to_radians().tan();
    vec![
        Member::road(
            "road",
            vec![(40.0, -60.0 * slope), (160.0, 60.0 * slope)],
            [NO_NODE; 2],
            6.0,
            12.0,
        ),
        reach("w#0", (0.0, 0.0), (104.0, 0.0), [1, 2]),
        reach("w#1", (104.0, 0.0), (200.0, 0.0), [2, 3]),
    ]
}

#[test]
fn a_crossing_zone_goes_on_past_the_node_of_a_split_stream() {
    let mut members = crossing_beside_a_node();
    let past = |members: &[Member]| {
        conflicts(members, &[], None)
            .iter()
            .filter(|run| run.b == 2)
            .count()
    };
    let beside = |members: &[Member]| neighbours(members).iter().filter(|p| p.2 == 2).count();
    assert_ne!(past(&members), 0, "the piece past the node is measured");
    let pairs = beside(&members);
    naves_core::corridor::mark_crossing_zones(&mut members);
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    // the samples near the crossing are no neighbours of the piece past the node either
    assert!(beside(&members) < pairs, "{pairs}");
}

#[test]
fn a_crossing_zone_reaches_the_reach_beside_a_culvert() {
    let mut members = crossing_beside_a_node();
    members[1].culvert = true;
    members[1].free = false;
    naves_core::corridor::mark_crossing_zones(&mut members);
    assert_eq!(conflicts(&members, &[], None), Vec::new());
}

#[test]
fn a_culvert_asks_no_room_and_is_crossed() {
    let mut members = crossing_beside_a_node();
    // a road along the culvert: no run against it, though it is nearer than any room
    members[0].line = vec![(20.0, 1.0), (80.0, 1.0)];
    members.truncate(2);
    members[1].culvert = true;
    members[1].free = false;
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
    members[0].line = vec![(50.0, -10.0), (50.0, 10.0)];
    assert_eq!(crossings(&members).get(&(0, 1)), Some(&1));
}

#[test]
fn a_line_that_is_no_reach_gets_no_marked_zone() {
    // with the water stage off the water lines are only measured, as they always were
    let mut members = crossing_beside_a_node();
    for member in &mut members {
        member.reach = false;
    }
    naves_core::corridor::mark_crossing_zones(&mut members);
    assert!(members.iter().all(|m| m.crossing_zones.is_empty()));
}

#[test]
fn water_that_is_only_measured_asks_the_room_of_the_drawn_heights() {
    // with the water stage off the step makes the same moves as without any of this: the room of the slope is read where
    // the lines are drawn
    let road = straight_road(0.0, 300.0, 9.0);
    let stream = Member {
        free: false,
        ..waterway(WaterClass::Stream, 0.0, 300.0, 0.0)
    };
    let drawn = room(&road, 0.0, &stream, 0.0, false, 0.4 * 9.0);
    let slope = |p: (f64, f64)| 0.4 * p.1;
    let s = solve(
        &[road.clone(), stream],
        &[],
        Some(&Ground(&slope)),
        Params::FIRST,
    )
    .unwrap();
    let road_y = y_at(&s.lines[0], 150.0);
    assert!(
        road_y > 9.5 && road_y < drawn + 0.3,
        "the road went to {road_y} m for {drawn} m of room as drawn"
    );
}

#[test]
fn two_reaches_ask_each_other_for_no_room() {
    let along = |id: &str, y: f64, nodes| reach(id, (0.0, y), (100.0, y), nodes);
    let mut members = vec![along("a", 0.0, [1, 2]), along("b", 3.0, [3, 4])];
    assert_eq!(conflicts(&members, &[], None), Vec::new());
    assert_eq!(neighbours(&members), Vec::new());
    // water lines that are only measured (the water stage off) are measured as they were
    members[0].reach = false;
    members[1].reach = false;
    assert_ne!(conflicts(&members, &[], None), Vec::new());
}

#[test]
fn the_room_of_a_slope_is_met_where_the_lines_end_up() {
    // a stream and a 6 m road on ground that rises 25 % to the north, the road above: what they move apart raises the
    // road over the stream, so the room the slope takes grows with the move
    for y in [7.0, 9.0] {
        let road = straight_road(0.0, 300.0, y);
        let mut stream = waterway(WaterClass::Stream, 0.0, 300.0, 0.0);
        stream.reach = true;
        let slope = |p: (f64, f64)| 0.25 * p.1;
        let s = solve(&[road, stream], &[], Some(&Ground(&slope)), Params::FIRST).unwrap();
        // the lines' own ends have no row: only the runs between them are looked at
        let short = s
            .left
            .iter()
            .filter(|run| run.to_m > 10.0 && run.from_m < 290.0)
            .map(|run| run.short_m)
            .fold(0.0, f64::max);
        assert!(short < 0.25, "from {y} m the pair is {short} m short");
    }
}

#[test]
fn a_water_line_tied_into_a_knot_is_found() {
    let stream = reach("a", (0.0, 0.0), (100.0, 0.0), [1, 2]);
    let knotted = vec![
        (0.0, 0.0),
        (52.0, 0.0),
        (48.0, 1.0),
        (56.0, 2.0),
        (100.0, 0.0),
    ];
    let found = folds(std::slice::from_ref(&stream), &[knotted]);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_move_may_not_bring_two_waters_into_each_other() {
    let map = ((0.0, -100.0), (200.0, 100.0));
    let still = reach("b", (0.0, 10.0), (200.0, 10.0), [3, 4]);
    let moving = reach("a", (0.0, 0.0), (200.0, 0.0), [1, 2]);
    let members = [moving.clone(), still.clone()];
    let broken = |line: Vec<(f64, f64)>| {
        naves_core::corridor::water_breaks(&members, &[line, members[1].line.clone()], &[], map)
    };
    let bent = |y: f64| vec![(0.0, 0.0), (80.0, y), (120.0, y), (200.0, 0.0)];
    // two streams of 4.2 m: the channels touch under 4.2 m
    assert_eq!(broken(bent(4.0)), Vec::new());
    let into = broken(bent(8.0));
    assert!(
        into.len() == 1
            && into[0].0 == 0
            && into[0].1.iter().all(|(p, broke)| p.1 > 5.0
                && *broke == naves_core::corridor::Broke::Water("b".to_owned())),
        "{into:?}"
    );
    // what was drawn into each other already is not the move's
    let close = [moving.clone(), reach("b", (0.0, 1.0), (200.0, 1.0), [3, 4])];
    assert_eq!(
        naves_core::corridor::water_breaks(&close, &[bent(1.0), close[1].line.clone()], &[], map),
        Vec::new()
    );
    // and the two arms of a confluence meet at their node
    let arm = reach("b", (200.0, 0.0), (0.0, 20.0), [2, 4]);
    let arms = [moving, arm];
    assert_eq!(
        naves_core::corridor::water_breaks(
            &arms,
            &[
                vec![(0.0, 0.0), (190.0, 0.0), (195.0, 0.5), (200.0, 0.0)],
                arms[1].line.clone()
            ],
            &[],
            map
        ),
        Vec::new()
    );
}

#[test]
fn a_sample_moves_no_further_than_its_limit() {
    let mut road = road();
    road.limits = vec![(0.0, 1.0), (300.0, 1.0)];
    assert_close(road.limit_at(150.0), 1.0);
    let stream = waterway(WaterClass::Stream, 0.0, 400.0, 0.0);
    let members = vec![
        Member {
            free: false,
            ..stream
        },
        road,
    ];
    let solved = solve(&members, &[], None, Params::FIRST).unwrap();
    assert!(solved.moved_m[1] <= 1.0 + 1e-3, "{:?}", solved.moved_m);
    assert!(solved.moved_m[1] > 0.5, "{:?}", solved.moved_m);
}

/// How far the ends of a road of `length_m` between two junctions move against each other, in metres along x and y: the
/// road runs north from a junction 5 m beside a track, which needs 9 m of room there, so that the near junction is pushed
/// north and the far one stays.
fn link_swing(length_m: f64, short_links: bool) -> Result<(f64, f64), CorridorError> {
    let far = 5.0 + length_m;
    let road = |id: &str, line: Vec<(f64, f64)>, nodes| Member::road(id, line, nodes, 6.0, 12.0);
    let members = [
        Member::rail("track", across(-200.0, 200.0, 0.0), NONE, 5.0, 115.0),
        road("west", across(-120.0, 0.0, 5.0), [NO_NODE, 1]),
        road(
            "link",
            (0..=4_u32)
                .map(|k| (0.0, 5.0 + length_m * f64::from(k) / 4.0))
                .collect(),
            [1, 2],
        ),
        road("east", across(0.0, 120.0, far), [2, NO_NODE]),
    ];
    let params = Params {
        short_links,
        ..Params::FIRST
    };
    let s = solve(&members, &[], None, params)?;
    let moved = |node: i64, y: f64| {
        let to = s.nodes.get(&node).copied().unwrap_or((0.0, y));
        (to.0, to.1 - y)
    };
    let (a, b) = (moved(1, 5.0), moved(2, far));
    Ok(((b.0 - a.0).abs(), (b.1 - a.1).abs()))
}

#[test]
fn a_short_link_s_ends_move_little_against_each_other() {
    let free = link_swing(20.0, false).unwrap();
    assert!(free.1 > 3.1, "without the rule the ends swing {free:?}");
    let bound = link_swing(20.0, true).unwrap();
    assert!(
        bound.0 <= 3.01 && bound.1 <= 3.01,
        "the ends swing {bound:?}"
    );
    // a longer road is not bound
    assert_eq!(
        link_swing(40.0, true).unwrap(),
        link_swing(40.0, false).unwrap()
    );
}
