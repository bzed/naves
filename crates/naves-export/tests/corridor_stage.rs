// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The members of the corridor: what a build's roads, railways and waterways give it (spec 4.1).

use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::corridor::bank_ties;
use naves_core::corridor::{Cause, Exception, Kind, Run, WaterClass};
use naves_core::features::{Feature, FeatureKind, Oneway, Source, WaterKind, WaterLine};
use naves_core::rail::{RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M};
use naves_core::roadnet::{NO_NODE, Rails, RoadGraph, build_graph, split_rails};
use naves_export::corridor_stage::{CorridorReport, bridge_holds, class_of, kind_name, members};

/// The ends of a line that shares no node with another member.
const NONE: [i64; 2] = [NO_NODE, NO_NODE];

/// A road of `family` from `nodes[0]` to `nodes[1]`, at `y`.
fn road_way(id: i64, nodes: &[i64], family: Family, y: f64) -> Feature {
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family,
            drivable: true,
            bridge: false,
            tunnel: false,
            roundabout: false,
            layer: 0,
            use_sidepath: false,
            oneway: Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
        },
        points: vec![(100.0, y), (400.0, y)],
        nodes: nodes.to_vec(),
    }
}

/// A line of rails of `tracks` tracks at `y`, in a tunnel or not.
fn rail_way(id: i64, nodes: &[i64], y: f64, tunnel: bool, tracks: u8) -> Feature {
    Feature {
        id: format!("osm/way/{id}/0"),
        way_id: id,
        source: Source::Osm,
        kind: FeatureKind::Rail {
            set: Family::Rail,
            trackbed_only: false,
            bridge: false,
            tunnel,
            service: None,
            layer: 0,
            tracks,
        },
        points: vec![(100.0, y), (400.0, y)],
        nodes: nodes.to_vec(),
    }
}

/// A water line of way `way`.
fn water_line(way: i64, kind: WaterKind, width_m: Option<f64>, intermittent: bool) -> WaterLine {
    WaterLine {
        way,
        points: vec![(100.0, 900.0), (400.0, 900.0)],
        kind,
        width_m,
        intermittent,
    }
}

/// The graph and the railways of `features`.
fn graph_of(features: &[Feature]) -> (RoadGraph, Rails) {
    split_rails(&build_graph(features))
}

#[test]
fn the_members_are_the_rails_the_roads_and_the_waterways_in_the_order_of_the_build() {
    let features = vec![
        road_way(1, &[1, 2], Family::City, 100.0),
        rail_way(2, &[3, 4], 300.0, false, 1),
        rail_way(3, &[5, 6], 500.0, true, 1),
        rail_way(4, &[7, 8], 700.0, false, 2),
    ];
    let (graph, rails) = graph_of(&features);
    let water = vec![
        water_line(10, WaterKind::River, Some(20.0), false),
        water_line(11, WaterKind::Stream, Some(3.0), false),
    ];
    let catalogue = synthetic_catalog();
    // the fixture's way 4 carries two tracks
    let got = members(
        &graph,
        &rails,
        &water,
        &catalogue,
        &|s| if s.id.starts_with("4:") { 2 } else { 1 },
        false,
    );
    let kinds: Vec<Kind> = got.iter().map(|m| m.kind).collect();
    assert_eq!(
        kinds,
        vec![Kind::Rail, Kind::Rail, Kind::Road, Kind::Water, Kind::Water]
    );
    let names: Vec<&str> = got.iter().map(kind_name).collect();
    assert_eq!(names, vec!["rail", "rail", "road", "water", "water"]);
    // the road: half of the city family's 10 m, the verge
    let road = &got[2];
    assert_eq!(road.id, "1:1-2");
    assert!((road.half_m - 5.0).abs() < 1e-12, "{}", road.half_m);
    assert!((road.margin_m - 1.5).abs() < 1e-12);
    assert!(road.free);
    assert!(road.cut_slope.is_none() && road.fill_slope.is_none());
    // the single track, the double one 9.5 m wide, both free; the tunnel is no member
    let single = &got[0];
    assert!((single.half_m - RAIL_BED_SINGLE_M / 2.0).abs() < 1e-12);
    assert!((single.margin_m - 2.0).abs() < 1e-12);
    assert!((single.weight - 16.0).abs() < 1e-12);
    assert!(single.free && single.max_move_m > 0.0);
    let double = &got[1];
    assert!((double.half_m - RAIL_BED_DOUBLE_M / 2.0).abs() < 1e-12);
    // the water: measured only until the water stage exists (spec 8)
    for member in &got[3..] {
        assert!(!member.free);
        assert_eq!(member.nodes, NONE);
    }
    assert_eq!(got[3].id, "10#0");
    // the river's channel is 20 m of bed and 2.0 m deep at 1:1.5: 26 m at the top
    assert!((got[3].half_m - 13.0).abs() < 1e-12, "{}", got[3].half_m);
}

