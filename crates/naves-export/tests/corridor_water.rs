// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor step with the water stage on: roads and streams share the room of a valley floor, without railways.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::bridgekind::BridgeKind;
use naves_core::buildings::network::{RoadChanges, StretchChange};
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, RoadLook};
use naves_core::corridor::{Cause, Channel, Kind, WaterClass};
use naves_core::features::{Feature, FeatureKind, Oneway, Source, WaterKind, WaterLine, WaterStep};
use naves_core::heightmap::Heightmap;
use naves_core::netclean::Switches;
use naves_core::roadnet::polyline_length;
use naves_core::water::levels::water_levels;
use naves_core::water::network::{Confluence, FlowNetwork, Lake, NodeRef, Reach};
use naves_export::corridor_stage::CorridorReport;
use naves_export::generate::{FittedGraph, Stages, fitted_graph_switched};

type Pt = (f64, f64);

/// A flat floor of 512 m that falls a metre in 100 to the east.
fn floor() -> Heightmap {
    let mut h = Vec::with_capacity(129 * 129);
    for _ in 0..129 {
        for col in 0..129_u16 {
            h.push(100.0 - f32::from(col) * 0.04);
        }
    }
    Heightmap {
        size: 129,
        cell_m: 4.0,
        h,
    }
}

fn road(way: i64, nodes: [i64; 2], line: &[Pt]) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family: Family::Asf2,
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
            small_street: false,
            look: RoadLook::Own,
        },
        points: line.to_vec(),
        nodes: nodes.to_vec(),
    }
}

fn reach(id: &str, nodes: [i64; 2], points: &[Pt]) -> Reach {
    Reach {
        id: id.to_owned(),
        class: WaterClass::Stream,
        points: points.to_vec(),
        channel: Channel::of(WaterClass::Stream, None),
        nodes,
        in_area: false,
        downstream: None,
        steps: Vec::new(),
        culverts: Vec::new(),
        cut: false,
    }
}

fn net(reaches: Vec<Reach>, lakes: Vec<Lake>) -> FlowNetwork {
    FlowNetwork {
        reaches,
        lakes,
        confluences: Vec::new(),
    }
}

fn lake(x0: f64, y0: f64, x1: f64, y1: f64) -> Lake {
    let ring = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)];
    Lake {
        id: "osm/way/900".to_owned(),
        outline: ring.clone(),
        level_from: vec![ring],
        holes: Vec::new(),
        intermittent: false,
    }
}

fn run(features: &[Feature], network: &FlowNetwork) -> FittedGraph {
    run_with(features, network, &[], false, true)
}

/// [`floor`] with a bed of 1.5 m along the stream's line at y = 256, so that a road over it needs its pipe.
fn floor_with_a_bed() -> Heightmap {
    let mut ground = floor();
    for h in ground.h.iter_mut().skip(64 * 129).take(129) {
        *h -= 1.5;
    }
    ground
}

/// [`run`] with the water lines under the bridges, the rail stage on or off and the step on or off.
fn run_with(
    features: &[Feature],
    network: &FlowNetwork,
    bridge_water: &[WaterLine],
    rail: bool,
    corridor: bool,
) -> FittedGraph {
    run_on(&floor(), features, network, bridge_water, rail, corridor)
}

/// [`run_with`] on `ground`.
fn run_on(
    ground: &Heightmap,
    features: &[Feature],
    network: &FlowNetwork,
    bridge_water: &[WaterLine],
    rail: bool,
    corridor: bool,
) -> FittedGraph {
    let changes = RoadChanges::default();
    run_changed(
        ground,
        features,
        &changes,
        network,
        bridge_water,
        rail,
        corridor,
    )
}

/// [`run_on`] with changes of the roads.
fn run_changed(
    ground: &Heightmap,
    features: &[Feature],
    changes: &RoadChanges,
    network: &FlowNetwork,
    bridge_water: &[WaterLine],
    rail: bool,
    corridor: bool,
) -> FittedGraph {
    let stages = Stages {
        rail,
        water: true,
        corridor,
        ..Stages::NO_PLANTS
    };
    fitted_graph_switched(
        features,
        changes,
        &synthetic_catalog(),
        ground,
        stages,
        &|_| false,
        &[],
        &[],
        bridge_water,
        Switches::DEFAULT,
        None,
        Some(network),
    )
}

/// The half width of the road of the fixtures.
fn half() -> f64 {
    Family::Asf2.width_m() / 2.0
}

