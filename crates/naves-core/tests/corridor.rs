// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor model: what a road, a track and a channel need between them (spec 4).

use naves_core::corridor::{Channel, Extra, Member, Side, WaterClass, room};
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
    assert_close(Channel::of(WaterClass::Stream, None).top_m(), 4.2);
    assert_close(Channel::of(WaterClass::Creek, None).top_m(), 2.3);
    assert_close(Channel::of(WaterClass::Stream, Some(5.0)).top_m(), 6.2);
}

#[test]
fn odd_widths_fall_back_to_the_class() {
    for width in [Some(0.0), Some(-1.0), Some(f64::NAN), Some(1e9)] {
        assert_close(Channel::of(WaterClass::Stream, width).top_m(), 4.2);
        assert_close(Channel::of(WaterClass::River, width).top_m(), 21.0);
    }
    // a width above 200 m is not believed
    assert_close(Channel::of(WaterClass::Stream, Some(201.0)).top_m(), 4.2);
    assert_close(
        Channel::of(WaterClass::River, Some(f64::INFINITY)).top_m(),
        21.0,
    );
    // a believable one replaces the bed, and the banks stay the class's
    assert_close(Channel::of(WaterClass::River, Some(200.0)).top_m(), 206.0);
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
fn a_stream_needs_four_point_six_metres_to_a_road_s_edge_and_seven_point_six_to_a_track() {
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    for (class, to_road_edge, to_track) in [
        (WaterClass::Stream, 4.6, 7.6),
        (WaterClass::River, 13.0, 16.0),
        (WaterClass::Creek, 3.65, 6.65),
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
fn a_height_difference_adds_the_slope_s_width_up_to_six_metres() {
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    let level = room(&rail, 0.0, &road, 0.0, true, 0.0);
    // rail (fill 0.5) 2 m above a road, dz = +2.0: +4.0
    assert_close(room(&rail, 0.0, &road, 0.0, true, 2.0), level + 4.0);
    // 5 m above, dz = +5.0: +6.0 (cap)
    assert_close(room(&rail, 0.0, &road, 0.0, true, 5.0), level + 6.0);
    // the rail (cut 1:1.5) 2 m below the road, dz = −2.0: +3.0, its cut slope
    assert_close(room(&rail, 0.0, &road, 0.0, true, -2.0), level + 3.0);
    // the same pair the other way round: the road has no slope of its own, so the rail's fill sets the ground
    // between them, and the rail standing 2 m higher needs +4.0
    assert_close(room(&road, 0.0, &rail, 0.0, false, -2.0), level + 4.0);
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
    assert!(
        runs[0].short_m > 3.0,
        "the run is {} m short",
        runs[0].short_m
    );
}

#[test]
fn a_stream_beside_a_road_is_measured() {
    // the stream's centre 2 m from the edge of a 6 m road: its room is 4.6 m from the edge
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
    assert_close(runs[0].short_m, 2.6);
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
    // 10.5 + 1.0 + 1.0 + 2.1 = 14.6 of level ground, + 2.0 / (1 / 1.5) = 3.0 of slope (the river's fill), less 6.0
    assert_close(a.short_m, 14.6 + 3.0 - 6.0);
    assert_eq!((a.a, a.b), (0, 1));
    assert_eq!((b.a, b.b), (0, 1));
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