#[test]
fn an_abandoned_trackbed_is_no_member() {
    let features = vec![rail_way(2, &[3, 4], 300.0, false, 1)];
    let (graph, mut rails) = graph_of(&features);
    assert_eq!(
        members(&graph, &rails, &[], &synthetic_catalog(), &|_| 1, false).len(),
        1
    );
    // the build marks an abandoned line's stretches after the stage: a trackbed asks for no room (ruling R25)
    rails.stretches[0].path = true;
    assert_eq!(
        members(&graph, &rails, &[], &synthetic_catalog(), &|_| 1, false),
        Vec::new()
    );
    // a bridge is a member: the corridor holds it whole
    let mut bridged = features;
    if let FeatureKind::Rail { bridge, .. } = &mut bridged[0].kind {
        *bridge = true;
    }
    let (graph, rails) = graph_of(&bridged);
    assert_eq!(
        members(&graph, &rails, &[], &synthetic_catalog(), &|_| 1, false).len(),
        1
    );
}

#[test]
fn a_waterway_is_a_river_a_stream_or_a_creek() {
    assert_eq!(
        class_of(&water_line(1, WaterKind::River, None, false)),
        WaterClass::River
    );
    assert_eq!(
        class_of(&water_line(1, WaterKind::Canal, None, false)),
        WaterClass::River
    );
    assert_eq!(
        class_of(&water_line(1, WaterKind::Stream, None, false)),
        WaterClass::Stream
    );
    assert_eq!(
        class_of(&water_line(1, WaterKind::Stream, None, true)),
        WaterClass::Creek
    );
    assert_eq!(
        class_of(&water_line(1, WaterKind::Ditch, None, false)),
        WaterClass::Creek
    );
    assert_eq!(
        class_of(&water_line(1, WaterKind::Drain, None, true)),
        WaterClass::Creek
    );
}

#[test]
fn the_channel_takes_the_raw_width_tag_and_not_the_lines_default() {
    let (graph, rails) = graph_of(&[]);
    let water = vec![
        // a stream without a width: the class's 3 m of bed, 4.2 m at the top
        water_line(1, WaterKind::Stream, None, false),
        // a ditch is a creek (1.5 m of bed, 2.3 m at the top), its `width` tag the bed
        water_line(2, WaterKind::Ditch, Some(2.0), false),
        // a width that is no width is not believed either
        water_line(3, WaterKind::Stream, Some(0.0), false),
        // a way whose line leaves the map and comes back is two pieces, and each has an id of its own
        water_line(1, WaterKind::Stream, None, false),
    ];
    let got = members(&graph, &rails, &water, &synthetic_catalog(), &|_| 1, true);
    let ids: Vec<&str> = got.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["1#0", "2#0", "3#0", "1#1"]);
    let halves: Vec<f64> = got.iter().map(|m| m.half_m).collect();
    for (got, want) in halves.iter().zip([2.1, 1.4, 2.1, 2.1]) {
        assert!((got - want).abs() < 1e-9, "{halves:?}");
    }
    // the water stage is off: nothing of it moves
    assert!(got.iter().all(|m| m.free));
}

/// A run of the member `a` against `b`, at `at` over `length_m` metres.
fn run_of(a: usize, b: usize, at: (f64, f64), length_m: f64) -> Run {
    Run {
        a,
        b,
        at,
        length_m,
        from_m: 0.0,
        to_m: length_m,
        gap_m: -1.0,
        short_m: 3.0,
        summed_m2: 3.0 * length_m,
    }
}