/// The distance from `at` to the line, in metres.
fn distance(at: Pt, line: &[Pt]) -> f64 {
    naves_core::railclear::distance_to(at, line).unwrap()
}

fn sideways(report: &CorridorReport, id_prefix: &str) -> f64 {
    report
        .moved
        .iter()
        .filter(|m| m.id.starts_with(id_prefix))
        .map(|m| m.sideways_m)
        .fold(0.0, f64::max)
}

/// The runs after the step between a road and a water member.
fn road_water_runs(report: &CorridorReport) -> Vec<f64> {
    report
        .after
        .iter()
        .filter(|run| {
            let kinds = [
                report.ids.get(run.a).unwrap().0,
                report.ids.get(run.b).unwrap().0,
            ];
            kinds.contains(&Kind::Road) && kinds.contains(&Kind::Water)
        })
        .map(|run| run.short_m)
        .collect()
}

fn stream_line(fitted: &FittedGraph, id: &str, drawn: &[Pt]) -> Vec<Pt> {
    fitted
        .water_lines
        .iter()
        .find(|(reach, _)| reach == id)
        .map_or_else(|| drawn.to_vec(), |(_, line)| line.clone())
}

/// The stream of the valley floor, west to east at y = 256.
const STREAM: [Pt; 2] = [(40.0, 256.0), (470.0, 256.0)];

/// A road 150 m long beside it, its edge 1 m from the stream's line.
fn road_beside() -> Feature {
    let y = 256.0 + 1.0 + half();
    road(40, [1, 2], &[(150.0, y), (300.0, y)])
}