#[test]
fn an_exception_is_found_by_the_way_of_the_stretch_not_by_its_nodes() {
    // the same road way and the same railway, each split at a node into two stretches: the run of the placed track on one
    // stretch is the exception the step made for the other one, because a way is one line however often it is cut
    let report = CorridorReport {
        ids: vec![
            (Kind::Rail, "200:1-2".to_owned()),
            (Kind::Road, "100:5-6".to_owned()),
            (Kind::Road, "100:6-7".to_owned()),
        ],
        exceptions: vec![Exception {
            run: run_of(0, 1, (300.0, 100.0), 26.0),
            cause: Cause::Bridge,
            held_by: "bridge/1".to_owned(),
            from_at: (290.0, 100.0),
            to_at: (316.0, 100.0),
        }],
        ..CorridorReport::default()
    };
    // the run on the other stretch of the same way, 12 m along: the exception explains it
    let found = report.explains("200:1-2", "100:6-7", (305.0, 100.0), 26.0);
    assert!(
        found.is_some(),
        "the run of the way's other stretch: {report:?}"
    );
    assert_eq!(found.map(|exception| exception.cause), Some(Cause::Bridge));
    // another way at the same place is no exception of this one, and a place far from it is none either
    assert!(
        report
            .explains("200:1-2", "101:5-6", (305.0, 100.0), 26.0)
            .is_none(),
        "another road way"
    );
    assert!(
        report
            .explains("200:1-2", "100:6-7", (900.0, 100.0), 26.0)
            .is_none(),
        "another place"
    );
}

/// A road of way 1 that crosses the track of way 2 and is a bridge over it, and one that is a bridge beside it.
fn crossing_bridge(crosses: bool) -> (Feature, Feature) {
    let mut road = road_way(1, &[1, 2], Family::Asf3, 104.0);
    if let FeatureKind::Road { bridge, .. } = &mut road.kind {
        *bridge = true;
    }
    if crosses {
        // from 20 m above the line to 12 m below it: the two cross at x = 350
        road.points = vec![(100.0, 120.0), (400.0, 88.0)];
    }
    (road, rail_way(2, &[3, 4], 100.0, false, 1))
}

#[test]
fn a_bridge_that_carries_one_line_over_the_other_takes_the_bank_ties_off_the_pair() {
    // a road bridge over a track: the deck is held where it is, so the height solve may not tie it down to the track below
    // it (plan Task 16). A build's members carry no holds by themselves; `bridge_holds` gives them the bridges and the
    // 25 m that lead up to each
    let (road, track) = crossing_bridge(true);
    let (graph, rails) = graph_of(&[road, track]);
    let mut lines = members(&graph, &rails, &[], &synthetic_catalog(), &|_| 1, false);
    assert_eq!(lines.len(), 2, "the fixture has a road and a track");
    assert!(!bank_ties(&lines).is_empty(), "the two run side by side");
    bridge_holds(&mut lines, &graph, &rails);
    assert!(
        lines
            .iter()
            .any(|member| member.holds.iter().any(|hold| hold.cause == Cause::Bridge)),
        "no bridge hold on the road: {:?}",
        lines.iter().map(|m| &m.holds).collect::<Vec<_>>()
    );
    assert_eq!(
        bank_ties(&lines),
        Vec::new(),
        "a tie of the bridge and the track below it"
    );
}

#[test]
fn a_bridge_over_something_else_beside_the_pair_leaves_its_bank_ties() {
    // the narrowing of fix round 1: the road is a bridge over a stream beside the track and never crosses it, so the ground
    // between the two is still a bank and its ties stay — only a bridge that carries one member over the other counts
    let (road, track) = crossing_bridge(false);
    let (graph, rails) = graph_of(&[road, track]);
    let mut lines = members(&graph, &rails, &[], &synthetic_catalog(), &|_| 1, false);
    let plain = bank_ties(&lines);
    assert!(!plain.is_empty(), "the two run side by side");
    bridge_holds(&mut lines, &graph, &rails);
    assert!(
        lines
            .iter()
            .any(|member| member.holds.iter().any(|hold| hold.cause == Cause::Bridge)),
        "no bridge hold on the road"
    );
    assert_eq!(
        bank_ties(&lines).len(),
        plain.len(),
        "a bridge over a stream takes the ties of the pair"
    );
}