/// The least distance from the road's edge to `line` over the middle of the road.
fn road_edge_gap(fitted: &FittedGraph, line: &[Pt]) -> f64 {
    fitted
        .built
        .stretches
        .iter()
        .flat_map(|s| naves_core::railclear::densify(&s.points))
        .filter(|p| (180.0..=270.0).contains(&p.0))
        .map(|p| distance(p, line) - half())
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_stream_and_a_road_on_a_valley_floor_both_move() {
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let fitted = run(&[road_beside()], &network);
    let report = fitted.corridor.as_ref().expect("a corridor report");
    let line = stream_line(&fitted, "60#0", &STREAM);
    let gap = road_edge_gap(&fitted, &line);
    assert!(
        gap >= 4.6 - 0.2,
        "the road's edge is {gap} m from the stream"
    );
    let (road, water) = (sideways(report, "40:"), sideways(report, "60#"));
    assert!(water > 0.1 && water < road, "road {road}, stream {water}");
    // over the middle of the road nothing is short (its two ends stop beside the stream)
    let short: Vec<&naves_core::corridor::Run> = report
        .after
        .iter()
        .filter(|run| (175.0..=275.0).contains(&run.at.0))
        .collect();
    assert!(short.is_empty(), "{short:?}");
}

#[test]
fn a_road_that_changes_its_colour_moves_like_one_that_does_not() {
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let y = 256.0 + 1.0 + Family::Asf3.width_m() / 2.0;
    let mut single = road(40, [1, 2], &[(150.0, y), (300.0, y)]);
    // a loop that starts and ends beside the stream
    let ring = [
        (150.0, y),
        (300.0, y),
        (300.0, y + 150.0),
        (150.0, y + 150.0),
        (150.0, y),
    ];
    let mut round = road(40, [1, 1], &ring);
    round.nodes = vec![1, 2, 3, 4, 1];
    for f in [&mut single, &mut round] {
        if let FeatureKind::Road { family, .. } = &mut f.kind {
            *family = Family::Asf3;
        }
    }
    let (grey, own) = (RoadLook::Grey, RoadLook::Own);
    for (feature, id, parts, expected) in [
        (
            single,
            "40:1-2",
            vec![(0.0, 73.0)],
            &[(grey, 73.0), (own, 77.0)][..],
        ),
        (
            round,
            "40:1-1",
            vec![(0.0, 73.0), (560.0, 600.0)],
            &[(grey, 73.0), (own, 487.0), (grey, 40.0)],
        ),
    ] {
        let fitted = |changes: &RoadChanges| {
            run_changed(
                &floor(),
                std::slice::from_ref(&feature),
                changes,
                &network,
                &[],
                false,
                true,
            )
        };
        let whole = fitted(&RoadChanges::default());
        let change = StretchChange {
            grey: parts,
            ..StretchChange::default()
        };
        let split = fitted(&RoadChanges {
            stretches: [(id.to_owned(), change)].into(),
            ..RoadChanges::default()
        });
        let [one] = &whole.built.stretches[..] else {
            panic!("{:?}", whole.built)
        };
        let moved = |p: &Pt| (150.0..=300.0).contains(&p.0) && p.1 - y > 1.0 && p.1 - y < 20.0;
        assert!(one.points.iter().any(moved), "it moves");
        let found: Vec<(RoadLook, f64)> = split
            .built
            .stretches
            .iter()
            .map(|s| (s.look, polyline_length(&s.points)))
            .collect();
        assert_eq!(found.len(), expected.len(), "{found:?}");
        for (a, b) in found.iter().zip(expected) {
            assert!(a.0 == b.0 && (a.1 - b.1).abs() < 15.0, "{found:?}");
        }
        let lies = |p: &Pt| distance(*p, &one.points) < 1e-6;
        assert!(
            split
                .built
                .stretches
                .iter()
                .flat_map(|s| &s.points)
                .all(lies)
        );
        assert_eq!(whole.water_lines, split.water_lines);
    }
}

#[test]
fn the_levels_are_solved_on_the_moved_reach() {
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let fitted = run(&[road_beside()], &network);
    let lines = fitted.water_lines.iter().cloned().collect();
    let nodes = fitted.water_nodes.iter().copied().collect();
    let moved = network.with_lines(&lines, &nodes);
    let reach = &moved.reaches[0];
    assert!(reach.points.iter().any(|p| (p.1 - 256.0).abs() > 0.1));
    let (levels, _) = water_levels(&moved, &floor());
    let mut before = f64::INFINITY;
    for step in 0..100_u32 {
        let along = f64::from(step) * reach.length_m() / 100.0;
        let top = levels.bank_top("60#0", along).unwrap();
        assert!(top <= before + 1e-6, "the water rises at {along} m");
        before = top;
    }
}

#[test]
fn a_road_on_a_lake_shore_moves_and_the_lake_does_not() {
    // the lake's shore 29 m north of the stream: room for the road between them, away from where it is drawn
    let shore = 285.0;
    let network = net(
        vec![reach("60#0", [10, 11], &STREAM)],
        vec![lake(150.0, shore, 300.0, 320.0)],
    );
    let fitted = run(&[road_beside()], &network);
    let report = fitted.corridor.as_ref().expect("a corridor report");
    assert!(sideways(report, "40:") > 0.5, "{:?}", report.moved);
    for p in fitted.built.stretches.iter().flat_map(|s| &s.points) {
        assert!(p.1 < shore, "the road went into the lake at {p:?}");
    }
    assert_eq!(network.lakes[0].outline[0], (150.0, shore));
}

#[test]
fn a_run_beside_a_lake_is_an_exception_with_cause_water_area() {
    // no room between the shore and the stream for the road and its margins
    let shore = 256.0 + 1.0 + 2.0 * half() + 1.0;
    let network = net(
        vec![reach("60#0", [10, 11], &STREAM)],
        vec![lake(100.0, shore, 400.0, 340.0)],
    );
    let fitted = run(&[road_beside()], &network);
    let report = fitted.corridor.as_ref().expect("a corridor report");
    assert!(!road_water_runs(report).is_empty(), "{:?}", report.after);
    assert!(
        report
            .exceptions
            .iter()
            .any(|e| e.cause == Cause::WaterArea && e.held_by == "water-area-0"),
        "{:?}",
        report.exceptions
    );
    assert_eq!(report.unexplained_water.len(), 0);
}

#[test]
fn a_river_with_an_area_stays() {
    let mut river = reach("60#0", [10, 11], &STREAM);
    river.in_area = true;
    river.class = WaterClass::River;
    river.channel = Channel::of(WaterClass::River, None);
    let fitted = run(&[road_beside()], &net(vec![river], Vec::new()));
    let report = fitted.corridor.as_ref().expect("a corridor report");
    assert!(fitted.water_lines.is_empty(), "{:?}", fitted.water_lines);
    assert!(sideways(report, "40:") > 1.0, "{:?}", report.moved);
}

#[test]
fn a_confluence_moves_with_its_streams() {
    let meet = (220.0, 256.0);
    let network = FlowNetwork {
        confluences: vec![Confluence {
            node: 11,
            at: meet,
            reaches: vec!["60#0".into(), "61#0".into(), "62#0".into()],
        }],
        ..net(
            vec![
                reach("60#0", [10, 11], &[(40.0, 256.0), meet]),
                reach("61#0", [12, 11], &[(120.0, 150.0), meet]),
                reach("62#0", [11, 13], &[meet, (470.0, 256.0)]),
            ],
            Vec::new(),
        )
    };
    let fitted = run(&[road_beside()], &network);
    let node = fitted
        .water_nodes
        .iter()
        .find(|(id, _)| *id == 11)
        .map(|(_, at)| *at)
        .expect("the confluence moved");
    assert!(
        distance(node, &[meet, (meet.0, meet.1 - 0.001)]) > 0.1,
        "{node:?}"
    );
    let moved = network.clone().with_lines(
        &fitted.water_lines.iter().cloned().collect(),
        &fitted.water_nodes.iter().copied().collect(),
    );
    for (index, end) in [(0, 1), (1, 1), (2, 0)] {
        let line = &moved.reaches[index].points;
        let at = if end == 0 {
            line[0]
        } else {
            line[line.len() - 1]
        };
        assert!(
            distance(at, &[node, (node.0, node.1 + 0.001)]) < 0.01,
            "{index}: {at:?} {node:?}"
        );
    }
}

#[test]
fn a_reach_stays_at_a_weir_and_at_a_lake_it_flows_into() {
    let mut stream = reach("60#0", [10, 11], &[(40.0, 256.0), (300.0, 256.0)]);
    // a weir in the middle of the road's run
    stream.steps = vec![((225.0 - 40.0) / 260.0, WaterStep::Weir, None)];
    stream.downstream = Some(NodeRef::Lake("osm/way/900".to_owned()));
    let network = net(vec![stream], vec![lake(300.0, 200.0, 360.0, 310.0)]);
    let fitted = run(&[road_beside()], &network);
    let line = stream_line(&fitted, "60#0", &[(40.0, 256.0), (300.0, 256.0)]);
    for x in [219.0, 225.0, 231.0, 292.0, 299.0] {
        let off = distance((x, 256.0), &line);
        assert!(off < 0.05, "the stream moved {off} m at x = {x}");
    }
}

#[test]
fn a_crossing_of_road_and_stream_stays_where_it_is() {
    // a road that crosses the stream, and beside it a road 1 m from its line from 5 m further on
    let y = 256.0 + 1.0 + half();
    let cross = road(41, [3, 4], &[(220.0, 200.0), (220.0, 310.0)]);
    let beside = road(40, [1, 2], &[(225.0, y), (370.0, y)]);
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let fitted = run(&[cross, beside], &network);
    let line = stream_line(&fitted, "60#0", &STREAM);
    // the stream gives way further on, and ten metres either side of the crossing it does not
    assert!(
        fitted.water_lines.iter().any(|(id, _)| id == "60#0"),
        "{:?}",
        fitted.corridor
    );
    for x in [212.0, 220.0, 227.0] {
        let off = distance((x, 256.0), &line);
        assert!(off < 0.05, "the stream moved {off} m at x = {x}");
    }
    let crossings: Vec<Pt> = fitted
        .built
        .stretches
        .iter()
        .flat_map(|s| naves_core::roadnet::lines_cross_at(&s.points, &line))
        .collect();
    assert_eq!(crossings.len(), 1, "{crossings:?}");
}

#[test]
fn a_stream_is_not_moved_into_a_lake() {
    // the lake's shore 1 m south of the stream, the road north of it: the stream may not give way into the water
    let network = net(
        vec![reach("60#0", [10, 11], &STREAM)],
        vec![lake(150.0, 200.0, 330.0, 255.0)],
    );
    let fitted = run(&[road_beside()], &network);
    for p in naves_core::railclear::densify(&stream_line(&fitted, "60#0", &STREAM)) {
        assert!(
            !(150.0..=330.0).contains(&p.0) || p.1 > 255.0 - 0.15,
            "the stream went into the lake at {p:?}"
        );
    }
}

#[test]
fn a_culvert_holds_the_stream_that_joins_it() {
    let mut pipe = reach("61#0", [11, 12], &[(225.0, 256.0), (245.0, 256.0)]);
    pipe.culverts = vec![(0.0, 1.0)];
    let network = net(
        vec![
            reach("60#0", [10, 11], &[(40.0, 256.0), (225.0, 256.0)]),
            pipe,
        ],
        Vec::new(),
    );
    let fitted = run(&[road_beside()], &network);
    let line = stream_line(&fitted, "60#0", &[(40.0, 256.0), (225.0, 256.0)]);
    let end = line[line.len() - 1];
    assert!(
        distance(end, &[(225.0, 256.0), (225.0, 256.001)]) < 0.05,
        "{end:?}"
    );
    assert!(fitted.water_lines.iter().all(|(id, _)| id != "61#0"));
    // the culvert is watched as a fixed line: it is a member that is short of nothing and short to nothing
    let report = fitted.corridor.as_ref().unwrap();
    let culvert = report
        .ids
        .iter()
        .position(|(kind, id)| *kind == Kind::Water && id == "61#0")
        .expect("the culvert reach is watched");
    assert!(
        report
            .after
            .iter()
            .all(|run| run.a != culvert && run.b != culvert)
    );
}

/// The drawn water line of way `way`, as the build reads it for the bridges and the dips.
fn water_line(way: i64, points: &[Pt]) -> WaterLine {
    WaterLine {
        way,
        points: points.to_vec(),
        kind: WaterKind::Stream,
        width_m: Some(2.0),
        intermittent: false,
    }
}

/// An OpenStreetMap bridge of the fixtures' road.
fn bridge(way: i64, nodes: [i64; 2], line: &[Pt]) -> Feature {
    let mut feature = road(way, nodes, line);
    if let FeatureKind::Road { bridge, .. } = &mut feature.kind {
        *bridge = true;
    }
    feature
}

/// A road that comes from the south over the stream on a bridge at x = 220 and goes on north.
fn over_the_stream() -> [Feature; 3] {
    [
        road(41, [3, 4], &[(220.0, 200.0), (220.0, 244.0)]),
        bridge(42, [4, 5], &[(220.0, 244.0), (220.0, 268.0)]),
        road(43, [5, 6], &[(220.0, 268.0), (220.0, 310.0)]),
    ]
}

/// A road 1 m from the stream's line from x = 260 on, which the stream gives way to.
fn beside_further_on() -> Feature {
    let y = 256.0 + 1.0 + half();
    road(40, [1, 2], &[(260.0, y), (420.0, y)])
}

/// The culvert crossings of the fits of `fitted`.
fn culvert_places(fitted: &FittedGraph) -> Vec<Pt> {
    fitted
        .bridges
        .iter()
        .flat_map(|fit| match &fit.kind {
            BridgeKind::Culvert { crossings, .. } => {
                crossings.iter().map(|c| c.at).collect::<Vec<_>>()
            }
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn the_water_under_bridges_is_read_where_the_step_built_it() {
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let elsewhere = water_line(70, &[(40.0, 100.0), (470.0, 100.0)]);
    let drawn = [water_line(60, &STREAM), elsewhere.clone()];
    let fitted = run_with(&[road_beside()], &network, &drawn, false, true);
    let moved = stream_line(&fitted, "60#0", &STREAM);
    assert!(moved.iter().any(|p| (p.1 - 256.0).abs() > 0.1), "{moved:?}");
    assert_eq!(fitted.water_as_built.len(), 2);
    assert_eq!(fitted.water_as_built[0].points, moved);
    // a line that is no reach of the network stays as drawn
    assert_eq!(fitted.water_as_built[1], elsewhere);
    // with the step off nothing moves
    let off = run_with(&[road_beside()], &network, &drawn, false, false);
    assert_eq!(off.water_as_built, drawn);
}

#[test]
fn a_culvert_s_pipes_lie_where_the_moved_stream_crosses() {
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let drawn = [water_line(60, &STREAM)];
    let mut features = over_the_stream().to_vec();
    features.push(beside_further_on());
    let ground = floor_with_a_bed();
    let fitted = run_on(&ground, &features, &network, &drawn, false, true);
    let line = stream_line(&fitted, "60#0", &STREAM);
    assert!(line.iter().any(|p| (p.1 - 256.0).abs() > 0.1), "{line:?}");
    let places = culvert_places(&fitted);
    let plain = run_on(&ground, &features, &network, &drawn, false, false);
    assert_eq!(places.len(), culvert_places(&plain).len());
    assert_eq!(places.len(), 1, "{:?}", fitted.bridges);
    // On the built line itself. The stream is held at the crossing, so the step leaves it only the solve's own remainder
    // of some 0.3 mm from the drawn line there; that is all that tells the two apart, and the second assertion says so
    // the day it is gone and the first one tells nothing any more
    assert!(distance(places[0], &line) < 1e-6, "{places:?}");
    assert!(distance(places[0], &STREAM) > 1e-6, "{places:?}");
}

#[test]
fn a_bridge_over_a_stream_holds_the_stream_under_it() {
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let drawn = [water_line(60, &STREAM)];
    let mut features = over_the_stream().to_vec();
    features.push(beside_further_on());
    let on = run_with(&features, &network, &drawn, false, true);
    let off = run_with(&features, &network, &drawn, false, false);
    let kinds = |f: &FittedGraph| {
        f.bridges
            .iter()
            .map(|fit| (fit.at, fit.length, fit.kind.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&on), kinds(&off));
    // the stream is held 10 m either side of the crossing and gives way further on
    let line = stream_line(&on, "60#0", &STREAM);
    for x in [212.0, 220.0, 228.0] {
        let off = distance((x, 256.0), &line);
        assert!(off < 0.05, "the stream moved {off} m at x = {x}");
    }
    assert!(line.iter().any(|p| (p.1 - 256.0).abs() > 0.1), "{line:?}");
}

/// A single track that crosses the stream at x = 120.
fn track() -> Feature {
    Feature {
        id: "osm/way/90/0".to_owned(),
        way_id: 90,
        source: Source::Osm,
        kind: FeatureKind::Rail {
            set: Family::Rail,
            trackbed_only: false,
            bridge: false,
            tunnel: false,
            service: None,
            layer: 0,
            tracks: 1,
        },
        points: vec![(120.0, 180.0), (120.0, 330.0)],
        nodes: vec![91, 92],
    }
}

#[test]
fn the_number_of_water_crossings_is_unchanged() {
    let network = net(vec![reach("60#0", [10, 11], &STREAM)], Vec::new());
    let mut features = over_the_stream().to_vec();
    features.extend([beside_further_on(), road_beside(), track()]);
    let count = |fitted: &FittedGraph, line: &[Pt]| {
        let roads = fitted
            .built
            .stretches
            .iter()
            .flat_map(|s| naves_core::roadnet::lines_cross_at(&s.points, line))
            .count();
        let rails = fitted
            .rails
            .stretches
            .iter()
            .flat_map(|s| naves_core::roadnet::lines_cross_at(&s.points, line))
            .count();
        (roads, rails)
    };
    let off = run_with(&features, &network, &[], true, false);
    let on = run_with(&features, &network, &[], true, true);
    let line = stream_line(&on, "60#0", &STREAM);
    assert_eq!(count(&on, &line), count(&off, &STREAM));
    assert_eq!(count(&off, &STREAM), (1, 1));
}

/// The two ends of a road of 20 m between two nodes move at most 15 % of its length against each other (spec 5.5): the
/// road beside the track gives way to it, and the link that leads off it takes its other end along.
#[test]
fn a_short_link_s_ends_move_together_with_the_water_stage_on() {
    let mut track = track();
    track.points = vec![(60.0, 150.0), (460.0, 150.0)];
    let mut link = road(82, [1, 2], &[(220.0, 155.0), (220.0, 175.0)]);
    if let FeatureKind::Road { family, .. } = &mut link.kind {
        *family = Family::Grav;
    }
    let features = [
        track,
        road(81, [10, 1], &[(100.0, 155.0), (220.0, 155.0)]),
        link,
        road(83, [2, 11], &[(220.0, 175.0), (340.0, 175.0)]),
    ];
    // no water near: the water stage is on, so the network is there
    let fitted = run_with(&features, &net(Vec::new(), Vec::new()), &[], true, true);
    let link = fitted
        .built
        .stretches
        .iter()
        .find(|s| s.id.starts_with("82:"))
        .expect("the link");
    let (a, b) = (link.points[0], link.points[link.points.len() - 1]);
    let (near, far) = if a.1 < b.1 { (a, b) } else { (b, a) };
    assert!(
        near.1 > 156.0,
        "the road beside the track gave way: {near:?}"
    );
    let swing = (
        (far.0 - near.0).abs(),
        (far.1 - 175.0 - (near.1 - 155.0)).abs(),
    );
    assert!(
        swing.0 <= 3.01 && swing.1 <= 3.01,
        "the ends swing {swing:?}"
    );
}
